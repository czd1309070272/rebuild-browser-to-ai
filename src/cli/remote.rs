//! Another computer's browsers: the small server (`aib serve`) that is installed on it, the list of
//! computers this one may control (`aib remote`), and the calls that go to them (`--remote NAME`).
//!
//! The server is a thin, authenticated door to that computer's own sessions: every request carries
//! the server's token, a session name and the same message the command line sends to a local
//! background process; the server hands it to that process (starting it if needed) and returns the
//! answer. Nothing else is reachable. The wire is plain TCP: the token and the page text can be read
//! by anyone who can watch the network, so use it on a network you trust, or through an SSH tunnel
//! or a private network such as Tailscale (point `aib remote add` at the tunnel's address).

use super::*;
mod discovery;
mod tunnel;
mod proxy;
use std::net::{IpAddr, SocketAddr, UdpSocket};

pub const DEFAULT_PORT: u16 = 7799;
const REMOTE_WAIT: Duration = Duration::from_secs(215); // longer than any command the other side may take

// ---- the computers this one may control ----

#[derive(Clone)]
pub struct Remote {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub token: String,
    tunnel: Value,
    pub device_id: Option<String>,
}

fn registry_file() -> PathBuf {
    crate::home::root().join("remotes.json")
}

fn load_all() -> Vec<Remote> {
    let v: Value = std::fs::read_to_string(registry_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    let mut out: Vec<Remote> = v
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, r)| {
            Some(Remote { tunnel: r["tunnel"].clone(), device_id: r["device_id"].as_str().map(str::to_owned), name: name.clone(), host: r["host"].as_str()?.to_string(), port: u16::try_from(r["port"].as_u64()?).ok()?, token: r["token"].as_str()?.to_string() })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn save_all(all: &[Remote]) -> Result<()> {
    let mut m = serde_json::Map::new();
    for r in all {
        m.insert(r.name.clone(), json!({"tunnel": r.tunnel, "host": r.host, "port": r.port, "token": r.token, "device_id": r.device_id}));
    }
    let f = registry_file();
    std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")))?;
    let tmp = f.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&Value::Object(m))?)?;
    std::fs::rename(tmp, f)?;
    Ok(())
}

/// CLI and MCP share the same precedence: an explicit target overrides AIB_REMOTE.
pub fn resolve(explicit: Option<&str>) -> Result<Option<Remote>> {
    let fallback = std::env::var("AIB_REMOTE").ok();
    explicit.or_else(|| fallback.as_deref().filter(|s| !s.is_empty())).map(find).transpose()
}

fn find(name: &str) -> Result<Remote> {
    load_all().into_iter().find(|r| r.name == name).ok_or_else(|| anyhow!("no computer named {name:?} (aib remote list; add one with: aib remote add <name> <host:port> <token>)"))
}

/// The wire call: one request, one answer. Every call is written to this computer's own audit log
/// (`crate::audit`) before returning, whether it reached the other computer or not.
pub async fn call(r: &Remote, session: &str, req: Value, wait: Duration) -> Result<Value> {
    send(r, session, req, wait, true).await
}

