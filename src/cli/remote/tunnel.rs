//! One OpenSSH supervisor per paired device. Only the local, trusted
//! registry chooses SSH profiles. Never replay an application request.
use super::*;
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use std::{fs, process::Stdio, sync::Arc};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    time::{Instant, sleep, timeout},
};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
struct Peer {
    config: PathBuf,
    alias: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Policy {
    lan: Peer,
    wan: Peer,
    port: u16,
    paused: bool,
    generation: String,
}

impl Policy {
    fn validate(&self) -> Result<()> {
        for p in [&self.lan, &self.wan] {
            ensure!(
                valid_name(&p.alias)
                    && !p.alias.starts_with('-')
                    && p.config.is_absolute()
                    && p.config.is_file(),
                "请检查 SSH 配置文件与主机别名"
            );
        }
        ensure!(self.port != 0, "无效的服务端口");
        Ok(())
    }
}

fn policy(r: &Remote) -> Result<Policy> {
    let c: Policy = serde_json::from_value(r.tunnel.clone())?;
    ensure!(!c.paused, "隧道已暂停");
    c.validate()?;
    Ok(c)
}
fn dir(name: &str) -> PathBuf {
    let key: String = name.bytes().map(|b| format!("{b:02x}")).collect();
    crate::home::root().join("tunnels").join(key)
}
fn publish(d: &Path, value: Value) -> Result<()> {
    let temp = d.join("state.tmp");
    fs::write(&temp, serde_json::to_vec(&value)?)?;
    fs::rename(temp, d.join("state.json"))?;
    Ok(())
}
fn state(d: &Path) -> Value {
    fs::read(d.join("state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn lock(d: &Path) -> Result<fs::File> {
    fs::create_dir_all(d)?;
    Ok(fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(d.join("owner.lock"))?)
}
fn command(exe: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(exe);
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    c.creation_flags(0x08000000);
    c
}

pub(super) async fn manage(args: &[String]) -> Result<()> {
    let [name, action, rest @ ..] = args else {
        bail!(
            "usage: aib remote tunnel NAME LAN_CONFIG LAN_ALIAS WAN_CONFIG WAN_ALIAS [PORT] | status | pause | resume | reconnect | off"
        )
    };
    let mut all = load_all();
    let r = all
        .iter_mut()
        .find(|r| r.name == *name)
        .ok_or_else(|| anyhow!("请先配对设备"))?;
    ensure!(r.tunnel.get("proxy").is_none(), "SSH 只读代理不使用端口转发");
    match action.as_str() {
        "status" => {
            if r.tunnel.is_null() {
                println!("未启用 SSH 托管");
                return Ok(());
            }
            if r.tunnel["paused"] == true {
                println!("隧道已暂停");
                return Ok(());
            }
            let d = dir(name);
            let s = state(&d);
            if lock(&d)?.try_lock().is_ok() || s["generation"] != r.tunnel["generation"] {
                println!("待连接")
            } else {
                println!("{}", s["status"].as_str().unwrap_or("连接中"))
            }
            return Ok(());
        }
        "off" => r.tunnel = Value::Null,
        "pause" | "resume" | "reconnect" => {
            ensure!(!r.tunnel.is_null(), "未启用 SSH 托管");
            r.tunnel["paused"] = json!(action == "pause");
            r.tunnel["generation"] = json!(token());
        }
        _ => {
            ensure!(
                (3..=4).contains(&rest.len()),
                "需要局域网和公网两组 SSH 配置路径与别名"
            );
            let c = Policy {
                lan: Peer {
                    config: action.into(),
                    alias: rest[0].clone(),
                },
                wan: Peer {
                    config: (&rest[1]).into(),
                    alias: rest[2].clone(),
                },
                port: rest
                    .get(3)
                    .map(|s| s.parse())
                    .transpose()?
                    .unwrap_or(DEFAULT_PORT),
                paused: false,
                generation: token(),
            };
            c.validate()?;
            r.tunnel = serde_json::to_value(c)?;
        }
    }
    let r = r.clone();
    save_all(&all)?;
    if r.tunnel.is_null() || r.tunnel["paused"] == true {
        println!(
            "{name}: {}",
            if r.tunnel.is_null() {
                "已恢复原地址"
            } else {
                "已暂停"
            }
        );
    } else {
        let (_, label) = connect(&r).await?;
        println!("{name}: {label}");
    }
    Ok(())
}

#[cfg(not(windows))]
fn start_worker(name: &str) -> Result<()> {
    let mut child = command(std::env::current_exe()?)
        .args(["remote", "__supervise", name])
        .spawn()?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

// Do not inherit any handles. Parallel PowerShell pipelines may have unrelated
// inheritable pipe writers even when our own stdout/stderr are redirected.
#[cfg(windows)]
fn start_worker(name: &str) -> Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null};
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    ensure!(valid_name(name), "无效设备名称");
    let exe = std::env::current_exe()?;
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    // AIB's validated device names contain no spaces, quotes or escapes.
    let mut line: Vec<u16> = format!("aib remote __supervise {name}\0")
        .encode_utf16()
        .collect();
    let mut startup = STARTUPINFOW::default();
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut proc = PROCESS_INFORMATION::default();
    // SAFETY: buffers remain live and NUL-terminated through the call, no
    // handles are inherited, and both returned handles are closed on success.
    unsafe {
        if CreateProcessW(
            path.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NO_WINDOW,
            null(),
            null(),
            &startup,
            &mut proc,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        CloseHandle(proc.hThread);
        CloseHandle(proc.hProcess);
    }
    Ok(())
}

// A per-generation greeting keeps stale state and reused ports from receiving
// credentials. The supervisor itself never substitutes the caller's AIB token.
pub(super) async fn connect(r: &Remote) -> Result<(TcpStream, String)> {
    let c = policy(r)?;
    let d = dir(&r.name);
    let file = lock(&d)?;
    let start = Instant::now();
    let mut launched = false;
    loop {
        let st = state(&d);
        if find(&r.name)?.tunnel != r.tunnel {
            bail!("隧道配置已变更");
        }
        if file.try_lock().is_ok() {
            file.unlock()?;
            if !launched {
                start_worker(&r.name)?;
                launched = true;
            }
        } else if st["generation"] == c.generation {
            if let (Some(port), Some(key), Some(label)) = (
                st["port"].as_u64(),
                st["key"].as_str(),
                st["status"].as_str(),
            ) {
                let handshake = async {
                    let mut s = TcpStream::connect(("127.0.0.1", u16::try_from(port)?)).await?;
                    let mut buf = vec![0; key.len()];
                    s.read_exact(&mut buf).await?;
                    ensure!(buf == key.as_bytes(), "隧道已更换");
                    Ok::<_, anyhow::Error>(s)
                };
                if let Ok(Ok(s)) = timeout(Duration::from_secs(2), handshake).await {
                    return Ok((s, label.into()));
                }
            }
            if st["blocked"] == true {
                bail!("{}", st["status"])
            }
        }
        ensure!(
            start.elapsed() < Duration::from_secs(16),
            "SSH 隧道未就绪，{}",
            st["status"].as_str().unwrap_or("请检查 SSH 配置")
        );
        sleep(Duration::from_millis(100)).await;
    }
}

struct Link {
    child: std::sync::Mutex<Child>,
    port: u16,
    lan: bool,
}
impl Link {
    fn label(&self) -> &'static str {
        if self.lan {
            "局域网 · SSH"
        } else {
            "公网 · SSH"
        }
    }
    async fn check(&self, r: &Remote) -> Result<bool> {
        if self.child.lock().unwrap().try_wait()?.is_some() {
            return Ok(false);
        }
        let probe = async {
            let mut sock = TcpStream::connect(("127.0.0.1", self.port)).await?;
            sock.write_all(format!("{}\n", json!({"op":"hello","token":r.token})).as_bytes())
                .await?;
            let line = BufReader::new(sock.take(4096)).lines().next_line().await?;
            Ok::<_, std::io::Error>(line)
        };
        let Ok(Ok(Some(line))) = timeout(Duration::from_secs(3), probe).await else {
            return Ok(false);
        };
        let v: Value = serde_json::from_str(&line)?;
        ensure!(
            v["ok"] == true
                && v["text"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("aib server ")),
            "AIB 身份校验失败，请检查配对"
        );
        Ok(true)
    }
}

// Only connection unavailability permits fallback. An authentication error
// must propagate without polling the second future.
async fn preferred<T>(
    lan: impl Future<Output = Result<Option<T>>>,
    wan: impl Future<Output = Result<Option<T>>>,
) -> Result<Option<T>> {
    match lan.await? {
        Some(link) => Ok(Some(link)),
        None => wan.await,
    }
}

async fn dial(c: &Policy, r: &Remote, lan: bool) -> Result<Option<Link>> {
    let peer = if lan { &c.lan } else { &c.wan };
    let port = TcpListener::bind(("127.0.0.1", 0))
        .await?
        .local_addr()?
        .port();
    #[cfg(windows)]
    let ssh = PathBuf::from(
        std::env::var_os("SystemRoot").ok_or_else(|| anyhow!("找不到 Windows 系统目录"))?,
    )
    .join("System32/OpenSSH/ssh.exe");
    #[cfg(not(windows))]
    let ssh = "ssh";
    let mut child = command(ssh)
        .kill_on_drop(true)
        .args([
            "-N",
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ServerAliveInterval=5",
            "-o",
            "ServerAliveCountMax=2",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            if lan {
                "ConnectTimeout=2"
            } else {
                "ConnectTimeout=5"
            },
            "-F",
        ])
        .arg(&peer.config)
        .arg("-L")
        .arg(format!("127.0.0.1:{port}:127.0.0.1:{}", c.port))
        .arg(&peer.alias)
        .stderr(Stdio::piped())
        .spawn()?;
    let stderr = child.stderr.take().unwrap();
    let log = tokio::spawn(async move {
        let mut msg = Vec::new();
        let _ = stderr.take(16384).read_to_end(&mut msg).await;
        String::from_utf8_lossy(&msg).to_lowercase()
    });
    let link = Link {
        child: std::sync::Mutex::new(child),
        port,
        lan,
    };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(if lan { 4 } else { 8 }) {
        sleep(Duration::from_millis(100)).await;
        if link.child.lock().unwrap().try_wait()?.is_some() {
            let msg = log.await?;
            ensure!(
                ![
                    "host key verification failed",
                    "remote host identification has changed",
                    "permission denied",
                    "no matching host key"
                ]
                .iter()
                .any(|s| msg.contains(s)),
                "SSH 身份校验失败，请检查主机指纹或密钥"
            );
            return Ok(None);
        }
        if link.check(r).await? {
            return Ok(Some(link));
        }
    }
    Ok(None)
}

// Each accepted request pins its SSH child until EOF. A healthy WAN connection
// keeps serving requests while we probe LAN, including during a switch back.
async fn relay(
    listener: TcpListener,
    route: tokio::sync::watch::Receiver<Option<(Arc<Link>, String)>>,
) {
    while let Ok((mut client, _)) = listener.accept().await {
        let Some((link, key)) = route.borrow().clone() else {
            continue;
        };
        if !matches!(link.child.lock().unwrap().try_wait(), Ok(None)) {
            continue;
        }
        tokio::spawn(async move {
            let Ok(mut ssh) = TcpStream::connect(("127.0.0.1", link.port)).await else {
                return;
            };
            if client.write_all(key.as_bytes()).await.is_ok() {
                let _ = timeout(
                    Duration::from_secs(250),
                    tokio::io::copy_bidirectional(&mut client, &mut ssh),
                )
                .await;
            }
            drop(link);
        });
    }
}

pub(super) async fn supervise(name: &str) -> Result<()> {
    let d = dir(name);
    let owner = lock(&d)?;
    if owner.try_lock().is_err() {
        return Ok(());
    }
    crate::cdp::tie_children_to_us();
    let r = find(name)?;
    let c = policy(&r)?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let (tx, rx) = tokio::sync::watch::channel(None);
    let server = tokio::spawn(relay(listener, rx));
    let mut active: Option<Arc<Link>> = None;
    let mut probe = Instant::now();
    let mut prefer = probe;
    let mut backoff = 1;
    let mut blocked = false;
    let report = |status: &str, blocked: bool| {
        publish(
            &d,
            json!({"generation":c.generation,"status":status,"blocked":blocked}),
        )
    };
    report("SSH 连接中", false)?;
    let changed = async {
        while find(name).is_ok_and(|now| now.tunnel == r.tunnel && now.token == r.token) {
            sleep(Duration::from_millis(400)).await;
        }
    };
    tokio::pin!(changed);
    while !server.is_finished() {
        if !blocked && Instant::now() >= probe {
            let attempt = async {
                if let Some(link) = &active {
                    if link.check(&r).await? {
                        if !link.lan && Instant::now() >= prefer {
                            prefer = Instant::now() + Duration::from_secs(15);
                            return dial(&c, &r, true).await;
                        }
                        return Ok(None);
                    }
                    tx.send_replace(None);
                    active = None;
                    report("连接中断，正在重连", false)?;
                }
                let result = preferred(dial(&c, &r, true), dial(&c, &r, false)).await;
                prefer = Instant::now() + Duration::from_secs(15);
                result
            };
            let result: Result<Option<Link>> = tokio::select! {
                biased;
                _=&mut changed=>break,
                result=attempt=>result,
            };
            match result {
                Ok(Some(link)) => {
                    let key = token();
                    let link = Arc::new(link);
                    tx.send_replace(Some((link.clone(), key.clone())));
                    publish(
                        &d,
                        json!({"generation":c.generation,"key":key,"status":link.label(),"port":port,"ssh_pid":link.child.lock().unwrap().id()}),
                    )?;
                    active = Some(link);
                    backoff = 1;
                }
                Ok(None) if active.is_none() => {
                    report("两条线路均不可用，自动重连中", false)?;
                    backoff = (backoff * 2).min(30);
                }
                Ok(None) => {}
                Err(e) => {
                    tx.send_replace(None);
                    active = None;
                    blocked = true;
                    report(&format!("{e}，修复后请点重连"), true)?;
                }
            }
            probe =
                Instant::now() + Duration::from_secs(if active.is_some() { 3 } else { backoff });
        }
        tokio::select! {
            _=&mut changed=>break,
            _=sleep(Duration::from_millis(400))=>{},
        }
    }
    server.abort();
    let _ = fs::remove_file(d.join("state.json"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_unavailable_lan_can_fall_back() {
        let unexpected = || async { panic!("public SSH was attempted") };
        assert_eq!(
            preferred(async { Ok(Some(1)) }, unexpected())
                .await
                .unwrap(),
            Some(1)
        );
        assert!(
            preferred::<i32>(async { bail!("host key mismatch") }, unexpected())
                .await
                .is_err()
        );
        assert_eq!(
            preferred(async { Ok(None) }, async { Ok(Some(2)) })
                .await
                .unwrap(),
            Some(2)
        );
        assert!(
            preferred::<i32>(async { Ok(None) }, async { Ok(None) })
                .await
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn only_one_owner_and_atomic_status() {
        let d = std::env::temp_dir().join(format!("aib-tunnel-{}", token()));
        let a = lock(&d).unwrap();
        let b = lock(&d).unwrap();
        a.try_lock().unwrap();
        assert!(b.try_lock().is_err());
        publish(&d, json!({"port":1234})).unwrap();
        publish(&d, json!({"blocked":true})).unwrap();
        assert!(state(&d)["port"].is_null());
        drop(a);
        b.try_lock().unwrap();
        drop(b);
        fs::remove_file(d.join("state.json")).unwrap();
        fs::remove_file(d.join("owner.lock")).unwrap();
        fs::remove_dir(d).unwrap();
    }
}
