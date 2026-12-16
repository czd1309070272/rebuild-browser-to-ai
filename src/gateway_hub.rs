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
#[path = "../node/src/fixture.rs"]
mod fixture;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    actor: String,
    id: String,
    device: String,
    action: Action,
    #[serde(default)]
    draft: Option<aib_protocol::Draft>,
    deadline_ms: u64,
}
async fn dispatch(
    me: &Identity,
    m: &Membership,
    local: &mut Option<fixture::Fixture>,
    job: Job,
) -> Result<String> {
    ensure!(load()?.token == m.token && root().join("watch.enabled").exists());
    ensure!(
        aib_protocol::valid_id(&job.actor)
            && aib_protocol::valid_id(&job.id)
            && valid_pin(&job.device)
    );
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    ensure!(now < job.deadline_ms && job.deadline_ms <= now + 120000);
    let draft = if job.action == Action::Draft {
        let mut d = job.draft.ok_or_else(|| anyhow::anyhow!("draft required"))?;
        d.employees = crate::plugin::fixture_plan(&d)?;
        Some(d)
    } else {
        ensure!(job.draft.is_none());
        None
    };
    if job.device == me.id() {
        ensure!(root().join("share-host").exists());
        match job.action {
            Action::Health => Ok("ready".into()),
            Action::Draft => {
                local
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("no page"))?
                    .draft(
                        draft.as_ref().ok_or_else(|| anyhow::anyhow!("draft"))?,
                        job.deadline_ms,
                    )
                    .await
            }
            Action::Open => {
                ensure!(local.is_none());
                *local = Some(fixture::Fixture::open().await?);
                Ok("ready".into())
            }
            Action::Close => {
                if let Some(page) = local.take() {
                    page.close().await
                };
                Ok("closed".into())
            }
            Action::Read => {
                local
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("no page"))?
                    .read()
                    .await
            }
            Action::Screenshot => {
                local
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("no page"))?
                    .screenshot()
                    .await
            }
        }
    } else {
        let row = get(&job.device)?;
        ensure!(row.shared && !row.paused);
        let id = aib_link::fingerprint(&format!("{}/{}/{}", m.space, job.actor, job.id));
        request_id(me, &row, job.action, draft, id, job.deadline_ms).await
    }
}
async fn connected(m: &Membership, local: &mut Option<fixture::Fixture>) -> Result<()> {
    let me = Identity::load(&root())?;
    let ws_url = format!("{}/api/link", origin(&m.origin)?.replacen("http", "ws", 1));
    let mut handshake = ws_url.into_client_request()?;
    handshake
        .headers_mut()
        .insert("Authorization", format!("Bearer {}", m.token).parse()?);
    let (mut ws, _) = timeout(Duration::from_secs(10), connect_async(handshake)).await??;
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last = tokio::time::Instant::now();
    let mut used = last;
    loop {
        tokio::select! {
            _=interval.tick()=>{
                ensure!(load()?.token==m.token&&last.elapsed().as_secs()<100);
                if !root().join("share-host").exists()||used.elapsed()>Duration::from_secs(600){
                    if let Some(page)=local.take(){page.close().await}
                }
                let devices=inventory().await?;
                ensure!(load()?.token==m.token);
                timeout(Duration::from_secs(5),ws.send(Frame::Text(serde_json::to_string(&devices)?.into()))).await??;
            }
            frame=ws.next()=>{
                let frame=frame.ok_or_else(||anyhow::anyhow!("closed"))??;
                if frame.is_ping(){continue}
                let data=frame.to_text()?;
                if data=="ok"{last=tokio::time::Instant::now();fs::write(status(),b"ok")?;continue}
                let job:Job=serde_json::from_str(data)?;
                let id=job.id.clone();
                if job.device==me.id(){used=tokio::time::Instant::now()}
                let job_result={
                    let operation=dispatch(&me,m,local,job);
                    tokio::pin!(operation);
                    loop{
                        tokio::select!{
                            result=&mut operation=>break result,
                            _=sleep(Duration::from_secs(5))=>{
                                ensure!(load()?.token==m.token && root().join("watch.enabled").exists());
                                timeout(Duration::from_secs(5),ws.send(Frame::Text("busy".into()))).await??;
                                fs::write(status(),b"busy")?;
                            }
                        }
                    }
                };
                let response=match job_result{
                    Ok(value)=>json!({"id":id,"ok":true,"data":value}),
                    Err(_)=>json!({"id":id,"data":"execution could not be confirmed"})
                };
                ensure!(load()?.token==m.token);
                timeout(Duration::from_secs(5),ws.send(Frame::Text(response.to_string().into()))).await??;
            }
        }
    }
}

pub(crate) async fn agent(args: &[String]) -> Result<()> {
    let base = origin(&std::env::var("AIB_HUB_URL")?)?;
    let token = std::env::var("AIB_HUB_TOKEN")?;
    ensure!(valid_pin(&token), "invalid agent credential");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(105))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let request = match args {
        [list] if list == "list" => client.get(format!("{base}/api/overview")),
        [action, device, id]
            if action == "draft" && valid_pin(device) && aib_protocol::valid_id(id) =>
        {
            use std::io::Read;
            let bytes = std::io::stdin()
                .take(4097)
                .bytes()
                .collect::<std::io::Result<Vec<_>>>()?;
            ensure!(bytes.len() <= 4096, "oversized draft");
            let draft: aib_protocol::Draft = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("invalid draft JSON"))?;
            ensure!(draft.valid(), "invalid draft");
            client
                .post(format!("{base}/api/execute"))
                .json(&json!({"device":device,"action":action,"id":id,"draft":draft}))
        }
        [action, device, id] if valid_pin(device) && aib_protocol::valid_id(id) => client
            .post(format!("{base}/api/execute"))
            .json(&json!({"device":device,"action":action,"id":id})),
        _ => {
            bail!("aib hub list | <health|open|read|screenshot|close|status> <device> <request-id>")
        }
    };
    let value: Value = request
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    println!("{}", value);
    Ok(())
}
pub(super) async fn maintain() {
    let mut retry = 1;
    loop {
        if let Ok(m) = load() {
            let mut local = None;
            let _ = connected(&m, &mut local).await;
            if let Some(page) = local.take() {
                page.close().await;
            }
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
