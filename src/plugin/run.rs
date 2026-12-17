use super::{
    Store,
    package::digest,
    planner::{self, Snapshot},
};
use crate::session::Session;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub async fn execute(session: &Session, name: &str, req: &Value) -> Result<Value> {
    let id = req["id"].as_str().context("missing id")?;
    let target = u32::try_from(req["target"].as_u64().context("target")?)?;
    let input: Vec<String> = serde_json::from_value(req["rows"].clone())?;
    let apply = req["apply"] == true;
    let task = req["task"].as_str().context("missing task")?;
    ensure!(
        !input.is_empty()
            && input.len() <= 1000
            && input.iter().map(|s| s.len()).sum::<usize>() <= 256 * 1024,
        "invalid input"
    );
    let db = Store::open()?;
    let origin = session.plugin_origin().await?;
    ensure!(!origin.is_empty() && db.site(id)?.as_deref() == Some(&origin), "plugin unavailable on this site");
    let hash = db.active(id)?;
    ensure!(
        !hash.is_empty() && req["digest"] == hash,
        "plugin_missing or incompatible version"
    );
    ensure!(
        task.len() <= 64
            && !task.is_empty()
            && task
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c)),
        "invalid task ID"
    );
    let pkg = db.snapshot(&hash)?;
    ensure!(pkg.manifest.id == id, "identity mismatch");
    let events = db.evidence(id, &hash, Some(task), None)?;
    ensure!(
        events
            .iter()
            .rev()
            .find(|e| e["op"] == "test" && e["digest"] == hash)
            .is_some_and(|e| super::verifier::passed(e, &hash)),
        "missing verification"
    );
    ensure!(
        !events.iter().any(|e| e["detail"]["task"] == task),
        "duplicate task, query audit"
    );
    // Do not consume the linked task while operator approval is pending.
    if apply && task.starts_with("apply-v1-") {
        super::policy::approval(&events, &hash, task)?;
    }
    db.event(
        id,
        &hash,
        "run.start",
        json!({"task":task,"count":input.len(),"apply":apply,"site":origin}),
    )?;
    let started = std::time::Instant::now();
    let result:Result<Value>=async{
        let gate=super::sdk::Gate::open(session,&db,&pkg.manifest,name,&hash,task,target,input.len(),apply,&events).await?;
        let raw=gate.read(false).await?;
        match gate.kind() {
            super::sdk::Kind::Selection=>apply_selection(&gate,raw,name,target,&pkg,&db,&hash,task,&input,apply).await,
            super::sdk::Kind::Records=>{
                let rows:Vec<String>=serde_json::from_value(raw["records"].clone())?;
                let matches=planner::records(&pkg,&input,&rows)?;
                Ok(json!({"task":task,"digest":hash,"matched":matches.len(),"records":matches,"preview":true}))
            }
        }
    }.await;
    let mut summary = result.as_ref().ok().cloned().unwrap_or(Value::Null);
    if let Some(o) = summary.as_object_mut() {
        o.remove("records");
    }
    let elapsed = started.elapsed().as_millis() as u64;
    let phase = if result.is_ok() {
        "run.end"
    } else {
        "run.review"
    };
    db.event(
        id,
        &hash,
        phase,
        json!({"task":task,"elapsedMs":elapsed,"summary":summary}),
    )?;
    result.map(|mut value| {
        if !apply && value["scopeDigest"].is_string() {
            value["applyTaskId"] = json!(super::linked_task(id, task));
        }
        value
    })
}

async fn apply_selection(
    gate: &super::sdk::Gate<'_>,
    mut raw: Value,
    name: &str,
    target: u32,
    pkg: &super::package::Package,
    db: &Store,
    hash: &str,
    task: &str,
    input: &[String],
    apply: bool,
) -> Result<Value> {
    let id = &pkg.manifest.id;
    let snapshot: Snapshot = serde_json::from_value(raw.clone())?;
    let custom = raw["kind"] == "cascader";
    if custom {
        ensure!(
            input.iter().all(|s| s.contains(" / ")),
            "filtered cascader requires complete paths"
        );
    }
    let plan = planner::plan(pkg, input, &snapshot)?;
    let scope = digest(&serde_json::to_vec(&json!([
        name,
        id,
        hash,
        target,
        input,
        raw,
        plan.indices
    ]))?);
    if apply {
        gate.scope(&scope)?;
    }
    let mut expected = snapshot.selected.clone();
    expected.sort();
    let mut pending = plan
        .indices
        .iter()
        .map(|&i| snapshot.options[i].path.clone())
        .collect::<Vec<_>>();
    let n = pending.len();
    if apply {
        // Leave headroom before the CLI's 130 s reply deadline. Refuse impossible
        // jobs before touching the page and bound subsequent live slowdowns.
        let rate = crate::pace_config::read(&crate::home::root())?;
        ensure!(rate == 0 || n.saturating_sub(1) < rate as usize * 120,
            "selection exceeds action time budget at this speed; split the list and preview again");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(120);
        let mut batch = if custom { 1 } else { 20 };
        while !pending.is_empty() {
            let current: Snapshot = serde_json::from_value(raw.clone())?;
            let k = pending.len().min(batch);
            let mut indices = vec![];
            for path in &pending[..k] {
                let hits = current
                    .options
                    .iter()
                    .enumerate()
                    .filter(|(_, o)| o.path == *path)
                    .collect::<Vec<_>>();
                ensure!(hits.len() == 1 && !hits[0].1.disabled, "option changed");
                indices.push(hits[0].0);
            }
            let attempted = tokio::time::timeout_at(deadline, gate.append(&scope, &raw, &indices))
                .await.context("selection time budget exhausted; review page and audit before resuming")??;
            expected.extend(pending.drain(..attempted));
            expected.sort();
            let mut matched = false;
            // Read immediately. Retain a bounded grace period for async rendering
            // and transient focus loss without ever replaying an uncertain click.
            for delay in [0, 4, 8, 16, 32].into_iter().chain([50; 14]) {
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                raw = gate.read(custom).await?;
                if custom && raw["retry"] == true {
                    continue;
                }
                let mut actual: Vec<String> = serde_json::from_value(raw["selected"].clone())?;
                actual.sort();
                if actual == expected && (!custom || pending.is_empty() || raw["ready"] == true) {
                    if custom {
                        batch = if delay > 0 {
                            1
                        } else if attempted < k {
                            attempted
                        } else {
                            (batch * 2).min(8)
                        };
                    }
                    matched = true;
                    break;
                }
                if !custom {
                    break;
                }
            }
            ensure!(matched, "readback mismatch, review selection before retry");
            db.event(
                id,
                hash,
                "batch",
                json!({"task":task,"verified":n-pending.len()}),
            )?;
        }
    }
    Ok(
        json!({"task":task,"digest":hash,"matched":n,"added":if apply{n}else{0},"selected":expected.len(),
            "skipped":plan.skipped,"preview":!apply,"scopeDigest":scope,"rowsDigest":digest(&serde_json::to_vec(&input)?)}),
    )
}
