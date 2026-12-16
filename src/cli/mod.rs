//! The command-line front end: `aib open <url>`, `aib click 12`, `aib find price` ...
//!
//! Each command is sent to a background process (`aib daemon`) that keeps one browser session
//! alive between commands, so element ids and page state carry over exactly as they do over MCP,
//! and the replies are the same text. The daemon starts by itself on the first command, listens on
//! 127.0.0.1 only (a random port and token kept in a file of the user's own profile folder), and
//! exits after `AIB_DAEMON_IDLE` seconds without a command (default 1800), closing its browser.
//! `--session NAME` (or `AIB_SESSION`) picks another session with its own browser and tabs.
//! Development mode (`AIB_DEV=1`) is decided when the background process starts, as for the MCP server.

mod args;
mod lanes;
pub mod plugin;
pub mod remote;

use crate::mcp::Runner;
use anyhow::{Result, anyhow, bail};
use args::{DEV_TOOLS, HELP, TOOLS, build, command_help, is_dev_command, parse, uses_target};
pub use args::is_command;
/// So the MCP server's own registration (`mcp::register`) can gate a `call` the same way this
/// background process does: the same tool whitelist and the same development-mode check.
pub(crate) use args::{DEV_TOOLS as DAEMON_TOOLS, TOOLS as ALL_TOOLS, uses_target as call_uses_target};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const IDLE_DEFAULT_S: u64 = 1800;
const REPLY_WAIT: Duration = Duration::from_secs(130); // a tool call is capped at 90 s on the daemon side
const STEPS_WAIT: Duration = Duration::from_secs(200); // a batch of steps at 195 s

/// Also used by the MCP server (`mcp::register`) to put its own session next to the CLI's, so
/// `aib status` and the launcher see both the same way.
pub(crate) fn state_dir() -> PathBuf {
    crate::home::root().join("daemon")
}

pub(crate) fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

struct State {
    port: u16,
    token: String,
}

fn read_state(name: &str) -> Option<State> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(state_dir().join(format!("{name}.json"))).ok()?).ok()?;
    Some(State { port: u16::try_from(v["port"].as_u64()?).ok()?, token: v["token"].as_str()?.to_string() })
}

pub(crate) fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    (0u8..2)
        .map(|i| {
            // RandomState is seeded by the operating system
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u32(std::process::id());
            h.write_u128(nanos);
            h.write_u8(i);
            format!("{:016x}", h.finish())
        })
        .collect()
}

fn dev_env() -> bool {
    std::env::var("AIB_DEV").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

// ---- client ----

/// `aib --session x console` means `aib console --session x`: leading `--session` / `--budget`
/// are moved behind the command when a page command follows them.
pub fn hoist_global_options(args: Vec<String>) -> Vec<String> {
    let mut i = 0;
    while i + 1 < args.len() && matches!(args[i].as_str(), "--session" | "--budget" | "--remote" | "--lane") {
        i += 2;
    }
    if i == 0 || !args.get(i).is_some_and(|c| is_command(c) || c == "plugin") {
        return args;
    }
    let mut out = vec![args[i].clone()];
    out.extend_from_slice(&args[i + 1..]);
    out.extend_from_slice(&args[..i]);
    out
}

/// The command a mistyped word most likely meant (an edit distance of at most 2).
pub fn closest_command(word: &str) -> Option<&'static str> {
    fn distance(a: &str, b: &str) -> usize {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for i in 1..=a.len() {
            let mut prev = row[0];
            row[0] = i;
            for j in 1..=b.len() {
                let keep = row[j];
                row[j] = (row[j] + 1).min(row[j - 1] + 1).min(prev + usize::from(a[i - 1] != b[j - 1]));
                prev = keep;
            }
        }
        row[b.len()]
    }
    args::COMMANDS.iter().map(|c| (distance(word, c), *c)).filter(|(d, _)| *d <= 2).min().map(|(_, c)| c)
}

