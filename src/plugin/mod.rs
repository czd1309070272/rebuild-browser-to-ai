//! Local lifecycle commands. Browser integration lives outside this module.
mod evolution;
#[cfg(windows)]
mod limits;
mod package;
mod planner;
mod policy;
mod release;
pub mod run;
mod sdk;
mod store;
mod verifier;
use anyhow::{Context, Result, ensure};
use package::{Package, digest};
use serde_json::{Value, json};
use std::path::Path;
use store::Store;

pub const HELP:&str="aib plugin init <id> | test <folder> [--parent VERSION] [--reason TEXT] | install <folder> --digest HASH
aib plugin promote <folder> --base DIGEST --reason TEXT
aib plugin run <id> --target N --file PATH [--preview | --apply] [--task-id ID]
aib plugin observe ID --task-id TASK --signal SIGNAL [--component KIND --capability CAP --count N]
aib plugin work|recover ID | review ID --ack TASK
aib plugin draft ID NEW_DIR | submit ID DIR --task-id TASK --tokens N
aib plugin release ID [--approve-digest HASH] | regression ID --digest HASH
aib plugin run --match --task TEXT --component KIND --target N --file PATH
aib plugin capabilities
aib plugin grant <id> --preview-id ID --task-id ID
aib plugin status|cancel <id> --task-id ID [--remote NAME]
aib plugin list | discover [--task TEXT] [--component KIND] | inspect <id@version>
aib plugin enable <id@version> [--approve-digest HASH]
aib plugin disable|pin|unpin|remove <id@version> | rollback <id> --to VERSION
aib plugin history|audit|report <id> | diff <id> <from> <to>";

pub fn worker() -> Result<()> {
    #[cfg(windows)]
    limits::restrict()?;
    planner::worker()
}

pub fn flag<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
}

pub fn command(args: &[String]) -> Result<Value> {
    let op = args.first().context(HELP)?.as_str();
    let key = args.get(1).map(String::as_str).unwrap_or("");
    let id = key.split('@').next().unwrap_or("");
    let mut db = Store::open()?;
    match op {
        "release" | "regression" => release::command(&db, args),
        "observe" | "work" | "review" | "draft" | "submit" | "recover" => {
            evolution::command(&mut db, args)
        }
        "capabilities" => Ok(json!({"apiVersion":1,"operations":sdk::REGISTRY})),
        "grant" => policy::grant(
            &db,
            key,
            flag(args, "--preview-id").context(HELP)?,
            flag(args, "--task-id").context(HELP)?,
        ),
        "init" => {
            ensure!(package::valid_id(key), "invalid id");
            std::fs::create_dir(key)?;
            let dir = Path::new(key);
            std::fs::write(
                dir.join("plugin.json"),
                include_str!("../../plugins/batch-select/plugin.json").replace("batch-select", key),
            )?;
            std::fs::write(
                dir.join("main.js"),
                include_str!("../../plugins/batch-select/main.js"),
            )?;
            Ok(json!({"created":key}))
        }
        "test" | "install" => {
            let pkg = Package::load(Path::new(key))?;
            if op == "test" {
                let hash = db.candidate(
                    &pkg,
                    flag(args, "--parent"),
                    flag(args, "--reason").unwrap_or(""),
                )?;
                Ok(json!({"pass":true,"digest":hash}))
            } else {
                let hash = digest(&pkg.bytes()?);
                ensure!(
                    flag(args, "--digest") == Some(hash.as_str()),
                    "digest mismatch"
                );
                db.change(op, &pkg.manifest.id, &hash)
            }
        }
        "promote" => {
            let pkg = Package::load(Path::new(key))?;
            let base = flag(args, "--base").context("missing --base")?;
            let reason = flag(args, "--reason")
                .filter(|s| !s.trim().is_empty())
                .context("missing --reason")?;
            db.promote(&pkg, base, reason)
        }
        "list" => db.list(),
        "discover" => {
            let mut out = vec![];
            for row in db.list()?.as_array().unwrap() {
                if row["enabled"] != true || !db.available(row["digest"].as_str().unwrap())? {
                    continue;
                }
                let m = db.snapshot(row["digest"].as_str().unwrap())?.manifest;
                if flag(args, "--component")
                    .is_some_and(|kind| !m.activation.components.iter().any(|s| s == kind))
                {
                    continue;
                }
                if flag(args, "--task")
                    .is_some_and(|task| !m.activation.tasks.iter().any(|s| task.contains(s)))
                {
                    continue;
                }
                out.push(m);
            }
            Ok(json!(out))
        }
        "history" | "audit" | "report" => {
            let hash = if key.contains('@') {
                Some(db.resolve(key)?)
            } else {
                None
            };
            let rows = db
                .events(id)?
                .into_iter()
                .filter(|e| {
                    hash.as_ref().is_none_or(|h| e["digest"] == *h)
                        && (op != "report" || e["op"] == "test")
                        && flag(args, "--task").is_none_or(|t| e["detail"]["task"] == t)
                })
                .collect::<Vec<_>>();
            Ok(json!(rows))
        }
        "inspect" => Ok(json!(db.snapshot(&db.resolve(key)?)?.manifest)),
        "diff" => {
            let load = |i: usize| {
                db.snapshot(&db.resolve(&format!("{id}@{}", args.get(i).context(HELP)?))?)
            };
            let (a, b) = (load(2)?, load(3)?);
            let left: Vec<_> = a.source.lines().collect();
            let right: Vec<_> = b.source.lines().collect();
            let changes: Vec<_> = (0..left.len().max(right.len()))
                .filter(|&i| left.get(i) != right.get(i))
                .map(|i| json!({"line":i+1,"before":left.get(i),"after":right.get(i)}))
                .collect();
            Ok(json!({"before":a.manifest,"after":b.manifest,"changes":changes}))
        }
        "rollback" => db.change(
            op,
            id,
            &db.resolve(&format!("{id}@{}", flag(args, "--to").context(HELP)?))?,
        ),
        "enable" if flag(args, "--approve-digest").is_some() => db.reviewed_enable(
            id,
            &db.resolve(key)?,
            flag(args, "--approve-digest").unwrap(),
        ),
        "enable" | "disable" | "remove" | "pin" | "unpin" => db.change(op, id, &db.resolve(key)?),
        _ => anyhow::bail!(HELP),
    }
}

