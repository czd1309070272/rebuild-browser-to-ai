//! Separate registry from legacy remotes. Only health is retried across addresses.
#[path = "gateway_hub.rs"]
pub(crate) mod hub;
#[path = "gateway_watch.rs"]
mod watch;
use aib_link::{Answer, Identity, Message, discovery, exchange, lan, pair_code, valid_pin};
use aib_protocol::{Action, Request, Target, VERSION};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize)]
struct Row {
    id: String,
    name: String,
    address: SocketAddr,
    paused: bool,
    #[serde(default)]
    shared: bool,
}
fn root() -> PathBuf {
    crate::home::root().join("gateway")
}
fn file(id: &str) -> Result<PathBuf> {
    ensure!(valid_pin(id), "invalid node ID");
    Ok(root().join("nodes").join(id))
}
fn save(row: &Row) -> Result<()> {
    let p = file(&row.id)?;
    let t = p.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&t, serde_json::to_vec(row)?)?;
    fs::rename(t, p)?;
    Ok(())
}
fn get(id: &str) -> Result<Row> {
    let row: Row = serde_json::from_slice(&fs::read(file(id)?)?)?;
    ensure!(row.id == id && lan(row.address), "invalid node record");
    Ok(row)
}
async fn request(me: &Identity, row: &Row, action: Action) -> Result<String> {
    ensure!(!row.paused, "node paused");
    let id = format!("{:032x}", rand::random::<u128>());
    request_id(
        me,
        row,
        action,
        None,
        id,
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64 + 60_000,
    )
    .await
}
async fn request_id(
    me: &Identity,
    row: &Row,
    action: Action,
    draft: Option<aib_protocol::Draft>,
    id: String,
    deadline_ms: u64,
) -> Result<String> {
    let target = Target {
        workspace: "local".into(),
        actor: "operator".into(),
        gateway: me.id(),
        device: row.id.clone(),
        session: "trial".into(),
    };
    let req = Request {
        target,
        action,
        draft,
        site: "fixture".into(),
        id: id.clone(),
        version: VERSION,
        deadline_ms,
    };
    let Answer::Reply(reply) = exchange(me, row.address, &row.id, &Message::Run(req)).await? else {
        bail!("node denied request")
    };
    ensure!(
        reply.id == id && reply.version == VERSION,
        "unexpected reply"
    );
    reply.result.map_err(|e| anyhow::anyhow!("{e:?}"))
}
async fn update(me: &Identity, dir: &Path, scan: bool) -> Result<serde_json::Value> {
    let mut found = if scan {
        discovery::scan().await?
    } else {
        Default::default()
    };
    let mut nodes = Vec::new();
    for entry in fs::read_dir(dir)? {
        let id = entry?.file_name().to_string_lossy().into_owned();
        if !valid_pin(&id) {
            continue;
        }
        let mut row = get(&id)?;
        let addresses = found.remove(&id).unwrap_or_default().addresses;
        let old = row.address;
        let mut online = false;
        if !row.paused {
            for address in std::iter::once(old).chain(addresses.into_iter().filter(|a| *a != old)) {
                row.address = address;
                if request(me, &row, Action::Health).await.is_ok() {
                    online = true;
                    if old != address {
                        save(&row)?
                    }
                    break;
                }
            }
        }
        if !online {
            row.address = old;
        }
        nodes.push(serde_json::json!({"node":row,"online":online}));
    }
    Ok(
        serde_json::json!({"hub":hub::state()?,"host_shared":root().join("share-host").exists(),"watching":watch::running()? && root().join("watch.enabled").exists(),"gateway":me.id(),"nodes":nodes,"candidates":found}),
    )
}
fn lock() -> Result<fs::File> {
    let f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(root().join("registry.lock"))?;
    f.try_lock()?;
    Ok(f)
}
pub async fn run(args: &[String]) -> Result<()> {
    let dir = root().join("nodes");
    fs::create_dir_all(&dir)?;
    let me = Identity::load(&root())?;
    let cmd = args.first().map(String::as_str).unwrap_or("list");
    if matches!(cmd, "start" | "stop" | "watch") {
        return watch::supervisor(cmd, &me).await;
    }
    if matches!(cmd, "join" | "leave" | "share-host" | "unshare-host") {
        let _lock = lock()?;
        match cmd {
            "join" => {
                hub::join(&me, args).await?;
                watch::supervisor("start", &me).await?;
            }
            "leave" => hub::leave()?,
            "share-host" => {
                ensure!(!hub::state()?.is_null());
                fs::write(root().join("share-host"), b"1")?;
            }
            _ => {
                let _ = fs::remove_file(root().join("share-host"));
            }
        }
        return Ok(());
    }
    if cmd == "identity" {
        println!("{}", me.id());
        return Ok(());
    }
    if matches!(cmd, "scan" | "list") {
        let _lock = lock()?;
        println!("{}", update(&me, &dir, cmd == "scan").await?);
        return Ok(());
    }
    let id = args.get(1).ok_or_else(|| {
        anyhow::anyhow!(
            "gateway <pair|code|pause|resume|revoke|health|open|read|screenshot|close> ID"
        )
    })?;
    let path = file(id)?;
    if cmd == "code" {
        println!("{}", pair_code(&me.id(), id));
        return Ok(());
    }
    let _lock = lock()?;
    if cmd == "pair" {
        ensure!(!path.try_exists()?, "already paired");
        let address = args
            .get(2)
            .ok_or_else(|| anyhow::anyhow!("expected IP:PORT"))?
            .parse()?;
        let name = args.get(3).cloned().unwrap_or_else(|| id[..12].into());
        ensure!(name.len() <= 192 && !name.chars().any(char::is_control));
        let row = Row {
            id: id.clone(),
            name,
            address,
            paused: false,
            shared: false,
        };
        eprintln!("Compare on node: {}", pair_code(&me.id(), id));
        ensure!(
            matches!(
                exchange(&me, address, id, &Message::Pair(me.cert.clone())).await?,
                Answer::Paired
            ),
            "pair denied"
        );
        save(&row)?;
        request(&me, &row, Action::Health).await?;
        println!("paired");
        return Ok(());
    }
    let mut row = get(id)?;
    match cmd {
        "share" | "unshare" => {
            ensure!(!hub::state()?.is_null());
            row.shared = cmd == "share";
            save(&row)?;
        }
        "pause" | "resume" => {
            row.paused = cmd == "pause";
            save(&row)?;
        }
        "revoke" => {
            row.paused = true;
            save(&row)?;
            ensure!(
                matches!(
                    exchange(&me, row.address, id, &Message::Revoke).await?,
                    Answer::Revoked
                ),
                "revoke not confirmed"
            );
            fs::remove_file(path)?;
        }
        _ => {
            let action: Action = serde_json::from_value(serde_json::Value::String(cmd.into()))?;
            println!("{}", request(&me, &row, action).await?);
        }
    }
    Ok(())
}
