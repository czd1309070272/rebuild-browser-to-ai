use super::*;
use crate::plugin::flag;
use anyhow::Context;

pub async fn run(args: &[String]) -> Result<()> {
    if matches!(args.first().map(String::as_str), Some("status" | "cancel")) {
        let id = args.get(1).context("missing plugin id")?;
        let task = flag(args, "--task-id").context("missing --task-id")?;
        let req = json!({"op":"plugin_task","id":id,"task":task,"cancel":args[0]=="cancel"});
        let result = if let Some(r) = remote::resolve(flag(args, "--remote"))? {
            let v = remote::call(&r, "default", req, REPLY_WAIT).await?;
            anyhow::ensure!(v["ok"] == true, "{}", v["text"]);
            v["result"].clone()
        } else {
            crate::plugin::task(&req)?
        };
        println!("{result}");
        return Ok(());
    }
    if args.first().map(String::as_str) != Some("run") {
        if args.is_empty() || matches!(args[0].as_str(), "help" | "--help") {
            println!("{}", crate::plugin::HELP);
        } else {
            anyhow::ensure!(flag(args, "--remote").is_none(), "management is local only");
            println!("{}", crate::plugin::command(args)?);
        }
        return Ok(());
    }
    let matched;
    let id = if args.get(1).is_some_and(|s| s == "--match") {
        matched = crate::plugin::resolve_match(args)?;
        &matched
    } else {
        args.get(1).context("missing plugin id")?
    };
    let name = flag(args, "--session")
        .map(str::to_owned)
        .or_else(|| std::env::var("AIB_SESSION").ok())
        .unwrap_or_else(|| "default".into());
    anyhow::ensure!(valid_name(&name), "invalid session");
    let target: u32 = flag(args, "--target")
        .context("expected --target ID")?
        .parse()?;
    let file = flag(args, "--file").context("expected --file PATH")?;
    anyhow::ensure!(
        std::fs::metadata(file)?.len() <= 256 * 1024,
        "input exceeds 256 KiB"
    );
    let rows: Vec<_> = std::fs::read_to_string(file)?
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let apply = args.iter().any(|s| s == "--apply");
    anyhow::ensure!(
        !(apply && args.iter().any(|s| s == "--preview")),
        "choose only one mode"
    );
    let task = flag(args, "--task-id")
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{}-{}", crate::audit::now_ms(), std::process::id()));
    anyhow::ensure!(valid_name(&task), "invalid task");
    let hash = crate::plugin::enabled_digest(id)?;
    let req = json!({"op":"plugin","id":id,"task":task,"target":target,"rows":rows,"apply":apply,"digest":hash});
    eprintln!("task {task}");
    let v = if let Some(r) = remote::resolve(flag(args, "--remote"))? {
        let response = remote::call(&r, &name, req, REPLY_WAIT).await;
        crate::plugin::receipt(id, &hash, &task, &r.name, response.as_ref().ok())?;
        response?
    } else {
        request(&name, req, false, REPLY_WAIT).await?
    };
    anyhow::ensure!(v["ok"] == true, "task {task}: {}", v["text"]);
    println!("{}", v["result"]);
    Ok(())
}
