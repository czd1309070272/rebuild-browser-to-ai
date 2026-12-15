//! Trusted offline oracle. No Session, network, user profile, or candidate-supplied report.
use super::{
    package::Package,
    planner::{OptionRow, Snapshot, plan, records},
    sdk::{self, Kind},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::time::Instant;

const VERSION: &str = "offline-2";

fn fixture(pkg: &Package) -> Result<()> {
    if sdk::resolve(&pkg.manifest)?.kind == Kind::Records {
        let rows = ["North".to_string(), "South".to_string()];
        ensure!(
            records(pkg, &["*".into()], &rows)? == rows,
            "records wildcard fixture"
        );
        return Ok(());
    }
    let mut options: Vec<_> = (1..=200)
        .map(|i| OptionRow {
            path: format!("Team / Member{i}"),
            disabled: false,
        })
        .collect();
    for path in ["A / Same", "B / Same", "Blocked"] {
        options.push(OptionRow {
            path: path.into(),
            disabled: path == "Blocked",
        });
    }
    let snap = Snapshot {
        options,
        selected: vec!["Team / Member1".into()],
    };
    let mut rows: Vec<_> = (1..=200).map(|i| format!("Member{i}")).collect();
    rows.extend(["Same", "Missing", "Blocked", "Member2", "B / Same"].map(String::from));
    let p = plan(pkg, &rows, &snap).context("selection.v1 fixture")?;
    ensure!(
        p.indices == (1..200).chain([201]).collect::<Vec<_>>() && p.skipped.len() == 5,
        "fixture mismatch"
    );
    Ok(())
}

// Reordered, redacted regression snapshots. The candidate never sees expected answers.
fn replay(pkg: &Package) -> Result<()> {
    match sdk::resolve(&pkg.manifest)?.kind {
        Kind::Selection => {
            let snapshot = Snapshot {
                options: ["West / Lee", "East / Kim", "West / Kim", "East / Wu"]
                    .map(|s| OptionRow {
                        path: s.into(),
                        disabled: false,
                    })
                    .to_vec(),
                selected: vec!["West / Lee".into()],
            };
            let input = ["Kim", "East / Kim", "Lee", "West / Kim", "East / Kim"].map(String::from);
            let p = plan(pkg, &input, &snapshot)?;
            ensure!(
                p.indices == [1, 2] && p.skipped.len() == 3,
                "replay: ambiguous, duplicate or existing selection"
            );
        }
        Kind::Records => {
            let rows = ["North", "South", "North", "部门 / 甲", "A\u{2028}B"].map(String::from);
            ensure!(
                records(pkg, &["*".into()], &rows)? == rows,
                "replay: missing or reordered records"
            );
            records(pkg, &["South".into()], &rows)?;
        }
    }
    Ok(())
}

fn sample(pkg: &Package) -> Result<u64> {
    let start = Instant::now();
    fixture(pkg)?;
    Ok(start.elapsed().as_micros() as u64)
}

fn stats(mut samples: Vec<u64>) -> Value {
    samples.sort_unstable();
    json!({"medianUs":(samples[9]+samples[10])/2,"p95Us":samples[18],"samples":samples.len()})
}

fn compare(pkg: &Package, prior: &Package) -> Result<(Value, Value)> {
    let (mut new, mut old) = (vec![], vec![]);
    for i in 0..22 {
        let (n, o) = if i % 2 == 0 {
            (sample(pkg)?, sample(prior)?)
        } else {
            let o = sample(prior)?;
            (sample(pkg)?, o)
        };
        if i >= 2 {
            new.push(n);
            old.push(o);
        }
    }
    Ok((stats(new), stats(old)))
}

fn regressed(new: &Value, old: &Value) -> bool {
    let n = new["p95Us"].as_u64().unwrap();
    let o = old["p95Us"].as_u64().unwrap();
    n > o + std::cmp::max(o / 10, 20_000)
}

pub fn validate(
    pkg: &Package,
    hash: &str,
    baseline: &str,
    prior: Option<&Package>,
) -> (Value, Result<()>) {
    let start = Instant::now();
    let mut detail = json!({"validator":VERSION,"candidate":hash,"base":baseline,"suite":pkg.manifest.requires[0],"sdk":1,"policy":2});
    let result = (|| -> Result<()> {
        fixture(pkg)?;
        replay(pkg)?;
        detail["replay"] = json!("pass");
        if let Some(old) = prior {
            ensure!(
                old.manifest.requires == pkg.manifest.requires,
                "incompatible baseline"
            );
            if old.source != pkg.source {
                for round in 1..=2 {
                    let (new, base) = compare(pkg, old)?;
                    let slow = regressed(&new, &base);
                    detail["benchmark"] = json!({"candidate":new,"baseline":base,"round":round});
                    if !slow {
                        break;
                    }
                    ensure!(round < 2, "repeated performance regression");
                }
            }
        }
        Ok(())
    })();
    detail["pass"] = json!(result.is_ok());
    detail["error"] = json!(result.as_ref().err().map(|e| e.to_string()));
    detail["elapsedMs"] = json!(start.elapsed().as_millis() as u64);
    (detail, result)
}

pub fn passed(event: &Value, hash: &str) -> bool {
    let d = &event["detail"];
    d["pass"] == true
        && d["validator"] == VERSION
        && d["candidate"] == hash
        && d["replay"] == "pass"
}