async fn send(r: &Remote, session: &str, mut req: Value, wait: Duration, registered: bool) -> Result<Value> {
    let started = crate::audit::now_ms();
    let op = req["op"].as_str().unwrap_or("").to_string();
    let tool = req["name"].as_str().map(str::to_string);
    let args = req.get("args").cloned();
    req["session"] = json!(session);
    let result: Result<Value> = async {
        // A long-lived MCP process must observe pause, removal and route changes.
        let current = if registered { Some(find(&r.name)?) } else { None };
        if let Some(now) = &current {
            anyhow::ensure!(now.token == r.token && now.device_id == r.device_id && now.tunnel.get("proxy") == r.tunnel.get("proxy"), "设备配对已变更，请重新连接");
        }
        let r = current.as_ref().unwrap_or(r);
        if let Some(config) = r.tunnel.get("proxy") {
            return proxy::read(config, &req, wait).await;
        }
        req["token"] = json!(r.token);
        let (sock, route) = if !r.tunnel.is_null() {
            tunnel::connect(r).await?
        } else {
            let sock = tokio::time::timeout(Duration::from_secs(8), TcpStream::connect((r.host.as_str(), r.port)))
                .await
                .map_err(|_| anyhow!("{}: {}:{} did not answer within 8 s (is `aib serve` running there, and is the port open in its firewall?)", r.name, r.host, r.port))?
                .map_err(|e| anyhow!("{}: cannot connect to {}:{} ({e}); is `aib serve` running there, and is the port open in its firewall?", r.name, r.host, r.port))?;
            (sock, String::new())
        };
        let (rd, mut wr) = sock.into_split();
        wr.write_all(format!("{req}\n").as_bytes()).await?;
        wr.flush().await?;
        let mut lines = BufReader::new(rd).lines();
        let line = tokio::time::timeout(wait + Duration::from_secs(10), lines.next_line())
            .await
            .map_err(|_| anyhow!("{}: no answer within {} s", r.name, wait.as_secs()))??
            .ok_or_else(|| anyhow!("{}: the connection was closed without an answer (this computer may not be allowed by its --allow list)", r.name))?;
        let mut reply: Value = serde_json::from_str(&line)?;
        if op == "hello" && !route.is_empty() { reply["route"] = json!(route); }
        Ok(reply)
    }
    .await;
    crate::audit::log(&r.name, &op, tool.as_deref(), args.as_ref(), &result, started, crate::audit::now_ms());
    result
}

// ---- `aib remote ...` ----

async fn save_pair(r: Remote) -> Result<()> {
    let reply = send(&r, "default", json!({"op": "hello"}), Duration::from_secs(10), false).await?;
    if reply["ok"] != true {
        bail!("配对失败，请检查令牌");
    }
    let mut all = load_all();
    if all.iter().any(|saved| saved.name == r.name || (saved.host == r.host && saved.port == r.port)
        || (r.device_id.is_some() && saved.device_id == r.device_id)) {
        bail!("名称或设备已存在，请检查配对列表");
    }
    let name = r.name.clone();
    all.push(r);
    save_all(&all)?;
    println!("{name}: paired");
    Ok(())
}

async fn pair_trusted(name: &str, id: &str) -> Result<()> {
    use base64::Engine;
    use serde::Deserialize;
    #[derive(Deserialize)]
    struct SshPeer { config: PathBuf, alias: String }
    #[derive(Deserialize)]
    struct Credential { id: String, token: String, ip: IpAddr, port: u16 }
    if !valid_name(name) || id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        bail!("无效的名称或设备 ID");
    }
    let bytes = std::fs::read(crate::home::root().join("trusted-ssh.json"))?;
    let peers: std::collections::HashMap<String, SshPeer> = serde_json::from_slice(&bytes)?;
    // discovered ids are always lowercase; match regardless of how the file was typed
    let peer = peers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(id))
        .map(|(_, v)| v)
        .ok_or_else(|| anyhow!("这台设备还没有授权的 SSH 连接"))?;
    if !valid_name(&peer.alias) || peer.alias.starts_with('-') || !peer.config.is_absolute() {
        bail!("无效的本机 SSH 配置");
    }
    // The authenticated Windows SSH server supplies both identity and endpoint.
    // No address or command from a discovery packet is used to obtain credentials.
    let script = r#"$ErrorActionPreference='Stop'
$root=if($env:AIB_HOME){$env:AIB_HOME}else{Join-Path $env:USERPROFILE '.aib'}
$c=Get-Content -Raw -LiteralPath (Join-Path $root 'server.json') | ConvertFrom-Json
@{id=(Get-Content -Raw -LiteralPath (Join-Path $root 'discovery-id')).Trim(); token=$c.token; ip=($env:SSH_CONNECTION -split ' ')[2]; port=[int](($c.listen -split ':')[-1])} | ConvertTo-Json -Compress"#;
    let encoded = base64::engine::general_purpose::STANDARD.encode(script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    let mut cmd = tokio::process::Command::new("ssh");
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null())
        .args(["-T", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", "ConnectTimeout=6", "-o", "ClearAllForwardings=yes", "-F"])
        .arg(&peer.config).arg(&peer.alias).args(["powershell", "-NoProfile", "-NonInteractive", "-EncodedCommand"]).arg(encoded);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output()).await
        .map_err(|_| anyhow!("SSH 配对超时"))??;
    if !out.status.success() { bail!("SSH 身份验证或远端 AIB 配置读取失败"); }
    let c: Credential = serde_json::from_slice(&out.stdout).map_err(|_| anyhow!("远端配对信息无效"))?;
    if c.id != id || c.token.is_empty() || c.port == 0 { bail!("远端设备身份或服务配置不匹配"); }
    save_pair(Remote {tunnel: Value::Null, name: name.into(), host: c.ip.to_string(), port: c.port, token: c.token, device_id: Some(id.into())}).await
}