pub async fn run(args: Vec<String>) -> Result<()> {
    let cmd = args[0].as_str();
    // `aib click --help`, `aib click -h`, `aib help click`: that command's usage, nothing else runs
    let asks = if cmd == "help" { args.get(1).map(String::as_str) } else if args[1..].iter().any(|a| a == "--help") || args[1..] == ["-h".to_string()] { Some(cmd) } else { None };
    if let Some(c) = asks.filter(|c| *c != "daemon") {
        match command_help(c) {
            Some(h) => print!("{h}"),
            None if c.starts_with('-') => print!("{HELP}"),
            None => bail!("no command {c:?}. `aib help` lists them"),
        }
        return Ok(());
    }
    let p = parse(cmd, &args[1..])?;
    let lane = p.val.get("lane").map(String::as_str);
    if lane.is_some() && (matches!(cmd, "serve" | "daemon" | "remote" | "status" | "help") || p.on.contains("all")) {
        bail!("--lane is for page commands and stop only; cannot combine with --all");
    }
    // another computer's browsers: `--remote NAME` or AIB_REMOTE (not for the commands that manage this one)
    if !matches!(cmd, "serve" | "remote" | "daemon" | "help") {
        if let Some(target) = remote::resolve(p.val.get("remote").map(String::as_str))? {
            let _ = REMOTE_TARGET.set(target);
        }
    }
    let name = p.val.get("session").cloned().or_else(|| std::env::var("AIB_SESSION").ok().filter(|s| !s.is_empty())).unwrap_or_else(|| "default".into());
    if !valid_name(&name) {
        bail!("a session name is letters, digits, . _ - (at most 40), got {name:?}");
    }
    match cmd {
        "help" => {
            print!("{HELP}");
            Ok(())
        }
        "daemon" => daemon(&name).await,
        "serve" => remote::serve_cmd(&p).await,
        "remote" => remote::remote_cmd(&p).await,
        "status" => status().await,
        "stop" if lane.is_some() => {
            let v = request(&name, lanes::route(json!({"op":"stop"}), lane)?, false, REPLY_WAIT).await?;
            anyhow::ensure!(v["ok"] == true, "{}", v["text"]);
            println!("{}", v["text"].as_str().unwrap_or_default());
            Ok(())
        }
        "stop" => stop(&name, p.on.contains("all")).await,
        _ => {
            let (tool, targs) = build(cmd, &p)?;
            // No point starting a browser for a command that needs development mode: the process
            // would start without it.
            if (is_dev_command(cmd) || uses_target(&targs)) && !dev_env() && read_state(&name).is_none() && REMOTE_TARGET.get().is_none() {
                bail!("{cmd} is a development-mode command: start the session with AIB_DEV=1 (for example `AIB_DEV=1 aib open <url>`; in PowerShell `$env:AIB_DEV=1` first)");
            }
            let cwd = std::env::current_dir().ok().map(|c| c.to_string_lossy().into_owned());
            let wait = if tool == "steps" { STEPS_WAIT } else { REPLY_WAIT };
            let reply = request(&name, lanes::route(json!({"op": "call", "name": tool, "args": targs, "cwd": cwd}), lane)?, lane.is_none() || tool == "open", wait).await?;
            let text = reply["text"].as_str().unwrap_or("");
            if reply["ok"].as_bool() != Some(true) {
                eprintln!("{text}");
                std::process::exit(1);
            }
            println!("{text}");
            if let Some(img) = reply["image"].as_str() {
                println!("\n[picture saved: {img}]");
            }
            Ok(())
        }
    }
}

async fn connect(name: &str, spawn: bool) -> Result<(TcpStream, String)> {
    if let Some(st) = read_state(name) {
        if let Ok(s) = TcpStream::connect(("127.0.0.1", st.port)).await {
            return Ok((s, st.token));
        }
        let _ = std::fs::remove_file(state_dir().join(format!("{name}.json")));
    }
    if !spawn {
        bail!("no aib session named {name:?} is running");
    }
    spawn_daemon(name)?;
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while std::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Some(st) = read_state(name) {
            if let Ok(s) = TcpStream::connect(("127.0.0.1", st.port)).await {
                return Ok((s, st.token));
            }
        }
    }
    bail!("the aib background process did not start (see {})", state_dir().join(format!("{name}.log")).display())
}

/// The other computer this command line talks to (`--remote NAME` or `AIB_REMOTE`), if any.
static REMOTE_TARGET: std::sync::OnceLock<remote::Remote> = std::sync::OnceLock::new();

async fn request(name: &str, mut req: Value, spawn: bool, wait: Duration) -> Result<Value> {
    if let Some(r) = REMOTE_TARGET.get() {
        return remote::call(r, name, req, wait).await;
    }
    let (sock, token) = connect(name, spawn).await?;
    req["token"] = json!(token);
    let (rd, mut wr) = sock.into_split();
    wr.write_all(format!("{req}\n").as_bytes()).await?;
    wr.flush().await?;
    let mut lines = BufReader::new(rd).lines();
    let line = tokio::time::timeout(wait, lines.next_line())
        .await
        .map_err(|_| anyhow!("the aib background process did not answer within {} s", wait.as_secs()))??
        .ok_or_else(|| anyhow!("the aib background process closed the connection without an answer"))?;
    Ok(serde_json::from_str(&line)?)
}

