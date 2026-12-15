//! Promotion is local to the executing device. No activation can grant browser access.
use super::{Store, evolution::latest, flag};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Allow {
    plugin: String,
    base: String,
    capability: String,
    permissions: Vec<String>,
    component: String,
}

pub fn release(db: &Store, id: &str, state: Value, approved: Option<&str>) -> Result<Value> {
    ensure!(
        state["phase"] == "ready"
            && crate::audit::now_ms() < state["deadline"].as_u64().unwrap_or(0),
        "no fresh verified candidate"
    );
    let hash = state["candidate"].as_str().context("candidate")?;
    let base = state["base"].as_str().context("baseline")?;
    let m = db.snapshot(hash)?.manifest;
    ensure!(m.id == id, "identity mismatch");
    if let Some(user) = approved {
        ensure!(user == hash, "approval digest mismatch");
    } else {
        let rules: Vec<Allow> = serde_json::from_slice(
            &std::fs::read(crate::home::root().join("plugins/releases.json"))
                .context("local release approval required")?,
        )?;
        ensure!(
            rules.iter().any(|r| r.plugin == id
                && r.base == base
                && r.capability == m.requires[0]
                && r.component == state["component"]
                && r.permissions == m.permissions),
            "no matching release rule"
        );
    }
    if !base.is_empty() {
        let old = db.snapshot(base)?.manifest;
        let version = |s: &str| {
            s.split('.')
                .map(|v| v.parse::<u32>().unwrap())
                .collect::<Vec<_>>()
        };
        ensure!(
            version(&m.version) > version(&old.version),
            "version must increase"
        );
    }
    db.switch("update", id, hash, Some(base), approved, Some(&state))?;
    Ok(latest(&db.events(id)?))
}

pub fn command(db: &Store, args: &[String]) -> Result<Value> {
    let id = args
        .get(1)
        .filter(|s| super::package::valid_id(s))
        .context("invalid id")?;
    let events = db.events(id)?;
    if args[0] == "release" {
        return release(db, id, latest(&events), flag(args, "--approve-digest"));
    }
    let hash = flag(args, "--digest").context("missing --digest")?;
    let event = events
        .iter()
        .rev()
        .find(|e| {
            matches!(e["op"].as_str(), Some("update" | "enable" | "rollback"))
                && e["digest"] == hash
                && e["detail"]["before"] != hash
        })
        .context("no activation")?;
    let before = event["detail"]["before"].as_str().unwrap_or("");
    let state = db.transition(id, |_, active| {
        ensure!(
            hash == active && !active.is_empty(),
            "stale regression report"
        );
        Ok(json!({"phase":"quarantined","candidate":hash,"base":before}))
    })?;
    if !before.is_empty() {
        if let Err(e) = db.switch("rollback", id, before, Some(hash), None, Some(&state)) {
            return Ok(json!({"phase":"quarantined","reason":e.to_string()}));
        }
    }
    Ok(latest(&db.events(id)?))
}