pub async fn remote_cmd(p: &args::Parsed) -> Result<()> {
    let sub = p.pos.first().map(String::as_str).unwrap_or("list");
    match sub {
        "proxy" => return proxy::add(&p.pos[1..]).await,
        "tunnel" => return tunnel::manage(&p.pos[1..]).await,
        "__supervise" if p.pos.len() == 2 => return tunnel::supervise(&p.pos[1]).await,
        "__read" if p.pos.len() == 3 => {
            let r = find(&p.pos[1])?;
            let req: Value = serde_json::from_str(&p.pos[2])?;
            anyhow::ensure!(matches!(req["op"].as_str(), Some("memory_list" | "evidence_runs" | "evidence_steps" | "evidence_shot")), "unsupported read");
            println!("{}", call(&r, "default", req, Duration::from_secs(20)).await?);
        }
        "pair-trusted" => {
            let [_, name, id] = p.pos.as_slice() else { bail!("usage: aib remote pair-trusted <name> <device-id>"); };
            pair_trusted(name, id).await?;
        }
        "discover" => discovery::browse(p.on.contains("json")).await?,
        "add" | "pair" => {
            let (Some(name), Some(addr), Some(token)) = (p.pos.get(1), p.pos.get(2), p.pos.get(3)) else {
                bail!("usage: aib remote add <name> <host[:port]> <token>   (the server prints this line when it starts)");
            };
            if !valid_name(name) {
                bail!("a name is letters, digits, . _ - (at most 40), got {name:?}");
            }
            let (host, port) = match addr.rsplit_once(':') {
                Some((h, port)) if !h.is_empty() && !h.ends_with(':') => (h.to_string(), port.parse::<u16>().map_err(|_| anyhow!("{port:?} is not a port"))?),
                _ => (addr.clone(), DEFAULT_PORT),
            };
            let r = Remote { tunnel: Value::Null, name: name.clone(), host, port, token: token.clone(), device_id: p.pos.get(4).filter(|_| sub == "pair").cloned() };
            if sub == "pair" {
                return save_pair(r).await;
            }
            let mut all = load_all();
            anyhow::ensure!(!all.iter().any(|item| &item.name == name && !item.tunnel.is_null()), "设备已托管，请先关闭隧道再替换配对");
            all.retain(|r| &r.name != name);
            all.push(r.clone());
            save_all(&all)?;
            // does it answer, and is the token right?
            match call(&r, "default", json!({"op": "hello"}), Duration::from_secs(10)).await {
                Ok(v) if v["ok"].as_bool() == Some(true) => println!("{name}: added. {}", v["text"].as_str().unwrap_or("")),
                Ok(v) => println!("{name}: added, but the server said: {}", v["text"].as_str().unwrap_or("?")),
                Err(e) => println!("{name}: added, but it did not answer yet: {e}"),
            }
        }
        "remove" => {
            let name = p.pos.get(1).ok_or_else(|| anyhow!("usage: aib remote remove <name>"))?;
            let mut all = load_all();
            let before = all.len();
            all.retain(|r| &r.name != name);
            save_all(&all)?;
            println!("{}", if all.len() < before { format!("{name}: removed") } else { format!("no computer named {name:?}") });
        }
        "list" => {
            let all = load_all();
            if all.is_empty() {
                println!("no computers yet. On the other computer: aib serve --show ; then here: aib remote add <name> <host:port> <token>");
            }
            for r in &all {
                if r.tunnel.get("proxy").is_some() {
                    println!("{}: SSH 代理（只读） {}", r.name, r.host);
                } else if r.tunnel.is_null() {
                    println!("{}: {}:{}", r.name, r.host, r.port);
                } else {
                    println!("{}: SSH ({})", r.name, if r.tunnel["paused"] == true { "已暂停" } else { "局域网优先" });
                }
            }
        }
        "ping" => {
            let name = p.pos.get(1).ok_or_else(|| anyhow!("usage: aib remote ping <name>"))?;
            let r = find(name)?;
            let t = std::time::Instant::now();
            let v = call(&r, "default", json!({"op": "hello"}), Duration::from_secs(10)).await?;
            if v["ok"] != true { bail!("{name}: {}", v["text"].as_str().unwrap_or("refused")); }
            let route = v["route"].as_str().map(|s| format!("{s} · ")).unwrap_or_default();
            println!("{name}: {route}{} ({} ms)", v["text"].as_str().unwrap_or(""), t.elapsed().as_millis());
        }
        other => bail!("aib remote: {other:?} is not proxy, discover, add, remove, list, tunnel or ping"),
    }
    Ok(())
}