pub fn resolve_match(args: &[String]) -> Result<String> {
    let task = flag(args, "--task")
        .filter(|s| !s.is_empty())
        .context("need --task")?;
    let kind = flag(args, "--component")
        .filter(|s| !s.is_empty())
        .context("need --component")?;
    let found = command(&[
        "discover".into(),
        "--task".into(),
        task.into(),
        "--component".into(),
        kind.into(),
    ])?;
    let matches = found.as_array().unwrap();
    ensure!(!matches.is_empty(), "no matching plugin");
    ensure!(matches.len() == 1, "ambiguous plugins");
    Ok(matches[0]["id"].as_str().unwrap().into())
}

pub fn enabled_digest(id: &str) -> Result<String> {
    ensure!(package::valid_id(id), "invalid plugin ID");
    let db = Store::open()?;
    let hash = db.resolve(id)?;
    db.snapshot(&hash)?;
    Ok(hash)
}

pub fn receipt(
    id: &str,
    hash: &str,
    task: &str,
    remote: &str,
    response: Option<&Value>,
) -> Result<()> {
    let verified = response.is_some_and(|v| {
        v["ok"] == true && v["result"]["digest"] == hash && v["result"]["task"] == task
    });
    Store::open()?.event(
        id,
        hash,
        "remote.receipt",
        json!({"task":task,"remote":remote,"verified":verified}),
    )?;
    ensure!(
        verified || !response.is_some_and(|v| v["ok"] == true),
        "unexpected receipt"
    );
    Ok(())
}

pub fn task(req: &Value) -> Result<Value> {
    let id = req["id"].as_str().context("missing id")?;
    ensure!(package::valid_id(id), "invalid id");
    let key = req["task"].as_str().context("missing task")?;
    let db = Store::open()?;
    let last = db
        .evidence(id, "", Some(key), None)?
        .into_iter()
        .rev()
        .find(|e| {
            e["detail"]["task"] == key
                && matches!(
                    e["op"].as_str(),
                    Some("run.start" | "batch" | "run.end" | "run.review" | "cancel")
                )
        })
        .context("unknown task")?;
    if req["cancel"] == true && matches!(last["op"].as_str(), Some("run.start" | "batch")) {
        db.event(
            id,
            last["digest"].as_str().context("missing digest")?,
            "cancel",
            json!({"task":key}),
        )?;
        return Ok(json!({"task":key,"cancel_requested":true}));
    }
    Ok(last)
}
