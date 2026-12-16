//! Single-instance live forwarding. No offline queue, no automatic replay.
use super::*;
use std::{collections::HashMap, sync::LazyLock};
use tokio::sync::{mpsc, oneshot};

pub struct Task {
    pub body: Value,
    pub done: oneshot::Sender<Value>,
}
pub static ROUTES: LazyLock<Mutex<HashMap<String, mpsc::Sender<Task>>>> =
    LazyLock::new(Default::default);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    device: String,
    id: String,
    action: String,
    #[serde(default)]
    draft: Option<Value>,
}
pub async fn execute(
    State(db): State<Db>,
    h: HeaderMap,
    Json(c): Json<Command>,
) -> Api<Json<Value>> {
    if !valid(&c.id)
        || !valid(&c.device)
        || !matches!(
            c.action.as_str(),
            "health" | "draft" | "open" | "read" | "screenshot" | "close" | "status"
        )
    {
        return Err(BAD);
    }
    if (c.action == "draft") != c.draft.is_some() {
        return Err(BAD);
    }
    let payload_hash = if let Some(d) = &c.draft {
        let encoded = d.to_string();
        if !d.is_object() || encoded.len() > 4096 {
            return Err(BAD);
        }
        hash(&encoded)
    } else {
        String::new()
    };
    let (send, recv) = oneshot::channel();
    let (space, actor) = {
        let mut conn = db.lock().await;
        let u = user(&conn, &h).await?;
        if u.role != "agent" {
            return Err(DENY);
        }
        let s = &u.space;
        let a = &u.actor;
        let d = &c.device;
        let tx = conn.transaction().await.map_err(|_| DB)?;
        let row=tx.query_opt("SELECT g.epoch,d.online AND g.seen>now()-interval '30 seconds',floor(extract(epoch from least(p.expires,x.expires,now()+interval '85 seconds'))*1000)::bigint,x.allow_draft FROM devices d JOIN gateways g ON g.space=d.space AND d.gateway=g.id JOIN grants x ON x.space=d.space AND x.device=d.id JOIN principal p ON x.space=p.space AND x.actor=p.actor WHERE d.space=$1 AND d.id=$2 AND d.present AND d.shared AND x.actor=$3 AND x.expires>now() AND p.expires>now()",&[s,d,a]).await.map_err(|_|DB)?.ok_or(DENY)?;
        if c.action == "draft" && !row.get::<_, bool>(3) {
            return Err(DENY);
        }
        if let Some(old) = tx
            .query_opt(
                "SELECT device,action,status,payload_hash FROM operations WHERE space=$1 AND actor=$2 AND id=$3",
                &[s, a, &c.id],
            )
            .await
            .map_err(|_| DB)?
        {
            if old.get::<_, String>(0) != *d
                || (c.action != "status" && (old.get::<_, String>(1) != c.action||old.get::<_,String>(3)!=payload_hash))
            {
                return Err(StatusCode::CONFLICT);
            }
            return Ok(Json(
                json!({"id":c.id,"status":old.get::<_,String>(2),"duplicate":true}),
            ));
        }
        if c.action == "status" {
            return Err(StatusCode::NOT_FOUND);
        }
        let offline = StatusCode::SERVICE_UNAVAILABLE;
        if !row.get::<_, bool>(1) {
            return Err(offline);
        }
        let epoch = row.get::<_, Option<String>>(0).ok_or(offline)?;
        let sender = ROUTES.lock().await.get(&epoch).cloned().ok_or(offline)?;
        let slot = sender
            .try_reserve()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        let ttl = row.get::<_, i64>(2);
        let count = if c.action == "health" {
            1
        } else {
            tx.execute("INSERT INTO leases(space,device,actor,until_ts) VALUES($1,$2,$3,now()+interval '10 minutes') ON CONFLICT(space,device) DO UPDATE SET actor=excluded.actor,until_ts=excluded.until_ts WHERE leases.actor=excluded.actor OR leases.until_ts<=now()",&[s,d,a]).await.map_err(|_|DB)?
        };
        if count == 0 {
            return Err(StatusCode::CONFLICT);
        }
        tx.execute("INSERT INTO operations(space,actor,id,device,action,status,payload_hash) VALUES($1,$2,$3,$4,$5,'pending',$6)",&[s,a,&c.id,d,&c.action,&payload_hash]).await.map_err(|_|DB)?;
        tx.execute(
            "INSERT INTO events(space,actor,action,target) VALUES($1,$2,$3,$4)",
            &[s, a, &c.action, &format!("{d}/{}", c.id)],
        )
        .await
        .map_err(|_| DB)?;
        tx.commit().await.map_err(|_| DB)?;
        slot.send(Task {
            body: json!({"device":d,"id":c.id,"actor":a,"action":c.action,"deadline_ms":ttl,"draft":c.draft}),
            done: send,
        });
        (u.space, u.actor)
    };
    let id = c.id;
    let work = tokio::spawn(async move {
        let reply = tokio::time::timeout(
            Duration::from_secs(if c.action == "draft" { 90 } else { 25 }),
            recv,
        )
        .await
        .ok()
        .and_then(Result::ok);
        let outcome = match &reply {
            Some(v) if v["ok"] == true => "completed",
            Some(v) if v["ok"] == false => "failed",
            _ => "unknown",
        };
        let conn = db.lock().await;
        conn.execute(
            "UPDATE operations SET status=$1 WHERE space=$2 AND actor=$3 AND id=$4",
            &[&outcome, &space, &actor, &id],
        )
        .await
        .map_err(|_| DB)?;
        if c.action == "close" && outcome == "completed" {
            conn.execute(
                "DELETE FROM leases WHERE space=$1 AND device=$2 AND actor=$3",
                &[&space, &c.device, &actor],
            )
            .await
            .map_err(|_| DB)?;
        }
        let _ = user(&conn, &h).await?;
        let allowed = conn
            .query_opt(
                "SELECT 1 FROM grants WHERE space=$1 AND actor=$2 AND device=$3 AND expires>now()",
                &[&space, &actor, &c.device],
            )
            .await
            .map_err(|_| DB)?;
        if allowed.is_none() {
            return Err(DENY);
        }
        Ok(Json(
            json!({"id":id,"status":outcome,"result":reply.map(|v|v["data"].clone())}),
        ))
    });
    work.await.map_err(|_| DB)?
}