// ---- the server: `aib serve` ----

fn server_file() -> PathBuf {
    crate::home::root().join("server.json")
}

struct ServerConfig {
    token: String,
    listen: String,
    allow: String,
}

fn load_server(p: &args::Parsed) -> ServerConfig {
    let v: Value = std::fs::read_to_string(server_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    let get = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    ServerConfig {
        token: p.val.get("token").cloned().or_else(|| get("token")).filter(|_| !p.on.contains("regen-token")).unwrap_or_else(super::token),
        listen: p.val.get("listen").cloned().or_else(|| get("listen")).unwrap_or_else(|| format!("0.0.0.0:{DEFAULT_PORT}")),
        allow: p.val.get("allow").cloned().or_else(|| get("allow")).unwrap_or_else(|| "private".into()),
    }
}

fn save_server(c: &ServerConfig) {
    let f = server_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, serde_json::to_string_pretty(&json!({"token": c.token, "listen": c.listen, "allow": c.allow})).unwrap_or_default());
}

/// Which peers may even talk to the server.
enum Allow {
    Any,
    Nets(Vec<(u128, u32, bool)>), // (address bits, prefix length, is v6)
}

fn parse_net(s: &str) -> Result<(u128, u32, bool)> {
    let (ip, len) = s.split_once('/').map(|(a, b)| (a, Some(b))).unwrap_or((s, None));
    let ip: IpAddr = ip.trim().parse().map_err(|_| anyhow!("{s:?} is not an address or a network like 192.168.1.0/24"))?;
    let (bits, max) = match ip.to_canonical() {
        IpAddr::V4(a) => (u32::from(a) as u128, 32),
        IpAddr::V6(a) => (u128::from(a), 128),
    };
    let len = match len {
        Some(l) => l.trim().parse::<u32>().ok().filter(|l| *l <= max).ok_or_else(|| anyhow!("{s:?}: the prefix length must be 0 to {max}"))?,
        None => max,
    };
    Ok((bits, len, max == 128))
}

impl Allow {
    fn parse(spec: &str) -> Result<Allow> {
        let mut nets = Vec::new();
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part {
                "any" | "all" | "*" => return Ok(Allow::Any),
                // the networks that are not the internet: home and office LANs, link-local, this computer
                "private" | "lan" => {
                    for n in ["127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "100.64.0.0/10", "::1/128", "fc00::/7", "fe80::/10"] {
                        nets.push(parse_net(n)?);
                    }
                }
                other => nets.push(parse_net(other)?),
            }
        }
        if nets.is_empty() {
            bail!("--allow needs private, any, or a list of addresses and networks");
        }
        Ok(Allow::Nets(nets))
    }

    fn permits(&self, ip: IpAddr) -> bool {
        let Allow::Nets(nets) = self else { return true };
        let (bits, v6) = match ip.to_canonical() {
            IpAddr::V4(a) => (u32::from(a) as u128, false),
            IpAddr::V6(a) => (u128::from(a), true),
        };
        nets.iter().any(|&(net, len, net_v6)| {
            if net_v6 != v6 {
                return false;
            }
            let total = if v6 { 128 } else { 32 };
            let shift = total - len;
            shift >= 128 || (bits >> shift) == (net >> shift)
        })
    }
}

fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The address other computers can reach this one at.
fn lan_addresses() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
        // no packet is sent: it only asks the system which address it would use to get out
        if s.connect("192.0.2.1:9").is_ok() {
            if let Ok(a) = s.local_addr() {
                if !a.ip().is_loopback() && !a.ip().is_unspecified() {
                    out.push(a.ip().to_string());
                }
            }
        }
    }
    out
}

