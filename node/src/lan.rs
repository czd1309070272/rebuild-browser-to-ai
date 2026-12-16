//! Single owner, single active fixture. No arbitrary local paths or browser URLs on the wire.
use super::*;
use aib_link::{Answer, Identity, Message, discovery, fingerprint, lan, pair_code, receive, send};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{Instant, timeout},
};

fn dir() -> PathBuf {
    aib_runtime::home::root().join("node")
}
fn owner(dir: &Path) -> Result<Option<String>> {
    let path = dir.join("owner");
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some(fs::read_to_string(path)?))
}

fn reserve(dir: &Path, r: &Request) -> Result<(), Fault> {
    let path = dir
        .join("requests")
        .join(fingerprint(&format!("{}/{}", r.target.gateway, r.id)));
    let hash = fingerprint(&serde_json::to_string(r).map_err(|_| Fault::Invalid)?);
    match fs::File::create_new(&path) {
        Ok(mut file) => file
            .write_all(hash.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| Fault::Unknown),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let old = fs::read_to_string(path).map_err(|_| Fault::Unknown)?;
            if old.len() == 64 && old != hash {
                Err(Fault::Conflict)
            } else {
                Err(Fault::Unknown)
            }
        }
        Err(_) => Err(Fault::Busy),
    }
}

struct Host {
    dir: PathBuf,
    identity: Identity,
    worker: Worker,
    last: Instant,
    commands: tokio::sync::mpsc::Receiver<String>,
}
impl Host {
    async fn handle(&mut self, mut socket: TcpStream) -> Result<()> {
        let owner = owner(&self.dir)?;
        let auth = self.identity.acceptor(owner.as_deref())?;
        let (mut tls, msg) = timeout(Duration::from_secs(4), async {
            send(&mut socket, &self.identity.cert).await?;
            let mut stream = auth.accept(socket).await?;
            if let Some(peer) = &owner {
                ensure!(
                    stream
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|c| c.first())
                        .is_some_and(|c| STANDARD.encode(c) == *peer),
                    "wrong peer"
                );
            }
            let message: Message = receive(&mut stream, 8192).await?;
            Ok::<_, anyhow::Error>((stream, message))
        })
        .await??;
        let answer = match (owner, msg) {
            (None, Message::Pair(cert)) if cert.len() < 4096 => {
                self.identity.acceptor(Some(&cert))?;
                let code = pair_code(&fingerprint(&cert), &self.identity.id());
                let nonce = format!("{:08x}", rand::random::<u32>());
                println!("PAIR {code} {nonce}   Compare with gateway. Type {nonce} to allow once.");
                let confirmed = timeout(Duration::from_secs(45), self.commands.recv())
                    .await
                    .ok()
                    .flatten();
                if confirmed.as_deref() == Some("stop") {
                    self.commands.close();
                }
                if confirmed.as_deref() == Some(&nonce) {
                    let mut f = fs::File::create_new(self.dir.join("owner"))?;
                    f.write_all(cert.as_bytes())?;
                    f.sync_all()?;
                    Answer::Paired
                } else {
                    Answer::Denied
                }
            }
            (Some(_), Message::Revoke) => {
                fs::remove_file(self.dir.join("owner"))?;
                self.worker.close().await;
                Answer::Revoked
            }
            (Some(peer), Message::Run(r)) => {
                let mut g = local();
                g.target.gateway = fingerprint(&peer);
                g.target.device = self.identity.id();
                let id = r.id.clone();
                let result = match r.check(&g, &CAPS, now()).and_then(|_| {
                    if r.deadline_ms > now().saturating_add(120000) {
                        return Err(Fault::Invalid);
                    }
                    if r.action == Action::Health {
                        Ok(())
                    } else {
                        reserve(&self.dir, &r)
                    }
                }) {
                    Err(e) => Err(e),
                    Ok(()) => {
                        if r.action != Action::Health {
                            self.last = Instant::now()
                        }
                        self.worker.seen.clear();
                        self.worker.dispatch(r, &g).await
                    }
                };
                Answer::Reply(Reply {
                    version: VERSION,
                    id,
                    result,
                })
            }
            _ => Answer::Denied,
        };
        timeout(Duration::from_secs(5), send(&mut tls, &answer)).await??;
        Ok(())
    }
}

pub async fn run(addr: SocketAddr) -> Result<()> {
    ensure!(lan(addr), "bind to one private IPv4 address");
    let dir = dir();
    fs::create_dir_all(dir.join("requests"))?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("service.lock"))?;
    lock.try_lock()?;
    let identity = Identity::load(&dir)?;
    let listener = TcpListener::bind(addr).await?;
    let mdns = if !addr.ip().is_loopback() {
        Some(discovery::announce(&identity.id(), addr)?)
    } else {
        None
    };
    println!("READY {} {addr}", identity.id());
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if tx.blocking_send(line.trim().to_string()).is_err() {
                break;
            }
        }
    });
    let mut host = Host {
        dir,
        identity,
        worker: Worker::default(),
        last: Instant::now(),
        commands: rx,
    };
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut paused = false;
    loop {
        tokio::select! {
            command=host.commands.recv()=>match command.as_deref(){
                None|Some("stop")=>break,
                Some("pause")=>{paused=true;host.worker.close().await;println!("PAUSED");}
                Some("resume")=>{paused=false;println!("RESUMED");}
                Some("revoke")=>{
                    if owner(&host.dir)?.is_some(){fs::remove_file(host.dir.join("owner"))?;}
                    host.worker.close().await;
                    println!("REVOKED");
                }
                _=>{}
            },
            _=tick.tick()=>if host.last.elapsed()>Duration::from_secs(600){host.worker.close().await},
            next=listener.accept()=>{
                let (socket,peer)=next?;
                if !paused&&lan(peer){let _=host.handle(socket).await;}
            }
        }
    }
    host.worker.close().await;
    if let Some(d) = mdns {
        let _ = d.shutdown();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservation_survives_new_worker() {
        let dir = std::env::temp_dir().join(format!("aib-reserve-{:032x}", rand::random::<u128>()));
        fs::create_dir_all(dir.join("requests")).unwrap();
        let mut r = Request {
            id: "test".into(),
            target: local().target,
            action: Action::Open,
            draft: None,
            site: "fixture".into(),
            version: VERSION,
            deadline_ms: 1000,
        };
        assert_eq!(reserve(&dir, &r), Ok(()));
        assert_eq!(reserve(&dir, &r), Err(Fault::Unknown));
        r.action = Action::Close;
        assert_eq!(reserve(&dir, &r), Err(Fault::Conflict));
        fs::remove_dir_all(dir).unwrap();
    }
}
