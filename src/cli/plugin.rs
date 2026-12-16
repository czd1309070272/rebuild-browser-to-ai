use super::*;
use crate::plugin::flag;
use anyhow::Context;

pub async fn run(args: &[String]) -> Result<()> {
    if args.iter().any(|a| a == "--lane") {
        let key = flag(args, "--lane").context("missing lane name")?;
        anyhow::ensure!(valid_name(key) && !key.starts_with("--") && args.iter().filter(|v| *v == "--lane").count() == 1, "invalid lane");
        anyhow::ensure!(matches!(args.first().map(String::as_str), Some("run" | "discover" | "list" | "observe"))
            && !args.iter().any(|v| matches!(v.as_str(), "--all" | "--site")), "--lane requires a live plugin operation");
    }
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
    let op = args.first().map(String::as_str).unwrap_or_default();
    let live_observe = op == "observe" && flag(args, "--site").is_none();
    if op == "observe" && !live_observe {
        anyhow::ensure!(
            flag(args, "--session").is_none(),
            "choose a session or an offline site"
        );
    }
    if (!matches!(op, "run" | "discover" | "list") && !live_observe)
        || (op == "list" && args.iter().any(|v| v == "--all"))
    {
        if args.is_empty() || matches!(args[0].as_str(), "help" | "--help") {
            println!("{}", crate::plugin::HELP);
        } else {
            anyhow::ensure!(flag(args, "--remote").is_none(), "management is local only");
            println!("{}", crate::plugin::command(args)?);
        }
        return Ok(());
    }
    let name = flag(args, "--session")
        .map(str::to_owned)
        .or_else(|| std::env::var("AIB_SESSION").ok())
        .unwrap_or_else(|| "default".into());
    anyhow::ensure!(valid_name(&name), "invalid session");
    let remote = remote::resolve(flag(args, "--remote"))?;
    if remote.is_none() && read_state(&name).is_none() && matches!(op, "list" | "discover") {
        println!("[]");
        return Ok(());
    }
    let lane = flag(args, "--lane");
    let query = lanes::route(json!({"op":"plugin_catalog"}), lane)?;
    let response = if let Some(r) = &remote {
        remote::call(r, &name, query, REPLY_WAIT).await?
    } else {
        request(&name, query, false, REPLY_WAIT).await?
    };
    anyhow::ensure!(response["ok"] == true, "{}", response["text"]);
    let catalog = &response["result"];
    if live_observe {
        let origin = catalog["origin"].as_str().context("missing site")?;
        let mut local = args.to_vec();
        local.extend(["--site".to_string(), origin.to_string()]);
        println!("{}", crate::plugin::command(&local)?);
        return Ok(());
    }
    let auto = op == "run" && args.get(1).is_some_and(|s| s == "--match");
    let found = crate::plugin::site::visible(catalog, args, auto || op == "discover")?;
    if op != "run" {
        println!("{}", Value::Array(found));
        return Ok(());
    }
    let id = if auto {
        for key in ["--task", "--component"] {
            anyhow::ensure!(flag(args, key).is_some_and(|v| !v.is_empty()), "need {key}");
        }
        anyhow::ensure!(!found.is_empty(), "no matching plugin");
        anyhow::ensure!(found.len() == 1, "ambiguous plugins");
        found[0]["id"].as_str().context("missing plugin ID")?
    } else {
        args.get(1).context("missing plugin id")?.as_str()
    };
    let hash = catalog["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id && found.iter().any(|m| m["id"] == id))
        .and_then(|v| v["digest"].as_str())
        .context("plugin unavailable on this site")?;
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
    let req = json!({"op":"plugin","id":id,"task":task,"target":target,"rows":rows,"apply":apply,"digest":hash});
    let req = lanes::route(req, lane)?;
    eprintln!("task {task}");
    let v = if let Some(r) = &remote {
        let response = remote::call(r, &name, req, REPLY_WAIT).await;
        crate::plugin::receipt(id, hash, &task, &r.name, response.as_ref().ok())?;
        response?
    } else {
        request(&name, req, false, REPLY_WAIT).await?
    };
    anyhow::ensure!(v["ok"] == true, "task {task}: {}", v["text"]);
    println!("{}", v["result"]);
    Ok(())
}