fn computer_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "this computer".into())
}

fn banner(c: &ServerConfig) {
    let port = c.listen.rsplit_once(':').map(|(_, p)| p).unwrap_or("7799");
    let ips = lan_addresses();
    println!("aib server on {} (listening on {})", computer_name(), c.listen);
    println!("token: {}", c.token);
    println!("allowed: {}", c.allow);
    println!("\nTo control this computer from another one, run there:");
    for ip in if ips.is_empty() { vec!["<this computer's address>".to_string()] } else { ips } {
        println!("  aib remote add {} {ip}:{port} {}", computer_name().to_lowercase().replace(' ', "-"), c.token);
    }
    println!("then:  aib --remote <name> open <url>      (or: aib mcp --remote <name>)");
    if c.allow == "any" {
        println!("\nWARNING: --allow any lets every computer that can reach this port try the token.");
    }
    println!("The connection is not encrypted: use it on a network you trust, or through an SSH tunnel or Tailscale.");
}

pub async fn serve_cmd(p: &args::Parsed) -> Result<()> {
    if p.on.contains("hidden") {
        hide_console();
    }
    if p.on.contains("uninstall") {
        return startup(false, None);
    }
    let c = load_server(p);
    let allow = Allow::parse(&c.allow)?;
    c.listen.parse::<SocketAddr>().map_err(|_| anyhow!("--listen must look like 0.0.0.0:7799 or 192.168.1.5:7799, got {:?}", c.listen))?;
    save_server(&c);
    if p.on.contains("show") {
        banner(&c);
        return Ok(());
    }
    if p.on.contains("install") {
        startup(true, Some(&c))?;
        banner(&c);
        println!("\nInstalled: the server starts when you sign in to Windows. Start it now, in the background: aib serve --start");
        return Ok(());
    }
    if p.on.contains("start") {
        return start_in_background(&c);
    }
    let listener = TcpListener::bind(&c.listen).await.map_err(|e| anyhow!("cannot listen on {}: {e} (is another aib serve running, or the port in use?)", c.listen))?;
    let bound = listener.local_addr()?;
    let _advertisement = if bound.is_ipv4() && !bound.ip().is_loopback() {
        match discovery::announce(bound) {
            Ok(service) => Some(service),
            Err(e) => { eprintln!("LAN discovery unavailable: {e}"); None }
        }
    } else { None };
    banner(&c);
    println!("\nWaiting for connections. Close this window or press Ctrl+C to stop.");
    let (token, allow) = (std::sync::Arc::new(c.token), std::sync::Arc::new(allow));
    loop {
        let Ok((sock, peer)) = listener.accept().await else { continue };
        if !allow.permits(peer.ip()) {
            continue; // dropped without an answer
        }
        let token = token.clone();
        tokio::spawn(async move { handle(sock, &token).await });
    }
}

/// The evidence trail of this computer, for a window on another one: the runs, the log of a run,
/// one screenshot. Only names of the form the trail itself makes are accepted, so a request cannot
/// reach any other file.
fn plain_entry(path: &Path, dir: bool) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return false; }
    }
    if dir { meta.is_dir() } else { meta.is_file() }
}

