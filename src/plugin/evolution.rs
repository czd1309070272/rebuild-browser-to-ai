//! Agent handoff protocol. Persist only bounded signals, never page text or user rows.
use super::{
    Store, flag,
    package::{self, Package, digest},
    sdk,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::Path;

pub fn latest(events: &[Value]) -> Value {
    events
        .iter()
        .rev()
        .find(|e| e["op"] == "evolution")
        .map(|e| e["detail"].clone())
        .unwrap_or(Value::Null)
}

fn number(args: &[String], key: &str, default: u64) -> Result<u64> {
    Ok(flag(args, key)
        .map(str::parse)
        .transpose()?
        .unwrap_or(default))
}
fn code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn set(mut state: Value, phase: &str) -> Value {
    state["phase"] = json!(phase);
    state
}
fn over(s: &Value) -> bool {
    s["attempt"].as_u64().unwrap_or(3) >= 3
        || s["tokens"].as_u64().unwrap_or(u64::MAX) >= s["limit"].as_u64().unwrap_or(0)
        || crate::audit::now_ms() >= s["deadline"].as_u64().unwrap_or(0)
}

fn observe(args: &[String], active: &str, old: Value) -> Result<Value> {
    let signal = flag(args, "--signal").context("missing --signal")?;
    let task = flag(args, "--task-id")
        .filter(|s| code(s))
        .context("need opaque --task-id")?;
    let blocked = matches!(signal, "challenge" | "suspected-block" | "uncertain");
    if blocked {
        return Ok(json!({"phase":"human","signal":signal,"taskId":task,"base":active}));
    }
    let phase = old["phase"].as_str().unwrap_or("");
    if phase == "human" || phase == "quarantined" {
        return Ok(old);
    }
    if matches!(
        phase,
        "draft" | "repair" | "verifying" | "ready" | "exhausted"
    ) && matches!(signal, "offline" | "login" | "denied" | "success")
    {
        return Ok(old);
    }
    if matches!(signal, "offline" | "login" | "denied" | "success") {
        return Ok(json!({"phase":"ignored","signal":signal,"taskId":task,"base":active}));
    }
    let capability = flag(args, "--capability").context("missing --capability")?;
    let component = flag(args, "--component")
        .filter(|s| code(s))
        .context("need --component")?;
    let same = old["base"] == active
        && old["component"] == component
        && old["capability"] == capability
        && old["signal"] == signal;
    if matches!(phase, "draft" | "repair" | "verifying" | "ready") {
        ensure!(same, "different development task already active");
        return Ok(old);
    }
    if phase == "exhausted" || (same && old["taskId"] == task && phase != "closed") {
        return Ok(old);
    }
    let repeated = number(args, "--count", 1)?;
    let next = if !sdk::REGISTRY
        .iter()
        .any(|spec| spec.capability == capability)
    {
        "unsupported_capability"
    } else {
        match signal {
            "missing" | "recurring" | "slow" => "draft",
            "repeat" if repeated > 10 => "draft",
            "repeat" => "ignored",
            "fault" if same && phase == "watch" => "draft",
            "fault" => "watch",
            _ => bail!("unknown signal"),
        }
    };
    let limit = number(args, "--max-tokens", 12000)?.min(100_000);
    let ttl = number(args, "--seconds", 1800)?.min(86400);
    let mut state = json!({"phase":next,"signal":signal,"taskId":task,"component":component,"capability":capability,
        "base":active,"attempt":0,"tokens":0,"limit":limit,"deadline":crate::audit::now_ms()+ttl*1000});
    if next == "draft"
        && (over(&state) || number(args, "--benefit-ms", 1)? <= number(args, "--cost-ms", 0)?)
    {
        state["phase"] = json!("deferred");
    }
    Ok(state)
}

pub fn command(db: &mut Store, args: &[String]) -> Result<Value> {
    let id = args
        .get(1)
        .filter(|s| package::valid_id(s))
        .context("invalid plugin id")?;
    match args[0].as_str() {
        "observe" => {
            let origin = super::site::normalize(flag(args, "--site").context("missing site")?)?;
            db.transition_at(id, Some(&origin), |old, active| {
                let mut state = observe(args, active, old)?;
                state["site"] = json!(origin);
                Ok(state)
            })
        }
        "work" => Ok(latest(&db.events(id)?)),
        "review" => db.transition(id, |s, _| {
            ensure!(
                matches!(
                    s["phase"].as_str(),
                    Some("human" | "exhausted" | "deferred")
                ) && flag(args, "--ack") == s["taskId"].as_str(),
                "operator acknowledgement required"
            );
            Ok(set(s, "closed"))
        }),
        "draft" => {
            let state = latest(&db.events(id)?);
            ensure!(
                matches!(state["phase"].as_str(), Some("draft" | "repair")) && !over(&state),
                "no open work"
            );
            let dir = Path::new(args.get(2).context("missing new draft folder")?);
            let (mut m, source) = if let Some(hash) = state["candidate"]
                .as_str()
                .or_else(|| state["base"].as_str().filter(|s| !s.is_empty()))
            {
                let p = db.snapshot(hash)?;
                let mut m = p.manifest;
                ensure!(m.requires[0] == state["capability"], "changed capability");
                let (prefix, n) = m.version.rsplit_once('.').unwrap();
                m.version = format!(
                    "{}.{}",
                    prefix,
                    n.parse::<u32>()?
                        .checked_add(1)
                        .context("version overflow")?
                );
                (m, p.source)
            } else {
                let (m, src) = if state["capability"] == "records.v1" {
                    (
                        include_str!("../../plugins/filter-lines/plugin.json"),
                        include_str!("../../plugins/filter-lines/main.js"),
                    )
                } else {
                    (
                        include_str!("../../plugins/batch-select/plugin.json"),
                        include_str!("../../plugins/batch-select/main.js"),
                    )
                };
                let mut m: package::Manifest = serde_json::from_str(m)?;
                m.activation.tasks = vec![id.clone()];
                (m, src.into())
            };
            m.id = id.clone();
            if !m
                .activation
                .components
                .iter()
                .any(|v| v == &state["component"])
            {
                m.activation
                    .components
                    .push(state["component"].as_str().unwrap().into());
            }
            std::fs::create_dir(dir)?;
            std::fs::write(dir.join("plugin.json"), serde_json::to_vec_pretty(&m)?)?;
            std::fs::write(dir.join("main.js"), source)?;
            Ok(json!({"work":state,"version":m.version}))
        }
        "submit" => {
            let pkg = Package::load(Path::new(args.get(2).context("missing folder")?))?;
            ensure!(pkg.manifest.id == *id, "wrong candidate");
            let hash = digest(&pkg.bytes()?);
            let tokens = flag(args, "--tokens")
                .context("report --tokens")?
                .parse::<u64>()?;
            ensure!(tokens > 0, "zero cost");
            let claim = db.transition(id, |mut s, active| {
                ensure!(
                    matches!(s["phase"].as_str(), Some("draft" | "repair"))
                        && s["taskId"] == flag(args, "--task-id").context("missing --task-id")?
                        && s["base"] == active
                        && s["capability"] == pkg.manifest.requires[0]
                        && pkg
                            .manifest
                            .activation
                            .components
                            .iter()
                            .any(|v| v == &s["component"]),
                    "stale or incompatible work"
                );
                s["tokens"] = json!(s["tokens"].as_u64().unwrap().saturating_add(tokens));
                if over(&s) {
                    return Ok(set(s, "exhausted"));
                }
                s["attempt"] = json!(s["attempt"].as_u64().unwrap() + 1);
                s["candidate"] = json!(hash);
                s["started"] = json!(crate::audit::now_ms());
                Ok(set(s, "verifying"))
            })?;
            if claim["phase"] != "verifying" {
                return Ok(claim);
            }
            let result = db.candidate(&pkg, None, claim["taskId"].as_str().unwrap());
            let done = db.transition(id, |mut s, active| {
                if s != claim {
                    return Ok(s);
                }
                s["error"] = json!(
                    result.as_ref().err().map(|e| e
                        .to_string()
                        .chars()
                        .take(180)
                        .collect::<String>())
                );
                let phase = if s["base"] != active {
                    "stale"
                } else if crate::audit::now_ms() >= s["deadline"].as_u64().unwrap() {
                    "exhausted"
                } else if result.is_ok() {
                    "ready"
                } else if over(&s) {
                    "exhausted"
                } else {
                    "repair"
                };
                Ok(set(s, phase))
            })?;
            if done["phase"] == "ready" && args.iter().any(|s| s == "--auto") {
                return super::release::release(db, id, done, None);
            }
            Ok(done)
        }
        "recover" => db.transition(id, |s, _| {
            ensure!(
                s["phase"] == "verifying"
                    && crate::audit::now_ms()
                        .saturating_sub(s["started"].as_u64().context("missing start")?)
                        > 120_000,
                "no abandoned validation"
            );
            let phase = if over(&s) { "exhausted" } else { "repair" };
            Ok(set(s, phase))
        }),
        _ => bail!("unknown development command"),
    }
}
