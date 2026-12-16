use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    op: String,
    #[serde(default)]
    actor: String,
    #[serde(default)]
    device: String,
}
pub async fn manage(
    State(db): State<Db>,
    h: HeaderMap,
    Json(op): Json<Operation>,
) -> Api<Json<Value>> {
    let mut db = db.lock().await;
    let u = user(&db, &h).await?;
    if u.role != "admin" {
        return Err(DENY);
    }
    let tx = db.transaction().await.map_err(|_| DB)?;
    let mut result = json!({"ok":true});
    let s = &u.space;
    let actor = &op.actor;
    let device = &op.device;
    if (!actor.is_empty() && !valid(actor)) || (!device.is_empty() && !valid(device)) {
        return Err(BAD);
    }
    match op.op.as_str() {
        "invite" | "agent" => {
            let secret = key();
            let id = if op.op == "invite" {
                format!("join_{}", key())
            } else {
                if !valid(actor) || actor == "admin" || actor.starts_with("gw_") {
                    return Err(BAD);
                }
                actor.clone()
            };
            if op.op == "agent" {
                tx.execute("DELETE FROM grants WHERE space=$1 AND actor=$2 AND EXISTS(SELECT 1 FROM principal WHERE space=$1 AND actor=$2 AND expires<=now() AND role='agent')",&[s,&id]).await.map_err(|_|DB)?;
                tx.execute("DELETE FROM principal WHERE space=$1 AND actor=$2 AND expires<=now() AND role='agent'",&[s,&id]).await.map_err(|_|DB)?;
            }
            let ttl = if op.op == "invite" { 600i32 } else { 86400 };
            tx.execute("INSERT INTO principal(digest,space,actor,role,expires) VALUES($1,$2,$3,$4,now()+$5::int*interval '1 second')",&[&hash(&secret),s,&id,&op.op,&ttl]).await.map_err(|_|StatusCode::CONFLICT)?;
            result = json!({"token":secret,"ttl":ttl});
        }
        "grant" | "grant_draft" => {
            let count=tx.execute("INSERT INTO grants(space,actor,device,expires,allow_draft) SELECT p.space,p.actor,d.id,now()+interval '1 hour',$4 FROM principal p JOIN devices d ON p.space=d.space WHERE p.space=$1 AND p.actor=$2 AND p.role='agent' AND p.expires>now() AND d.id=$3 AND d.present AND d.shared ON CONFLICT(space,actor,device) DO UPDATE SET expires=excluded.expires,allow_draft=excluded.allow_draft",&[s,actor,device,&(op.op=="grant_draft")]).await.map_err(|_|DB)?;
            if count == 0 {
                return Err(DENY);
            }
        }
        "revoke" => {
            tx.execute(
                "DELETE FROM grants WHERE space=$1 AND actor=$2 AND device=$3",
                &[s, actor, device],
            )
            .await
            .map_err(|_| DB)?;
        }
        "disconnect" => {
            tx.execute(
                "DELETE FROM principal WHERE space=$1 AND role='gateway' AND gateway=$2",
                &[s, device],
            )
            .await
            .map_err(|_| DB)?;
            tx.execute(
                "UPDATE gateways SET epoch=NULL WHERE space=$1 AND id=$2",
                &[s, device],
            )
            .await
            .map_err(|_| DB)?;
            tx.execute(
                "UPDATE devices SET present=false,shared=false WHERE space=$1 AND gateway=$2",
                &[s, device],
            )
            .await
            .map_err(|_| DB)?;
            tx.execute("DELETE FROM grants WHERE space=$1 AND device IN(SELECT id FROM devices WHERE space=$1 AND gateway=$2)",&[s,device]).await.map_err(|_|DB)?;
        }
        _ => return Err(BAD),
    }
    tx.execute(
        "INSERT INTO events(space,actor,action,target) VALUES($1,$2,$3,$4)",
        &[s, &u.actor, &op.op, &format!("{actor}/{device}")],
    )
    .await
    .map_err(|_| DB)?;
    tx.commit().await.map_err(|_| DB)?;
    Ok(Json(result))
}

#[derive(Deserialize)]
pub struct Registration {
    gateway: String,
    label: String,
}
pub async fn register(
    State(db): State<Db>,
    h: HeaderMap,
    Json(r): Json<Registration>,
) -> Api<Json<Value>> {
    if !valid(&r.gateway) || r.label.is_empty() || r.label.len() > 160 {
        return Err(BAD);
    }
    let mut db = db.lock().await;
    let tx = db.transaction().await.map_err(|_| DB)?;
    let invite=tx.query_opt("DELETE FROM principal WHERE role='invite' AND digest=$1 AND expires>now() RETURNING space",&[&bearer(&h)?]).await.map_err(|_|DB)?.ok_or(DENY)?;
    let s: String = invite.get(0);
    let secret = key();
    let id = &r.gateway;
    tx.execute(
        "INSERT INTO principal(digest,space,actor,role,gateway) VALUES($1,$2,$3,'gateway',$4)",
        &[&hash(&secret), &s, &format!("gw_{id}"), id],
    )
    .await
    .map_err(|_| StatusCode::CONFLICT)?;
    tx.execute("INSERT INTO gateways(space,id,label) VALUES($1,$2,$3) ON CONFLICT(space,id) DO UPDATE SET label=excluded.label",&[&s,id,&r.label]).await.map_err(|_|DB)?;
    tx.execute(
        "INSERT INTO events(space,actor,action,target) VALUES($1,'gateway','register',$2)",
        &[&s, id],
    )
    .await
    .map_err(|_| DB)?;
    tx.commit().await.map_err(|_| DB)?;
    Ok(Json(json!({"space":s,"token":secret})))
}