/// A child gets every inheritable handle of its parent, not only the ones named for it. If the
/// background process held this command's stdout pipe, whoever reads that pipe (`aib read | head`,
/// an AI's shell tool) would wait for it to close for as long as the browser stays open.
#[cfg(windows)]
fn keep_std_handles_here() {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE (-10, -11, -12)
    for which in [-10i32, -11, -12] {
        // SAFETY: plain Win32 calls on this process's own standard handles; failure is harmless.
        unsafe {
            let h = GetStdHandle(which as u32);
            if !h.is_null() && h as isize != -1 {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

fn spawn_daemon(name: &str) -> Result<()> {
    use std::process::{Command, Stdio};
    let dir = state_dir();
    std::fs::create_dir_all(&dir)?;
    let log = std::fs::File::create(dir.join(format!("{name}.log")))?;
    let mut c = Command::new(std::env::current_exe()?);
    c.args(["daemon", "--session", name]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0000_0008 | 0x0000_0200); // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: outlives this command
        keep_std_handles_here();
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c.spawn()?;
    Ok(())
}

fn session_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(state_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// One line per running session of this computer: "name: running (...)" or "name: busy (...)".
pub(crate) async fn status_lines() -> Vec<String> {
    let mut out = Vec::new();
    for n in session_names() {
        match request(&n, json!({"op": "ping"}), false, Duration::from_secs(5)).await {
            Ok(r) if r["ok"].as_bool() == Some(true) => out.push(format!("{n}: running ({})", r["text"].as_str().unwrap_or(""))),
            // The process is there (it took the connection) but is starting up or busy with a command
            // and may be waiting for the primary page: its file must stay, or the next
            // command could no longer find it (a window that polls `status` would orphan sessions).
            Err(e) if e.to_string().contains("did not answer") => out.push(format!("{n}: busy (starting, or still working on a command)")),
            _ => {
                let _ = std::fs::remove_file(state_dir().join(format!("{n}.json")));
            }
        }
    }
    out
}

async fn status() -> Result<()> {
    let lines = match REMOTE_TARGET.get() {
        Some(r) => {
            let v = remote::call(r, "default", json!({"op": "sessions"}), Duration::from_secs(30)).await?;
            if v["ok"].as_bool() != Some(true) {
                bail!("{}", v["text"].as_str().unwrap_or("the server refused"));
            }
            v["text"].as_str().unwrap_or("").lines().map(str::to_string).collect()
        }
        None => status_lines().await,
    };
    if lines.is_empty() {
        println!("no aib session is running");
    }
    for l in lines {
        println!("{l}");
    }
    Ok(())
}

async fn stop(name: &str, all: bool) -> Result<()> {
    if let Some(r) = REMOTE_TARGET.get() {
        let v = remote::call(r, name, json!({"op": if all { "stop_all" } else { "stop" }}), Duration::from_secs(60)).await?;
        println!("{}", if all { v["text"].as_str().unwrap_or("").to_string() } else { format!("{name}: {}", v["text"].as_str().unwrap_or("stopped")) });
        return Ok(());
    }
    let names: Vec<String> = if all { session_names() } else { vec![name.to_string()] };
    let mut stopped = 0;
    for n in &names {
        if request(n, json!({"op": "stop"}), false, Duration::from_secs(30)).await.is_ok() {
            stopped += 1;
            println!("{n}: stopped");
        }
    }
    if stopped == 0 {
        println!("no aib session is running");
    }
    Ok(())
}

// ---- the background process ----

#[cfg(windows)]
pub(crate) fn lock(path: &Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).share_mode(0).open(path).ok() // exclusive while held
}
#[cfg(not(windows))]
pub(crate) fn lock(path: &Path) -> Option<std::fs::File> {
    let file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

async fn daemon(name: &str) -> Result<()> {
    let dir = state_dir();
    std::fs::create_dir_all(&dir)?;
    // One background process per session name. Two commands may both try to start it: the later
    // one leaves when the first answers. One that finds the previous process still shutting down
    // (`aib stop && aib open`) waits for it to let go.
    let wait_until = std::time::Instant::now() + Duration::from_secs(20);
    let _held = loop {
        if let Some(f) = lock(&dir.join(format!("{name}.lock"))) {
            break f;
        }
        if let Some(st) = read_state(name) {
            if TcpStream::connect(("127.0.0.1", st.port)).await.is_ok() {
                return Ok(());
            }
        }
        if std::time::Instant::now() > wait_until {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    if let Some(st) = read_state(name) {
        if TcpStream::connect(("127.0.0.1", st.port)).await.is_ok() {
            return Ok(());
        }
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let tok = token();
    let state_file = dir.join(format!("{name}.json"));
    std::fs::write(&state_file, json!({"port": port, "token": tok, "pid": std::process::id()}).to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&state_file, std::fs::Permissions::from_mode(0o600));
    }
    let shots = dir.join("shots");
    let idle = Duration::from_secs(std::env::var("AIB_DAEMON_IDLE").ok().and_then(|v| v.parse().ok()).filter(|&s| s > 0).unwrap_or(IDLE_DEFAULT_S));
    use futures_util::{stream::FuturesUnordered, StreamExt};
    let pool = lanes::Pool::new().await;
    let mut jobs = FuturesUnordered::new();
    eprintln!("aib daemon {name}: listening on 127.0.0.1:{port}, closes after {} s without a command", idle.as_secs());

    loop {
        tokio::select! {
            done = jobs.next(), if !jobs.is_empty() => {
                if done == Some(true) { break; }
            }
            socket = listener.accept(), if jobs.len() < 64 => {
                if let Ok((sock, _)) = socket {
                    jobs.push(serve_one(sock, &tok, &pool, &shots, name));
                }
            }
            _ = tokio::time::sleep(idle), if jobs.is_empty() => break,
        }
    }
    // Closing the browser takes a moment: no new command may find this process meanwhile (only
    // our own file goes: a newer process may have taken the name).
    drop(listener);
    forget_state(name, &tok);
    while jobs.next().await.is_some() {}
    pool.close().await;
    Ok(())
}

fn forget_state(name: &str, tok: &str) {
    if read_state(name).is_some_and(|s| s.token == tok) {
        let _ = std::fs::remove_file(state_dir().join(format!("{name}.json")));
    }
}

async fn reply(wr: &mut tokio::net::tcp::OwnedWriteHalf, v: Value) {
    let _ = wr.write_all(format!("{v}\n").as_bytes()).await;
    let _ = wr.flush().await;
}

/// Tools that read or write files relative to the folder the command was given in.
fn uses_cwd(tool: &str) -> bool {
    matches!(tool, "export_test" | "visual_diff" | "media")
}

/// One connection, one request. True when the daemon should stop.
async fn serve_one(sock: TcpStream, tok: &str, pool: &lanes::Pool, shots: &Path, name: &str) -> bool {
    let (rd, mut wr) = sock.into_split();
    let mut lines = BufReader::new(rd).lines();
    let Ok(Ok(Some(line))) = tokio::time::timeout(Duration::from_secs(10), lines.next_line()).await else { return false };
    let Ok(req) = serde_json::from_str::<Value>(&line) else {
        reply(&mut wr, json!({"ok": false, "text": "not a request"})).await;
        return false;
    };
    if req["token"].as_str() != Some(tok) {
        reply(&mut wr, json!({"ok": false, "text": "wrong token"})).await;
        return false;
    }
    let op = req["op"].as_str().unwrap_or("");
    let (lane, action) = if let Some(action) = op.strip_prefix("lane_") {
        let Some(key) = req["lane"].as_str().filter(|key| valid_name(key)) else {
            reply(&mut wr, json!({"ok":false,"text":"invalid lane name"})).await;
            return false;
        };
        if action == "stop" {
            let result = pool.remove(key).await;
            reply(&mut wr, json!({"ok":result.is_ok(),"text":result.err().map(|e| e.to_string()).unwrap_or_else(||format!("lane {key} stopped"))})).await;
            return false;
        }
        if !matches!(action, "call" | "plugin" | "plugin_catalog") {
            reply(&mut wr, json!({"ok":false,"text":"unknown lane operation"})).await;
            return false;
        }
        (Some(key), action)
    } else { (None, op) };
    let _exclusive = if uses_cwd(req["name"].as_str().unwrap_or("")) { Some(pool.directory.write().await) } else { None };
    let _shared = if _exclusive.is_none() { Some(pool.directory.read().await) } else { None };
    let slot = match pool.slot(lane, action == "call" && req["name"] == "open").await {
        Ok(slot) => slot,
        Err(e) => {
            reply(&mut wr, json!({"ok":false,"text":e.to_string()})).await;
            return false;
        }
    };
    let mut runner = slot.lock().await;
    let _permit = pool.permits.acquire().await.unwrap();
    let scope = lane.map(|key| format!("{name}@{key}")).unwrap_or_else(||name.to_owned());
    match action {
        "plugin" | "plugin_catalog" => {
            let mut scoped = req.clone();
            scoped["op"] = json!(action);
            let response = match runner.selection_plugin(&scope, &scoped).await {
                Ok(result) => json!({"ok":true,"result":result}),
                Err(e) => json!({"ok":false,"text":format!("{e:#}")}),
            };
            reply(&mut wr, response).await;
            false
        }
        "ping" => {
            reply(&mut wr, json!({"ok": true, "text": format!("pid {}{}{}{}", std::process::id(), if crate::dev::enabled() { ", development mode" } else { "" }, runner.status_text(), pool.status())})).await;
            false
        }
        "stop" => {
            // before the answer: a command that follows right away must not find this process
            forget_state(name, tok);
            reply(&mut wr, json!({"ok": true, "text": "stopped"})).await;
            true
        }
        "call" => {
            let tool = req["name"].as_str().unwrap_or("");
            if !TOOLS.contains(&tool) {
                reply(&mut wr, json!({"ok": false, "text": format!("{tool:?} is not a command of the command line")})).await;
                return false;
            }
            if (DEV_TOOLS.contains(&tool) || uses_target(&req["args"])) && !crate::dev::enabled() {
                reply(
                    &mut wr,
                    json!({"ok": false, "text": format!(
                        "development mode is off in this session's background process (it was started without AIB_DEV=1), so {} is not available. \
Run `aib stop`, then repeat the command with AIB_DEV=1 set.",
                        if DEV_TOOLS.contains(&tool) { format!("`{}`", tool.replace('_', "-")) } else { "naming an element by what it is (--testid, --css, --text, --role)".into() }
                    )}),
                )
                .await;
                return false;
            }
            // files go where the command was typed, not where the background process started
            let before = if uses_cwd(tool) { req["cwd"].as_str().map(|c| (std::env::current_dir().ok(), std::env::set_current_dir(c))) } else { None };
            if let Some((_, Err(e))) = &before {
                reply(&mut wr, json!({"ok": false, "text": format!("cannot work in the folder the command was given in: {e}")})).await;
                return false;
            }
            let mut o = runner.run(tool, &req["args"]).await;
            if let Some(key) = lane { o.tag_lane(key); }
            if let Some((Some(old), _)) = before {
                let _ = std::env::set_current_dir(old);
            }
            let image = o.picture.as_deref().and_then(|img| save_picture(shots, &scope, img));
            // Named jobs can be released immediately on acknowledgement. Finish
            // their evidence before replying, preserving legacy latency elsewhere.
            if lane.is_some() { runner.after(&o).await; }
            reply(&mut wr, json!({"ok": o.ok, "text": o.text, "image": image})).await;
            if lane.is_none() { runner.after(&o).await; }
            false
        }
        other => {
            reply(&mut wr, json!({"ok": false, "text": format!("unknown request {other:?}")})).await;
            false
        }
    }
}

/// Keep a picture as a file (the command line cannot carry one), and drop the old ones.
fn save_picture(dir: &Path, name: &str, img: &[u8]) -> Option<String> {
    std::fs::create_dir_all(dir).ok()?;
    let day = Duration::from_secs(24 * 3600);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > day) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let path = dir.join(format!("{name}-{ms}.jpg"));
    std::fs::write(&path, img).ok()?;
    Some(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_options_may_come_first() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(hoist_global_options(v(&["--session", "x", "console", "--new"])), v(&["console", "--new", "--session", "x"]));
        assert_eq!(hoist_global_options(v(&["--session", "x", "--budget", "900", "read"])), v(&["read", "--session", "x", "--budget", "900"]));
        assert_eq!(hoist_global_options(v(&["open", "http://a", "--session", "x"])), v(&["open", "http://a", "--session", "x"]));
        // not a page command: left alone
        assert_eq!(hoist_global_options(v(&["--session", "x", "http://a"])), v(&["--session", "x", "http://a"]));
    }

    #[test]
    fn session_names() {
        assert!(valid_name("work-1") && valid_name("a.b_c") && !valid_name("a/b") && !valid_name("") && !valid_name(&"x".repeat(41)));
    }
}