pub(super) fn evidence_op(op: &str, req: &Value) -> Result<Value> {
    let root = crate::evidence::folder_for_reading();
    let digits = |s: &str, a: char| s.split(a).count() == 2 && s.split(a).all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()));
    match op {
        "evidence_runs" => {
            let mut runs: Vec<(u64, String, usize)> = std::fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    if !digits(&name, '-') || !plain_entry(&e.path(), true) || !plain_entry(&e.path().join("log.jsonl"), false) {
                        return None;
                    }
                    let steps = std::fs::read_to_string(e.path().join("log.jsonl")).map(|t| t.lines().count()).unwrap_or(0);
                    (steps > 0).then(|| (name.split('-').next().and_then(|a| a.parse().ok()).unwrap_or(0), name, steps))
                })
                .collect();
            runs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            runs.truncate(40);
            let list: Vec<Value> = runs.into_iter().map(|(started, run, steps)| json!({"run": run, "started": started, "steps": steps})).collect();
            Ok(json!({"ok": true, "runs": list}))
        }
        "evidence_steps" => {
            let run = req["run"].as_str().unwrap_or("");
            if !digits(run, '-') || !plain_entry(&root.join(run), true) || !plain_entry(&root.join(run).join("log.jsonl"), false) {
                return Ok(json!({"ok": false, "text": "not a run name"}));
            }
            let text = std::fs::read_to_string(root.join(run).join("log.jsonl")).unwrap_or_default();
            let text: String = if text.len() > 2_000_000 { text.lines().rev().take(2000).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n") } else { text };
            Ok(json!({"ok": true, "text": text}))
        }
        _ => {
            let (run, file) = (req["run"].as_str().unwrap_or(""), req["file"].as_str().unwrap_or(""));
            let file_ok = file.len() <= 40 && file.ends_with(".jpg") && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            if !digits(run, '-') || !file_ok || file.contains("..") {
                return Ok(json!({"ok": false, "text": "not a screenshot name"}));
            }
            let path = root.join(run).join(file);
            if !plain_entry(&root.join(run), true) || !plain_entry(&path, false) {
                return Ok(json!({"ok": false, "text": "no such screenshot"}));
            }
            match std::fs::read(path) {
                Ok(b) if b.len() <= 12_000_000 => {
                    use base64::Engine;
                    Ok(json!({"ok": true, "data": base64::engine::general_purpose::STANDARD.encode(b)}))
                }
                Ok(_) => Ok(json!({"ok": false, "text": "too big"})),
                Err(_) => Ok(json!({"ok": false, "text": "no such screenshot"})),
            }
        }
    }
}

/// Every host this computer has site memory for (see `remember`/`recall`), for a window on
/// another computer. Only `memory`'s own file names (`<host or host_port>.json`) are read, so a
/// request cannot reach any other file.
fn memory_list_op() -> Result<Value> {
    memory_list_from(&crate::home::root().join("memory"))
}

fn memory_list_from(root: &std::path::Path) -> Result<Value> {
    let mut hosts: Vec<Value> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                return None;
            }
            let stem = path.file_stem()?.to_str()?.to_string();
            // `memory` turns the one colon a dev host:port can have into '_' for the file name; a
            // host never has a literal underscore (it is only letters, digits, '.', '-'), so this
            // is always safe to undo
            let host = stem.replacen('_', ":", 1);
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            let entries: Vec<Value> = v["entries"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(name, e)| {
                    json!({"name": name, "locator": e["target"].is_object(), "note": e["note"].as_str(),
                           "saved_at": e["saved_at"].as_u64().unwrap_or(0), "misses": e["misses"].as_u64().unwrap_or(0)})
                })
                .collect();
            (!entries.is_empty()).then(|| json!({"host": host, "entries": entries}))
        })
        .collect();
    hosts.sort_by(|a, b| a["host"].as_str().unwrap_or("").cmp(b["host"].as_str().unwrap_or("")));
    Ok(json!({"ok": true, "hosts": hosts}))
}

async fn reply(wr: &mut tokio::net::tcp::OwnedWriteHalf, v: Value) {
    let _ = wr.write_all(format!("{v}\n").as_bytes()).await;
    let _ = wr.flush().await;
}

