//! Local lifecycle commands. Browser integration lives outside this module.
mod package;
mod planner;
pub mod run;
mod store;
use anyhow::{Context, Result, ensure};
use package::{Package, digest};
use serde_json::{Value, json};
use std::path::Path;
use store::Store;

pub const HELP:&str="aib plugin init <id> | test <folder> [--parent VERSION] [--reason TEXT] | install <folder> --digest HASH
aib plugin run <id> --target N --file PATH [--preview | --apply] [--task-id ID]
aib plugin list | discover [--task TEXT] [--component KIND] | inspect <id@version>
aib plugin enable|disable|pin|unpin|remove <id@version> | rollback <id> --to VERSION
aib plugin history|audit|report <id> | diff <id> <from> <to>";

pub fn worker() -> Result<()> {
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
        "list" => db.list(),
        "discover" => {
            let mut out = vec![];
            for row in db.list()?.as_array().unwrap() {
                if row["enabled"] != true {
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
            Ok(json!({"before":a,"after":b}))
        }
        "rollback" => db.change(
            op,
            id,
            &db.resolve(&format!("{id}@{}", flag(args, "--to").context(HELP)?))?,
        ),
        "enable" | "disable" | "remove" | "pin" | "unpin" | "update" => {
            db.change(op, id, &db.resolve(key)?)
        }
        _ => anyhow::bail!(HELP),
    }
}
