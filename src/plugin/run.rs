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
    ensure!(
        !apply
            || pkg
                .manifest
                .permissions
                .iter()
                .any(|s| s == "selection.append"),
        "permission denied"
    );
    let events = db.evidence(id, &hash, Some(task), None)?;
    ensure!(
        events
            .iter()
            .rev()
            .find(|e| e["op"] == "test" && e["digest"] == hash)
            .is_some_and(|e| e["detail"]["pass"] == true),
        "missing verification"
    );
    ensure!(
        !events.iter().any(|e| e["detail"]["task"] == task),
        "duplicate task, query audit"
    );
    let approval = if apply {
        Some(super::policy::approval(&events, &hash, task)?)
    } else {
        None
    };
    db.event(
        id,
        &hash,
        "run.start",
        json!({"task":task,"count":input.len(),"apply":apply}),
    )?;
    let started = std::time::Instant::now();
    let result = apply_selection(
        session, name, approval, target, &pkg, &db, &hash, task, &input, apply,
    )
    .await;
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
        json!({"task":task,"elapsedMs":elapsed,"summary":result.as_ref().ok()}),
    )?;
    result
}

async fn apply_selection(
    session: &Session,
    name: &str,
    approval: Option<String>,
    target: u32,
    pkg: &super::package::Package,
    db: &Store,
    hash: &str,
    task: &str,
    input: &[String],
    apply: bool,
) -> Result<Value> {
    let id = &pkg.manifest.id;
    let page = session.selection(target, &json!("context"), &[]).await?;
    super::policy::authorize(id, name, &page, input.len(), apply)?;
    let mut raw = session.selection(target, &Value::Null, &[]).await?;
    ensure!(
        ["origin", "url", "epoch", "backend"]
            .iter()
            .all(|&k| page[k] == raw[k]),
        "page changed"
    );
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
        ensure!(
            approval.as_deref() == Some(scope.as_str()),
            "preview scope changed"
        );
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
        while !pending.is_empty() {
            super::policy::authorize(id, name, &page, input.len(), true)?;
            ensure!(db.active(id)? == hash, "plugin changed or disabled");
            ensure!(!db.cancelled(id, task)?, "task cancelled");
            let current: Snapshot = serde_json::from_value(raw.clone())?;
            let k = pending.len().min(if custom { 1 } else { 20 });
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
            session.selection(target, &raw, &indices).await?;
            expected.extend(pending.drain(..k));
            expected.sort();
            let mut matched = false;
            for _ in 0..15 {
                if custom {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                let mode = if custom { json!("verify") } else { Value::Null };
                raw = session.selection(target, &mode, &[]).await?;
                if custom && raw["retry"] == true {
                    continue;
                }
                ensure!(
                    raw["url"] == page["url"]
                        && raw["backend"] == page["backend"]
                        && raw["epoch"] == page["epoch"],
                    "lost page"
                );
                let mut actual: Vec<String> = serde_json::from_value(raw["selected"].clone())?;
                actual.sort();
                if actual == expected && (!custom || pending.is_empty() || raw["ready"] == true) {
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