async fn handle(sock: TcpStream, token: &str) {
    use tokio::io::AsyncReadExt;
    let (rd, mut wr) = sock.into_split();
    let mut lines = BufReader::new(rd.take(16 * 1024 * 1024)).lines();
    let Ok(Ok(Some(line))) = tokio::time::timeout(Duration::from_secs(10), lines.next_line()).await else { return };
    let Ok(mut req) = serde_json::from_str::<Value>(&line) else {
        reply(&mut wr, json!({"ok": false, "text": "not a request"})).await;
        return;
    };
    if !same(req["token"].as_str().unwrap_or(""), token) {
        tokio::time::sleep(Duration::from_millis(400)).await; // a guess costs time
        reply(&mut wr, json!({"ok": false, "text": "wrong token"})).await;
        return;
    }
    let session = req["session"].as_str().unwrap_or("default").to_string();
    if !valid_name(&session) {
        reply(&mut wr, json!({"ok": false, "text": format!("a session name is letters, digits, . _ - (at most 40), got {session:?}")})).await;
        return;
    }
    let op = req["op"].as_str().unwrap_or("").to_string();
    let answer = match op.as_str() {
        "hello" => Ok(json!({"ok": true, "text": format!("aib server {} on {}", env!("CARGO_PKG_VERSION"), computer_name())})),
        "sessions" => Ok(json!({"ok": true, "text": status_lines().await.join("\n")})),
        "stop_all" => {
            let mut n = 0;
            for s in session_names() {
                if request(&s, json!({"op": "stop"}), false, Duration::from_secs(30)).await.is_ok() {
                    n += 1;
                }
            }
            Ok(json!({"ok": true, "text": format!("stopped {n} session(s)")}))
        }
        "evidence_runs" | "evidence_steps" | "evidence_shot" => evidence_op(&op, &req),
        "memory_list" => memory_list_op(),
        "plugin_task" => crate::plugin::task(&req).map(|result| json!({"ok":true,"result":result})),
        "plugin" | "plugin_catalog" | "ping" | "stop" | "call" => {
            if let Some(o) = req.as_object_mut() {
                o.remove("token");
                o.remove("session");
                // the folder a command was typed in belongs to the other computer
                o.insert("cwd".into(), Value::Null);
            }
            request(&session, req, op == "call", REMOTE_WAIT).await
        }
        other => Ok(json!({"ok": false, "text": format!("unknown request {other:?}")})),
    };
    let v = answer.unwrap_or_else(|e| json!({"ok": false, "text": e.to_string()}));
    reply(&mut wr, v).await;
}

// ---- starting with Windows ----

/// Take this process's console window off the screen (a server that started at sign-in should not
/// leave a black window on the desktop).
fn hide_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetConsoleWindow() -> *mut std::ffi::c_void;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn ShowWindow(hwnd: *mut std::ffi::c_void, cmd: i32) -> i32;
        }
        // SAFETY: plain Win32 calls on this process's own console window; no window is harmless.
        unsafe {
            let w = GetConsoleWindow();
            if !w.is_null() {
                ShowWindow(w, 0); // SW_HIDE
            }
        }
    }
}

