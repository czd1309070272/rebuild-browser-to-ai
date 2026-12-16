//! Outbound-only Hub membership. Nothing is advertised until explicitly shared.
use super::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::time::{Duration, sleep, timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message as Frame, client::IntoClientRequest},
};

#[derive(Serialize, Deserialize)]
struct Membership {
    origin: String,
    space: String,
    token: String,
}
fn path() -> PathBuf {
    root().join("membership.json")
}
fn status() -> PathBuf {
    root().join("hub.last")
}
fn load() -> Result<Membership> {
    Ok(serde_json::from_slice(&fs::read(path())?)?)
}
pub(super) fn state() -> Result<Value> {
    if !path().try_exists()? {
        return Ok(Value::Null);
    }
    let m = load()?;
    let connected = watch::running()?
        && root().join("watch.enabled").exists()
        && fs::metadata(status())
            .and_then(|f| f.modified())
            .ok()
            .and_then(|x| x.elapsed().ok())
            .is_some_and(|d| d.as_secs() < 25);
    Ok(json!({"space":m.space,"origin":m.origin,"connected":connected}))
}
fn origin(s: &str) -> Result<String> {
    let url = reqwest::Url::parse(s)?;
    ensure!(
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
    );
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1")),
        "HTTPS required outside loopback"
    );
    Ok(url.origin().ascii_serialization())
}
pub(super) async fn join(me: &Identity, args: &[String]) -> Result<()> {
    ensure!(!path().try_exists()?, "leave existing Hub first");
    ensure!(args.len() == 3, "gateway join <origin> <name>");
    let origin = origin(&args[1])?;
    let mut token = String::new();
    std::io::stdin().read_line(&mut token)?;
    ensure!(valid_pin(token.trim()), "expected enrollment code on stdin");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let data: Value = client
        .post(format!("{origin}/api/register"))
        .bearer_auth(token.trim())
        .json(&json!({"label":args[2],"gateway":me.id()}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let m = Membership {
        origin,
        space: data["space"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("space"))?
            .to_owned(),
        token: data["token"]
            .as_str()
            .filter(|t| valid_pin(t))
            .ok_or_else(|| anyhow::anyhow!("token"))?
            .to_owned(),
    };
    let mut opts = fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path())?;
    std::io::Write::write_all(&mut f, &serde_json::to_vec(&m)?)?;
    f.sync_all()?;
    println!("{}", m.space);
    Ok(())
}
pub(super) fn leave() -> Result<()> {
    for entry in fs::read_dir(root().join("nodes"))? {
        let id = entry?.file_name().to_string_lossy().into_owned();
        if valid_pin(&id) {
            let mut r = get(&id)?;
            r.shared = false;
            save(&r)?
        }
    }
    let _ = fs::remove_file(root().join("share-host"));
    fs::remove_file(path())?;
    let _ = fs::remove_file(status());
    Ok(())
}
async fn inventory() -> Result<Vec<Value>> {
    let mut tasks = tokio::task::JoinSet::new();
    let me = Arc::new(Identity::load(&root())?);
    for entry in fs::read_dir(root().join("nodes"))? {
        let id = entry?.file_name().to_string_lossy().into_owned();
        if !valid_pin(&id) {
            continue;
        }
        let row = get(&id)?;
        if !row.shared {
            continue;
        }
        let me = me.clone();
        tasks.spawn(async move {
            let online = !row.paused
                && timeout(Duration::from_secs(4), request(&me, &row, Action::Health))
                    .await
                    .is_ok_and(|r| r.is_ok());
            json!({"id":row.id,"label":row.name,"online":online})
        });
    }
    let mut rows = Vec::new();
    if root().join("share-host").exists() {
        rows.push(json!({"id":me.id(),"label":"网关本机","online":true}))
    }
    while let Some(row) = tasks.join_next().await {
        rows.push(row?)
    }
    Ok(rows)
}
use std::sync::Arc;
async fn connected(m: &Membership) -> Result<()> {
    let ws_url = format!("{}/api/link", origin(&m.origin)?.replacen("http", "ws", 1));
    let mut handshake = ws_url.into_client_request()?;
    handshake
        .headers_mut()
        .insert("Authorization", format!("Bearer {}", m.token).parse()?);
    let (mut ws, _) = timeout(Duration::from_secs(10), connect_async(handshake)).await??;
    loop {
        let devices = inventory().await?;
        ensure!(load()?.token == m.token);
        timeout(
            Duration::from_secs(5),
            ws.send(Frame::Text(serde_json::to_string(&devices)?.into())),
        )
        .await??;
        let answer = timeout(Duration::from_secs(10), ws.next())
            .await?
            .ok_or_else(|| anyhow::anyhow!("closed"))??;
        ensure!(answer.to_text()? == "ok");
        fs::write(status(), b"ok")?;
        for _ in 0..5 {
            sleep(Duration::from_secs(1)).await;
            ensure!(load()?.token == m.token)
        }
    }
}
pub(super) async fn maintain() {
    let mut retry = 1;
    loop {
        if let Ok(m) = load() {
            let _ = connected(&m).await;
            let _ = fs::remove_file(status());
            sleep(Duration::from_secs(retry)).await;
            retry = (retry * 2).min(20);
        } else {
            retry = 1;
            sleep(Duration::from_secs(1)).await;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_cleartext_and_unexpected_paths() {
        assert!(origin("http://10.0.0.1").is_err());
        assert!(origin("http://127.0.0.1.evil.test").is_err());
        assert!(origin("https://example.test/other").is_err());
        assert!(origin("https://user@example.test").is_err());
        assert!(origin("http://127.0.0.1:7810").is_ok());
    }
}
