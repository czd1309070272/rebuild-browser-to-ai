//! JS gets immutable copies of input data only. No page script, I/O or host callbacks.
use super::package::Package;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Clone)]
pub struct OptionRow {
    pub path: String,
    #[serde(default)]
    pub disabled: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub options: Vec<OptionRow>,
    pub selected: Vec<String>,
}
#[derive(Serialize)]
pub struct Plan {
    pub indices: Vec<usize>,
    pub skipped: Vec<(usize, &'static str)>,
}

pub fn worker() -> Result<()> {
    let (source, data): (String, serde_json::Value) =
        serde_json::from_reader(std::io::stdin().take(4 * 1024 * 1024))?;
    let rt = rquickjs::Runtime::new()?;
    rt.set_memory_limit(32 * 1024 * 1024);
    rt.set_max_stack_size(384 * 1024);
    let deadline = Instant::now() + Duration::from_secs(2);
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let ctx = rquickjs::Context::full(&rt)?;
    let script = format!("'use strict';\n{source}\n;JSON.stringify(plan(__aib_input))");
    let result = ctx.with(|c| {
        let input = c.json_parse(data.to_string())?;
        c.globals().set("__aib_input", input)?;
        c.eval::<String, _>(script)
    })?;
    ensure!(result.len() <= 16384, "oversize result");
    let indices: Vec<Option<usize>> = serde_json::from_str(&result)?;
    serde_json::to_writer(std::io::stdout(), &indices)?;
    Ok(())
}

fn compute(pkg: &Package, input: &[String], snapshot: &Snapshot) -> Result<Vec<Option<usize>>> {
    invoke(pkg, json!({"input":input,"options":snapshot.options}))
}

pub fn records(pkg: &Package, input: &[String], rows: &[String]) -> Result<Vec<String>> {
    let choices = invoke(pkg, json!({"input":input,"records":rows}))?;
    let mut seen = std::collections::HashSet::new();
    choices
        .into_iter()
        .map(|index| {
            let i = index.context("missing record index")?;
            ensure!(
                seen.insert(i) && i < rows.len(),
                "duplicate or invalid record index"
            );
            Ok(rows[i].clone())
        })
        .collect()
}

fn invoke(pkg: &Package, data: serde_json::Value) -> Result<Vec<Option<usize>>> {
    let bytes = serde_json::to_vec(&(&pkg.source, data))?;
    ensure!(bytes.len() < 4 * 1024 * 1024, "snapshot too large");
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("__plugin_worker")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let io = std::thread::spawn(move || -> Result<Vec<u8>> {
        stdin.write_all(&bytes)?;
        drop(stdin);
        let mut out = Vec::new();
        stdout.read_to_end(&mut out)?;
        Ok(out)
    });
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            let out = io
                .join()
                .map_err(|_| anyhow::anyhow!("worker pipe failed"))??;
            ensure!(status.success(), "planner execution failed");
            return Ok(serde_json::from_slice(&out)?);
        }
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("planner timeout")
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn plan(pkg: &Package, input: &[String], snapshot: &Snapshot) -> Result<Plan> {
    ensure!(
        !input.is_empty() && input.len() <= 1000,
        "expected 1..1000 rows"
    );
    let proposed = compute(pkg, input, snapshot)?;
    ensure!(
        proposed.len() == input.len(),
        "expected one result per input"
    );
    let mut result = Plan {
        indices: vec![],
        skipped: vec![],
    };
    let mut seen = std::collections::HashSet::new();
    for (i, (key, choice)) in input.iter().zip(proposed).enumerate() {
        let mut hits =
            snapshot.options.iter().enumerate().filter(|(_, o)| {
                o.path == *key || o.path.rsplit(" / ").next() == Some(key.as_str())
            });
        let first = hits.next();
        let unique = first.filter(|_| hits.next().is_none());
        if let Some(index) = choice {
            ensure!(
                unique.map(|(n, _)| n) == Some(index),
                "unauthorized index at row {}",
                i + 1
            );
        }
        let reason = match unique {
            None if first.is_none() => "missing",
            None => "ambiguous",
            Some((_, o)) if !seen.insert(&o.path) => "duplicate",
            Some((_, o)) if snapshot.selected.contains(&o.path) => "existing",
            Some((_, o)) if o.disabled => "disabled",
            Some(_) if choice.is_none() => "unmatched",
            Some((index, _)) => {
                result.indices.push(index);
                continue;
            }
        };
        result.skipped.push((i + 1, reason));
    }
    Ok(result)
}

pub fn verify(pkg: &Package) -> Result<()> {
    if super::sdk::resolve(&pkg.manifest)?.kind == super::sdk::Kind::Records {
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
