//! Local operator policy. Neither policy nor approvals are taken from RPC payloads.
use super::Store;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Rule {
    plugin: String,
    session: String,
    origin: String,
    max_rows: usize,
    permissions: Vec<String>,
}

pub fn authorize(id: &str, name: &str, page: &Value, count: usize, apply: bool) -> Result<()> {
    let path = crate::home::root().join("plugins/policy.json");
    let rules: Vec<Rule> = serde_json::from_slice(
        &std::fs::read(path).context("missing execution device plugins/policy.json")?,
    )?;
    let origin = page["origin"].as_str().context("missing origin")?;
    ensure!(
        (origin.starts_with("https://") || origin.starts_with("http://"))
            && rules.iter().any(|r| r.plugin == id
                && r.session == name
                && r.origin == origin
                && count <= r.max_rows
                && r.permissions.iter().any(|p| p == "selection.read")
                && (!apply || r.permissions.iter().any(|p| p == "selection.append"))),
        "device policy denied this session, origin, operation or row count"
    );
    Ok(())
}

fn fresh(event: &Value) -> bool {
    event["time_ms"]
        .as_u64()
        .and_then(|t| crate::audit::now_ms().checked_sub(t))
        .is_some_and(|age| age < 300_000)
}

pub fn grant(db: &Store, id: &str, preview: &str, task: &str) -> Result<Value> {
    let hash = db.active(id)?;
    let events = db.evidence(id, &hash, Some(task), Some(preview))?;
    ensure!(
        !events
            .iter()
            .any(|e| e["detail"]["task"] == task || e["detail"]["approvedTask"] == task),
        "task already used"
    );
    let result = events
        .iter()
        .find(|e| {
            e["op"] == "run.end"
                && e["digest"] == hash
                && e["detail"]["task"] == preview
                && e["detail"]["summary"]["preview"] == true
                && fresh(e)
        })
        .context("need a recent successful preview")?;
    let scope = result["detail"]["summary"]["scopeDigest"]
        .as_str()
        .context("preview lacks scope")?;
    let detail = json!({"approvedTask":task,"previewId":preview,"scopeDigest":scope});
    db.event(id, &hash, "grant", detail.clone())?;
    Ok(detail)
}

pub fn approval(events: &[Value], hash: &str, task: &str) -> Result<String> {
    let event = events
        .iter()
        .rev()
        .find(|e| {
            e["op"] == "grant"
                && e["digest"] == hash
                && e["detail"]["approvedTask"] == task
                && fresh(e)
        })
        .context("missing or expired task grant on execution device")?;
    Ok(event["detail"]["scopeDigest"]
        .as_str()
        .context("invalid grant")?
        .to_owned())
}
