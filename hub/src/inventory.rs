use super::*;
pub async fn overview(State(db): State<Db>, h: HeaderMap) -> Api<Json<Value>> {
    let db = db.lock().await;
    let u = user(&db, &h).await?;
    let admin = u.role == "admin";
    if !admin && u.role != "agent" {
        return Err(DENY);
    }
    let mut gateways = Vec::new();
    let mut events = Vec::new();
    let mut grants = Vec::new();
    let mut agents = Vec::new();
    if admin {
        for row in db.query("SELECT id,label,epoch IS NOT NULL AND seen>now()-interval '30 seconds',seen::text FROM gateways WHERE space=$1 ORDER BY label",&[&u.space]).await.map_err(|_|DB)?{
            gateways.push(json!({"id":row.get::<_,String>(0),"label":row.get::<_,String>(1),"online":row.get::<_,bool>(2),"seen":row.get::<_,Option<String>>(3)}));
        }
        for row in db.query("SELECT json_build_object('actor',actor,'action',action,'target',target,'created',created) FROM events WHERE space=$1 ORDER BY seq DESC LIMIT 50",&[&u.space]).await.map_err(|_|DB)?{
            events.push(row.get::<_,Value>(0));
        }
        for row in db.query("SELECT json_build_object('actor',actor,'device',device,'expires',expires,'draft',allow_draft) FROM grants WHERE space=$1 AND expires>now()",&[&u.space]).await.map_err(|_|DB)?{
            grants.push(row.get::<_,Value>(0));
        }
        for row in db.query("SELECT actor FROM principal WHERE role='agent' AND space=$1 AND expires>now() ORDER BY actor",&[&u.space]).await.map_err(|_|DB)?{agents.push(row.get::<_,String>(0))}
    }
    let devices=db.query("SELECT json_build_object('id',d.id,'gateway',d.gateway,'label',d.label,'online',d.online AND g.epoch IS NOT NULL AND g.seen>now()-interval '30 seconds') FROM devices d JOIN gateways g ON d.space=g.space AND d.gateway=g.id WHERE d.space=$1 AND d.present AND d.shared AND ($2 OR EXISTS (SELECT 1 FROM grants WHERE space=$1 AND actor=$3 AND device=d.id AND expires>now())) ORDER BY d.label",&[&u.space,&admin,&u.actor]).await.map_err(|_|DB)?.into_iter().map(|row|row.get::<_,Value>(0)).collect::<Vec<_>>();
    Ok(Json(
        json!({"space":u.space,"role":u.role,"gateways":gateways,"devices":devices,"events":events,"grants":grants,"agents":agents}),
    ))
}
pub async fn connect(State(db): State<Db>, h: HeaderMap, ws: WebSocketUpgrade) -> Api<Response> {
    let u = user(&*db.lock().await, &h).await?;
    if u.role != "gateway" {
        return Err(DENY);
    }
    let id = u.actor.strip_prefix("gw_").ok_or(DENY)?.to_string();
    let digest = bearer(&h)?;
    Ok(ws
        .max_message_size(262144)
        .on_upgrade(move |socket| link(db, u.space, id, digest, socket)))
}
#[derive(Deserialize)]
struct Device {
    id: String,
    label: String,
    online: bool,
}
async fn link(db: Db, space: String, id: String, digest: String, mut socket: WebSocket) {
    let epoch = key();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<crate::actions::Task>(1);
    let mut first = true;
    let mut pending: Option<crate::actions::Task> = None;
    loop {
        tokio::select! {
            incoming=socket.recv()=>{
                let Some(Ok(Message::Text(data)))=incoming else{break};
                if data=="busy" && pending.is_some(){
                    let updated=db.lock().await.execute("UPDATE gateways SET seen=now() WHERE space=$1 AND id=$2 AND epoch=$3",&[&space,&id,&epoch]).await;
                    if !matches!(updated,Ok(1)){break}
                    continue
                }
                if let Ok(list)=serde_json::from_str::<Vec<Device>>(&data){
                    if list.len()>500||list.iter().any(|d|!valid(&d.id)||d.label.len()>192){break}
                    if report(&mut *db.lock().await,&space,&id,&epoch,&digest,first,list).await.is_err(){break}
                    if first{crate::actions::ROUTES.lock().await.insert(epoch.clone(),tx.clone());first=false;}
                    if socket.send(Message::Text("ok".into())).await.is_err(){break}
                }else{
                    let Some(task)=pending.take() else{break};
                    let Ok(reply)=serde_json::from_str::<Value>(&data) else{break};
                    if reply["id"]!=task.body["id"]{break}
                    let _=task.done.send(reply);
                }
            }
            Some(task)=rx.recv(),if pending.is_none()=>{
                if task.done.is_closed(){continue}
                let d=task.body["device"].as_str().unwrap_or_default();
                let a=task.body["actor"].as_str().unwrap_or_default();
                let allowed=db.lock().await.query_opt("SELECT 1 FROM grants x JOIN gateways g ON g.space=x.space JOIN devices d ON d.id=x.device AND d.space=x.space AND d.gateway=g.id WHERE x.space=$1 AND x.actor=$2 AND x.device=$3 AND x.expires>now() AND g.epoch=$4 AND d.present AND d.shared AND (NOT $5 OR x.allow_draft)",&[&space,&a,&d,&epoch,&(task.body["action"]=="draft")]).await;
                if !matches!(allowed,Ok(Some(_))){let _=task.done.send(json!({"ok":false}));continue}
                if socket.send(Message::Text(task.body.to_string().into())).await.is_err(){break}
                pending=Some(task);
            }
            _=tokio::time::sleep(Duration::from_secs(25))=>break,
        }
    }
    crate::actions::ROUTES.lock().await.remove(&epoch);
    let _ = db
        .lock()
        .await
        .execute(
            "UPDATE gateways SET epoch=NULL WHERE space=$1 AND id=$2 AND epoch=$3",
            &[&space, &id, &epoch],
        )
        .await;
}
async fn report(
    db: &mut Client,
    s: &str,
    g: &str,
    epoch: &str,
    digest: &str,
    first: bool,
    list: Vec<Device>,
) -> Result<()> {
    let tx = db.transaction().await?;
    ensure!(tx.execute("UPDATE gateways SET seen=now(),epoch=$3 WHERE space=$1 AND id=$2 AND ($4 OR epoch=$3) AND EXISTS(SELECT 1 FROM principal WHERE space=$1 AND gateway=$2 AND digest=$5)",&[&s,&g,&epoch,&first,&digest]).await?==1);
    tx.execute(
        "UPDATE devices SET present=false WHERE space=$1 AND gateway=$2 AND present",
        &[&s, &g],
    )
    .await?;
    for d in list {
        ensure!(tx.execute("INSERT INTO devices(space,gateway,id,label,online,shared) VALUES($1,$2,$3,$4,$5,true) ON CONFLICT(space,id) DO UPDATE SET label=excluded.label,online=excluded.online,present=true,shared=true WHERE devices.gateway=excluded.gateway",&[&s,&g,&d.id,&d.label,&d.online]).await?==1);
    }
    tx.execute("DELETE FROM grants WHERE space=$1 AND device IN(SELECT id FROM devices WHERE space=$1 AND gateway=$2 AND NOT present)",&[&s,&g]).await?;
    tx.commit().await?;
    Ok(())
}
