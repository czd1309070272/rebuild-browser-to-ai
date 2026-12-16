// the tool list is one big json! literal
#![recursion_limit = "512"]

mod audit;
mod gateway;
use aib_runtime::cdp;
mod cli;
use aib_runtime::dev;
mod evidence;
use aib_runtime::home;
use aib_runtime::pace;
use aib_runtime::pace_config;
mod mcp;
mod plugin;
use aib_runtime::reform;
mod session;
mod sites;
use aib_runtime::vision;

use anyhow::{Result, bail};
use session::Session;
use std::time::Instant;

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("__plugin_worker") {
        return plugin::worker();
    }
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    let args: Vec<String> = cli::hoist_global_options(std::env::args().skip(1).collect());
    if args.first().is_some_and(|s| s == "hub") { return gateway::hub::agent(&args[1..]).await; }
    if args.first().is_some_and(|s| s == "gateway") {
        return gateway::run(&args[1..]).await;
    }
    if args.first().is_some_and(|s| s == "plugin") {
        return cli::plugin::run(&args[1..]).await;
    }
    if args.first().map(String::as_str) == Some("mcp") {
        // `aib mcp --remote NAME` (or AIB_REMOTE): the tools work on that other computer's browsers
        let target = args.windows(2).find(|pair| pair[0] == "--remote").map(|pair| pair[1].as_str());
        return mcp::serve(cli::remote::resolve(target)?).await;
    }
    if args.first().map(String::as_str) == Some("clear") {
        let yes = args.iter().any(|a| a == "--yes" || a == "-y");
        return clear(args.iter().skip(1).find(|a| !a.starts_with('-')).map(String::as_str), yes).await;
    }
    if args.first().map(String::as_str) == Some("login") {
        return login(args.get(1).map(String::as_str)).await;
    }
    // page commands (aib open, aib click 12 ...) go to a background process that keeps the browser
    if args.first().is_some_and(|a| cli::is_command(a)) {
        return cli::run(args).await;
    }
    let json_out = args.iter().any(|a| a == "--json");
    let Some(url) = args.iter().find(|a| !a.starts_with("--")) else {
        bail!("usage: aib <url> [--json] | aib open <url> and other page commands (aib help) | aib mcp | aib login [url] | aib clear [site] [--yes]");
    };

    // a first word that is no command and no address is a mistyped command, not a page to open
    if !url.contains(['.', ':', '/']) && !url.eq_ignore_ascii_case("localhost") {
        bail!("unknown command {url:?}{} (`aib help` lists the commands)", cli::closest_command(url).map(|c| format!(", did you mean {c:?}?")).unwrap_or_default());
    }
    let url = &mcp::normalize_url(url);

    let t0 = Instant::now();
    let mut s = Session::start(cdp::Mode::Headless, None).await?;
    let t_launch = t0.elapsed();
    let t = Instant::now();
    let r = async {
        s.goto(url).await?;
        let t_load = t.elapsed();
        let tm = s.snapshot().await?;
        anyhow::Ok((s.last.take().unwrap(), t_load, tm))
    }
    .await;
    s.close().await;
    let (page, t_load, tm) = r?;

    if json_out {
        println!("{}", serde_json::to_string(&page)?);
    } else {
        println!("# {}\n{}\n\n{}", page.title, page.url, page.text);
    }
    eprintln!(
        "launch {:?} | load {:?} | snapshot {:?} | reform {:?} | nodes {} | elements {} | out {} bytes",
        t_launch, t_load, tm.snapshot, tm.reform, page.node_count, page.elements.len(), page.text.len()
    );
    Ok(())
}

/// `aib clear site`: forget one site (cookies + stored data). `aib clear`: wipe the whole saved
/// profile (every sign-in), after asking.
async fn clear(site: Option<&str>, yes: bool) -> Result<()> {
    let profile = cdp::Profile::acquire_persistent()?;
    match site {
        Some(site) => {
            let Some(host) = session::site_host(site) else { bail!("not a site: {site:?} (give a host like example.com)") };
            let s = Session::start(cdp::Mode::Headless, Some(profile)).await?;
            let r = s.clear_site(site).await;
            s.close().await;
            let (cookies, origins) = r?;
            println!("aib clear: {host}: removed {cookies} cookies and the data stored by {origins} host(s).");
        }
        None => {
            let path = profile.path.clone();
            if !yes {
                eprint!("This deletes aib's whole browser profile ({}): every sign-in, cookie and stored site data. Continue? [y/N] ", path.display());
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    println!("aib clear: nothing deleted.");
                    return Ok(());
                }
            }
            drop(profile); // release the lock file inside the folder
            std::fs::remove_dir_all(&path)?;
            println!("aib clear: profile deleted; the next run starts with a fresh one.");
        }
    }
    Ok(())
}

/// Open the saved profile in a normal window so the user can sign in to sites (search engines,
/// accounts) once; aib then visits them with those cookies like the user's own browser would.
async fn login(url: Option<&str>) -> Result<()> {
    let profile = cdp::Profile::acquire_persistent()?;
    let mut s = Session::start(cdp::Mode::Visible, Some(profile)).await?;
    let url = url.unwrap_or("https://www.baidu.com/");
    let url = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
    let _ = s.goto(&url).await;
    // the launch's own blank tab is just clutter here
    if let Ok(r) = s.browser.cdp.send("Target.getTargets", serde_json::json!({}), None).await {
        let v: serde_json::Value = serde_json::from_str(r.get()).unwrap_or_default();
        for t in v["targetInfos"].as_array().into_iter().flatten() {
            if t["type"] == "page" && t["url"] == "about:blank" {
                let _ = s.browser.cdp.send("Target.closeTarget", serde_json::json!({"targetId": t["targetId"]}), None).await;
            }
        }
    }
    eprintln!(
        "aib login: a browser window with aib's profile is open ({}).\n\
Sign in to the sites you want aib to use (open more tabs if you like), then close the window.",
        s.browser.profile_dir().display()
    );
    s.browser.wait_exit().await;
    eprintln!("aib login: window closed, sign-ins are saved.");
    Ok(())
}
