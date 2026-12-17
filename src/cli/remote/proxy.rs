//! Read-only route through a paired Windows CLI. No forwarded ports or local AIB secret.
use super::*;
use anyhow::ensure;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use tokio::io::AsyncReadExt;

#[derive(Serialize, Deserialize)]
struct Proxy {
    config: String,
    alias: String,
    remote: String,
    exe: String,
    home: String,
}

fn safe_name(s: &str) -> bool {
    valid_name(s) && !s.starts_with(['-', '.'])
}

impl Proxy {
    fn validate(&self) -> Result<()> {
        let cfg = Path::new(&self.config);
        ensure!(
            cfg.is_absolute() && cfg.is_file(),
            "需要可信 SSH 配置文件绝对路径"
        );
        ensure!(
            safe_name(&self.alias) && safe_name(&self.remote),
            "无效 SSH 别名或设备名"
        );
        for path in [&self.exe, &self.home] {
            ensure!(
                path.len() <= 300
                    && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                    && path.get(1..3) == Some(":\\")
                    && !path.contains(['\r', '\n', '"', '\0']),
                "请使用 Windows 绝对路径"
            );
        }
        ensure!(
            self.exe.to_ascii_lowercase().ends_with("\\aib.exe"),
            "请选择远端 aib.exe"
        );
        Ok(())
    }
}

pub(super) async fn add(args: &[String]) -> Result<()> {
    let [name, config, alias, remote, exe, home] = args else {
        bail!(
            "usage: aib remote proxy NAME SSH_CONFIG SSH_ALIAS REMOTE_NAME WINDOWS_EXE WINDOWS_HOME"
        )
    };
    ensure!(safe_name(name), "无效设备名");
    let proxy = Proxy {
        config: config.clone(),
        alias: alias.clone(),
        remote: remote.clone(),
        exe: exe.clone(),
        home: home.clone(),
    };
    proxy.validate()?;
    save_pair(Remote {
        name: name.clone(),
        host: format!("{alias}/{remote}"),
        port: 0,
        token: String::new(),
        device_id: None,
        tunnel: json!({"proxy":proxy}),
    })
    .await
}

// Reconstruct allowed requests, never send arbitrary CLI arguments or a caller's session/token.
fn action(req: &Value) -> Result<(&'static str, Value)> {
    let op = req["op"].as_str().unwrap_or("");
    let run = || -> Result<&str> {
        let s = req["run"].as_str().unwrap_or("");
        ensure!(
            !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_digit() || b == b'-'),
            "invalid run"
        );
        Ok(s)
    };
    Ok(match op {
        "hello" => ("remote ping $peer", Value::Null),
        "sessions" => ("--remote $peer status", Value::Null),
        "evidence_runs" | "memory_list" => ("remote __read $peer $payload", json!({"op":op})),
        "evidence_steps" => (
            "remote __read $peer $payload",
            json!({"op":op,"run":run()?}),
        ),
        "evidence_shot" => {
            let file = req["file"].as_str().unwrap_or("");
            ensure!(
                file.len() <= 40
                    && file.ends_with(".jpg")
                    && !file.contains("..")
                    && file
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
                "invalid shot"
            );
            (
                "remote __read $peer $payload",
                json!({"op":op,"run":run()?,"file":file}),
            )
        }
        _ => bail!("SSH 代理只读，不能操作浏览器或更改会话"),
    })
}

pub(super) async fn read(config: &Value, req: &Value, wait: Duration) -> Result<Value> {
    let (cmd, payload) = action(req)?;
    let p: Proxy = serde_json::from_value(config.clone())?;
    p.validate()?;
    // Only base64 data and fixed command templates enter PowerShell source.
    let data = STANDARD.encode(serde_json::to_vec(&json!([
        p.home,
        p.exe,
        p.remote,
        payload.to_string()
    ]))?);
    let script = format!(
        r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$v=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{data}')) | ConvertFrom-Json
$env:AIB_HOME=$v[0]
$env:AIB_REMOTE=$null
$peer=$v[2]
$payload=$v[3].Replace('"','\"')
& $v[1] {cmd}
exit $LASTEXITCODE
"#
    );
    let encoded = STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    ensure!(encoded.len() < 7600, "SSH 代理参数过长");
    #[cfg(windows)]
    let ssh = PathBuf::from(
        std::env::var_os("SystemRoot").ok_or_else(|| anyhow!("找不到 Windows 系统目录"))?,
    )
    .join("System32/OpenSSH/ssh.exe");
    #[cfg(not(windows))]
    let ssh = "ssh";
    let mut c = tokio::process::Command::new(ssh);
    #[cfg(windows)]
    c.creation_flags(0x08000000);
    c.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "-T",
            "-F",
            &p.config,
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "ConnectTimeout=8",
            &p.alias,
            "powershell.exe",
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &encoded,
        ]);
    let bytes = tokio::time::timeout(wait + Duration::from_secs(5), async {
        let mut child = c.spawn()?;
        let mut buf = Vec::new();
        const MAX: u64 = 24 * 1024 * 1024;
        child
            .stdout
            .take()
            .unwrap()
            .take(MAX + 1)
            .read_to_end(&mut buf)
            .await?;
        ensure!(buf.len() <= MAX as usize, "远程证据响应过大");
        ensure!(
            child.wait().await?.success(),
            "SSH 代理调用失败，请检查主机指纹、密钥、云端路径和配对"
        );
        Ok::<_, anyhow::Error>(buf)
    })
    .await
    .map_err(|_| anyhow!("SSH 代理超时"))??;
    let text = std::str::from_utf8(&bytes)?.trim();
    if payload.is_null() {
        ensure!(!text.is_empty(), "SSH 代理未返回状态");
        if req["op"] == "hello" {
            ensure!(text.contains("aib server "), "未确认远程 AIB 身份");
        }
        return Ok(json!({"ok":true,"text":text,"route":"SSH 只读"}));
    }
    Ok(serde_json::from_str(text)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proxy_limits() {
        for op in ["stop", "stop_all", "call", "plugin", "unknown"] {
            assert!(action(&json!({"op":op})).is_err());
        }
        for s in ["-F", "..", "a b", "bad;cmd"] {
            assert!(!safe_name(s));
        }
        for f in ["../x.jpg", "a..jpg", "b.ps1", "a'$.jpg"] {
            assert!(action(&json!({"op":"evidence_shot","run":"1-2","file":f})).is_err());
        }
        assert!(action(&json!({"op":"evidence_steps","run":"../x"})).is_err());
        let (_, v) = action(
            &json!({"op":"evidence_shot","run":"1-2","file":"1.jpg","token":"x","session":"z"}),
        )
        .unwrap();
        assert_eq!(v, json!({"op":"evidence_shot","run":"1-2","file":"1.jpg"}));
    }
}