/// Start the server now, in the background, out of the shell this was typed in (a server started
/// from an SSH session would end with it): Windows' own task scheduler runs it, once, as this user.
fn start_in_background(c: &ServerConfig) -> Result<()> {
    if !cfg!(windows) {
        bail!("--start is for Windows; on other systems run `aib serve` from your own service manager (or nohup)");
    }
    use std::process::Command;
    let port: u16 = c.listen.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).unwrap_or(DEFAULT_PORT);
    let up = || std::net::TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(400)).is_ok();
    if up() {
        println!("The server is already running on port {port}.");
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let exe = exe.display().to_string().trim_start_matches(r"\\?\").to_string();
    const TASK: &str = "aib-server-start";
    let made = Command::new("schtasks").args(["/create", "/tn", TASK, "/tr", &format!("\"{exe}\" serve --hidden"), "/sc", "once", "/st", "23:59", "/f"]).output()?;
    if !made.status.success() {
        bail!("could not schedule the start: {}", String::from_utf8_lossy(&made.stderr).trim());
    }
    let ran = Command::new("schtasks").args(["/run", "/tn", TASK]).output()?;
    if !ran.status.success() {
        let _ = Command::new("schtasks").args(["/delete", "/tn", TASK, "/f"]).output();
        bail!("could not start it: {}", String::from_utf8_lossy(&ran.stderr).trim());
    }
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < end && !up() {
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = Command::new("schtasks").args(["/delete", "/tn", TASK, "/f"]).output(); // it has done its job
    if up() {
        println!("The server is running in the background on port {port}.");
        Ok(())
    } else {
        bail!("the server did not come up within 10 s (run `aib serve` in a window to see why)")
    }
}

/// A startup entry for the signed-in user (no administrator needed): a hidden window that runs
/// `aib serve`. The saved configuration (token, port, allow list) is what it uses.
fn startup(on: bool, c: Option<&ServerConfig>) -> Result<()> {
    if !cfg!(windows) {
        bail!("--install and --uninstall set up a Windows startup entry; on other systems start `aib serve` from your own service manager");
    }
    use std::process::Command;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if !on {
        let ok = Command::new("reg").args(["delete", KEY, "/v", "AibServer", "/f"]).output().is_ok_and(|o| o.status.success());
        println!("{}", if ok { "The startup entry was removed. A server that is running stays until you close it." } else { "There was no startup entry." });
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let exe = exe.display().to_string().trim_start_matches(r"\\?\").to_string();
    let cmd = format!("\"{exe}\" serve --hidden");
    let out = Command::new("reg").args(["add", KEY, "/v", "AibServer", "/t", "REG_SZ", "/d", &cmd, "/f"]).output()?;
    if !out.status.success() {
        bail!("could not write the startup entry: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    // the first time it listens Windows asks to allow it through the firewall; with administrator
    // rights the rule can be made here: any network profile (a home network is often classed as
    // Public), but only from the local subnet (and Tailscale's range)
    if let Some(c) = c {
        let port = c.listen.rsplit_once(':').map(|(_, p)| p).unwrap_or("7799");
        let rule = Command::new("netsh")
            .args(["advfirewall", "firewall", "add", "rule", "name=aib server", "dir=in", "action=allow", "protocol=TCP", &format!("localport={port}"), "profile=any", "remoteip=LocalSubnet,100.64.0.0/10", &format!("program={exe}")])
            .output();
        if !rule.is_ok_and(|o| o.status.success()) {
            println!("(No firewall rule was added: that needs administrator rights. When the server first listens, allow it in the Windows dialog, or run this once as administrator:\n netsh advfirewall firewall add rule name=\"aib server\" dir=in action=allow protocol=TCP localport={port} profile=any remoteip=LocalSubnet,100.64.0.0/10)");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_lists() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let lan = Allow::parse("private").unwrap();
        assert!(lan.permits(ip("192.168.1.20")) && lan.permits(ip("10.2.3.4")) && lan.permits(ip("127.0.0.1")) && lan.permits(ip("172.20.0.1")));
        assert!(!lan.permits(ip("8.8.8.8")) && !lan.permits(ip("172.32.0.1")) && !lan.permits(ip("2001:db8::1")));
        let one = Allow::parse("192.168.1.0/24, 203.0.113.7").unwrap();
        assert!(one.permits(ip("192.168.1.250")) && one.permits(ip("203.0.113.7")));
        assert!(!one.permits(ip("192.168.2.1")) && !one.permits(ip("203.0.113.8")));
        assert!(Allow::parse("any").unwrap().permits(ip("8.8.8.8")));
        assert!(Allow::parse("nonsense").is_err() && Allow::parse("10.0.0.0/40").is_err() && Allow::parse(" ").is_err());
        // an IPv4 address that arrives as ::ffff:a.b.c.d is still that address
        assert!(lan.permits(ip("::ffff:192.168.1.5")));
    }

    #[test]
    fn tokens_compare_whole() {
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab") && !same("", "a"));
    }

    #[test]
    fn memory_list_reads_hosts_and_skips_junk() {
        let d = std::env::temp_dir().join(format!("aib-memlist-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("example.com.json"),
            r#"{"next_seq":2,"entries":{"search box":{"target":{"role":"searchbox"},"note":"a note","saved_at":1700000000,"seq":2,"misses":1}}}"#,
        )
        .unwrap();
        // a dev host's port, kept as '_' in the file name, comes back as a colon
        std::fs::write(d.join("localhost_3000.json"), r#"{"next_seq":1,"entries":{"e":{"saved_at":1,"seq":1,"misses":0}}}"#).unwrap();
        // an empty one (every entry already forgotten) and a non-memory file are both ignored
        std::fs::write(d.join("empty.com.json"), r#"{"next_seq":0,"entries":{}}"#).unwrap();
        std::fs::write(d.join("readme.txt"), b"not memory").unwrap();

        let v = memory_list_from(&d).unwrap();
        let hosts = v["hosts"].as_array().unwrap();
        assert_eq!(hosts.len(), 2, "{v}");
        let example = hosts.iter().find(|h| h["host"] == "example.com").unwrap();
        let entry = &example["entries"][0];
        assert_eq!(entry["name"], "search box");
        assert_eq!(entry["locator"], true);
        assert_eq!(entry["note"], "a note");
        assert_eq!(entry["misses"], 1);
        assert!(hosts.iter().any(|h| h["host"] == "localhost:3000"), "{v}");

        let _ = std::fs::remove_dir_all(&d);
    }
}
