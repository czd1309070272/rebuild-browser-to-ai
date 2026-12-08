//! The command-line front end: `aib open <url>`, `aib click 12`, `aib find price` ...
//!
//! Each command is sent to a background process (`aib daemon`) that keeps one browser session
//! alive between commands, so element ids and page state carry over exactly as they do over MCP,
//! and the replies are the same text. The daemon starts by itself on the first command, listens on
//! 127.0.0.1 only (a random port and token kept in a file of the user's own profile folder), and
//! exits after `AIB_DAEMON_IDLE` seconds without a command (default 1800), closing its browser.
//! `--session NAME` (or `AIB_SESSION`) picks another session with its own browser and tabs.

use crate::mcp::Runner;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const COMMANDS: &[&str] = &[
    "open", "read", "find", "outline", "expand", "click", "click-at", "type", "select", "fill", "upload", "scroll", "tab", "handoff",
    "resume", "screenshot", "status", "stop", "daemon", "help",
];
/// What a command line may ask the daemon for (the development tools are not part of the CLI).
const TOOLS: &[&str] = &[
    "open", "read", "find", "outline", "expand", "click", "click_at", "type", "select", "fill", "upload", "scroll", "tab", "handoff",
    "resume", "screenshot",
];
const IDLE_DEFAULT_S: u64 = 1800;
const REPLY_WAIT: Duration = Duration::from_secs(130); // a tool call is capped at 90 s on the daemon side

pub fn is_command(a: &str) -> bool {
    COMMANDS.contains(&a)
}

const HELP: &str = "aib: an AI-only browser. Commands (each prints the page as text; ids like [12 ...] are used by click/type/select):

  aib open <url>                  open a page
  aib read [--page N] [--section N]
  aib find <text>                 only the lines of the page that contain it
  aib outline                     the page's headings, numbered
  aib expand <region>             show a collapsed region
  aib click <id>
  aib type <id> <text> [--submit] replace a field's value (`-` as text reads stdin)
  aib select <id> <option>
  aib fill <id>=<text> ...        several fields at once; <id>:=<json> for true/false/lists (5:=true)
  aib upload <id> <file> ...
  aib scroll [down|up|top|bottom] [screens]
  aib tab list | switch <n> | close <n>
  aib handoff | resume            give the page to the user (login, verification), take it back
  aib screenshot [id] [--grid] [--no-marks]   saved as a file, its path is printed (needs AIB_VISION=1)
  aib click-at <x> <y> [--id N]   click a point (needs AIB_VISION=1)
  aib status | aib stop [--all]   running sessions; close a session's browser

Options: --session NAME (or AIB_SESSION; each session has its own browser), --budget N (characters per page of output).
The browser stays open between commands and closes after 30 minutes without one (AIB_DAEMON_IDLE=<seconds>).
Also: aib <url> [--json] (one-shot), aib mcp (MCP server), aib login [url], aib clear [site] [--yes].
";

fn state_dir() -> PathBuf {
    let root = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local").join("share"));
    root.join("aib").join("daemon")
}

fn valid_name(n: &str) -> bool {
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

fn token() -> String {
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

// ---- command line -> tool call ----

#[derive(Default, Debug)]
struct Parsed {
    pos: Vec<String>,
    val: HashMap<String, String>,
    on: HashSet<String>,
}

fn parse(args: &[String]) -> Result<Parsed> {
    let mut p = Parsed::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        // "-" is stdin and "-3" a number: both are values, not options
        let option = a.starts_with("--") && a.len() > 2;
        if !option {
            p.pos.push(a.clone());
            continue;
        }
        let key = a.trim_start_matches('-').to_string();
        match key.as_str() {
            "session" | "budget" | "page" | "section" | "id" => {
                let v = it.next().ok_or_else(|| anyhow!("--{key} needs a value"))?;
                p.val.insert(key, v.clone());
            }
            "submit" | "grid" | "no-marks" | "all" | "yes" => {
                p.on.insert(key);
            }
            _ => bail!("unknown option --{key} (aib help lists the commands and options)"),
        }
    }
    Ok(p)
}

fn number(p: &Parsed, at: usize, what: &str, usage: &str) -> Result<u64> {
    let s = p.pos.get(at).ok_or_else(|| anyhow!("missing {what}. usage: {usage}"))?;
    s.parse().map_err(|_| anyhow!("{what} must be a number, got {s:?}. usage: {usage}"))
}

fn flag_number(p: &Parsed, k: &str) -> Result<Option<u64>> {
    p.val.get(k).map(|v| v.parse().map_err(|_| anyhow!("--{k} must be a number, got {v:?}"))).transpose()
}

/// `5=hello` is the text "hello"; `5:=true` or `5:=["a","b"]` is that JSON.
fn field(s: &str) -> Result<Value> {
    let (id, value) = match s.find(":=") {
        Some(i) if s.find('=') == Some(i + 1) => {
            let raw = &s[i + 2..];
            (&s[..i], serde_json::from_str(raw).map_err(|e| anyhow!("{s:?}: the part after := is not JSON ({e})"))?)
        }
        _ => {
            let (id, v) = s.split_once('=').ok_or_else(|| anyhow!("{s:?}: write <id>=<text> or <id>:=<json>"))?;
            (id, Value::String(v.to_string()))
        }
    };
    let id: u64 = id.trim().parse().map_err(|_| anyhow!("{s:?}: the id before = must be a number"))?;
    Ok(json!({"id": id, "value": value}))
}

/// The tool and arguments a command stands for.
fn build(cmd: &str, p: &Parsed) -> Result<(&'static str, Value)> {
    let mut args = json!({});
    let tool = match cmd {
        "open" => {
            let url = p.pos.first().ok_or_else(|| anyhow!("missing url. usage: aib open <url>"))?;
            args["url"] = json!(url);
            "open"
        }
        "read" => {
            if let Some(n) = flag_number(p, "page")? {
                args["page"] = json!(n);
            }
            if let Some(n) = flag_number(p, "section")? {
                args["section"] = json!(n);
            }
            "read"
        }
        "find" => {
            if p.pos.is_empty() {
                bail!("missing text. usage: aib find <text>");
            }
            args["query"] = json!(p.pos.join(" "));
            "find"
        }
        "outline" | "handoff" | "resume" => match cmd {
            "outline" => "outline",
            "handoff" => "handoff",
            _ => "resume",
        },
        "expand" => {
            args["region"] = json!(number(p, 0, "region", "aib expand <region>")?);
            if let Some(n) = flag_number(p, "page")? {
                args["page"] = json!(n);
            }
            "expand"
        }
        "click" => {
            args["id"] = json!(number(p, 0, "id", "aib click <id>")?);
            "click"
        }
        "click-at" => {
            let num = |at: usize, what: &str| -> Result<f64> {
                let s = p.pos.get(at).ok_or_else(|| anyhow!("missing {what}. usage: aib click-at <x> <y> [--id N]"))?;
                s.parse().map_err(|_| anyhow!("{what} must be a number, got {s:?}"))
            };
            args["x"] = json!(num(0, "x")?);
            args["y"] = json!(num(1, "y")?);
            if let Some(n) = flag_number(p, "id")? {
                args["id"] = json!(n);
            }
            "click_at"
        }
        "type" => {
            args["id"] = json!(number(p, 0, "id", "aib type <id> <text> [--submit]")?);
            let text = p.pos.get(1).ok_or_else(|| anyhow!("missing text. usage: aib type <id> <text> [--submit]"))?;
            args["text"] = if text == "-" {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                json!(s.strip_suffix('\n').map(|t| t.strip_suffix('\r').unwrap_or(t)).unwrap_or(&s))
            } else {
                json!(text)
            };
            if p.on.contains("submit") {
                args["submit"] = json!(true);
            }
            "type"
        }
        "select" => {
            args["id"] = json!(number(p, 0, "id", "aib select <id> <option>")?);
            args["value"] = json!(p.pos.get(1).ok_or_else(|| anyhow!("missing option. usage: aib select <id> <option>"))?);
            "select"
        }
        "fill" => {
            if p.pos.is_empty() {
                bail!("missing fields. usage: aib fill <id>=<text> ... (<id>:=<json> for true/false/lists)");
            }
            args["fields"] = Value::Array(p.pos.iter().map(|s| field(s)).collect::<Result<_>>()?);
            "fill"
        }
        "upload" => {
            args["id"] = json!(number(p, 0, "id", "aib upload <id> <file> ...")?);
            if p.pos.len() < 2 {
                bail!("missing file. usage: aib upload <id> <file> ...");
            }
            // the daemon runs elsewhere: paths must not depend on this folder
            let paths: Result<Vec<String>> = p.pos[1..]
                .iter()
                .map(|f| Ok(std::path::absolute(f).map_err(|e| anyhow!("{f}: {e}"))?.to_string_lossy().into_owned()))
                .collect();
            args["paths"] = json!(paths?);
            "upload"
        }
        "scroll" => {
            let (mut dir, mut amount) = (None, None);
            for a in &p.pos {
                if matches!(a.as_str(), "down" | "up" | "top" | "bottom") {
                    dir = Some(a.clone());
                } else if let Ok(n) = a.parse::<f64>() {
                    amount = Some(n);
                } else {
                    bail!("usage: aib scroll [down|up|top|bottom] [screens]");
                }
            }
            if let Some(d) = dir {
                args["direction"] = json!(d);
            }
            if let Some(a) = amount {
                args["amount"] = json!(a);
            }
            "scroll"
        }
        "tab" => {
            let action = p.pos.first().map(String::as_str).unwrap_or("");
            if !matches!(action, "list" | "switch" | "close") {
                bail!("usage: aib tab list | switch <n> | close <n>");
            }
            args["action"] = json!(action);
            if action != "list" {
                args["index"] = json!(number(p, 1, "tab number", "aib tab switch <n>")?);
            }
            "tab"
        }
        "screenshot" => {
            if let Some(id) = p.pos.first() {
                args["id"] = json!(id.parse::<u64>().map_err(|_| anyhow!("usage: aib screenshot [id] [--grid] [--no-marks]"))?);
            }
            if p.on.contains("grid") {
                args["grid"] = json!(true);
            }
            if p.on.contains("no-marks") {
                args["marks"] = json!(false);
            }
            "screenshot"
        }
        other => bail!("{other} is not a page command"),
    };
    if let Some(n) = flag_number(p, "budget")? {
        args["budget"] = json!(n);
    }
    Ok((tool, args))
}

// ---- client ----

pub async fn run(args: Vec<String>) -> Result<()> {
    let cmd = args[0].as_str();
    let p = parse(&args[1..])?;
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
        "status" => status().await,
        "stop" => stop(&name, p.on.contains("all")).await,
        _ => {
            let (tool, targs) = build(cmd, &p)?;
            let reply = request(&name, json!({"op": "call", "name": tool, "args": targs}), true, REPLY_WAIT).await?;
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

async fn request(name: &str, mut req: Value, spawn: bool, wait: Duration) -> Result<Value> {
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

async fn status() -> Result<()> {
    let mut any = false;
    let mut names: Vec<String> = std::fs::read_dir(state_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_owned))
        .collect();
    names.sort();
    for n in names {
        match request(&n, json!({"op": "ping"}), false, Duration::from_secs(5)).await {
            Ok(r) if r["ok"].as_bool() == Some(true) => {
                any = true;
                println!("{n}: running ({})", r["text"].as_str().unwrap_or(""));
            }
            _ => {
                let _ = std::fs::remove_file(state_dir().join(format!("{n}.json")));
            }
        }
    }
    if !any {
        println!("no aib session is running");
    }
    Ok(())
}

async fn stop(name: &str, all: bool) -> Result<()> {
    let names: Vec<String> = if all {
        std::fs::read_dir(state_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_owned))
            .collect()
    } else {
        vec![name.to_string()]
    };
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
fn lock(path: &Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).share_mode(0).open(path).ok() // exclusive while held
}
#[cfg(not(windows))]
fn lock(path: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create(true).open(path).ok()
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
    let mut runner = Runner::new().await;
    eprintln!("aib daemon {name}: listening on 127.0.0.1:{port}, closes after {} s without a command", idle.as_secs());

    loop {
        let sock = match tokio::time::timeout(idle, listener.accept()).await {
            Ok(Ok((s, _))) => s,
            Ok(Err(_)) => continue,
            Err(_) => break,
        };
        if serve_one(sock, &tok, &mut runner, &shots, name).await {
            break;
        }
    }
    // Closing the browser takes a moment: no new command may find this process meanwhile (only
    // our own file goes: a newer process may have taken the name).
    drop(listener);
    forget_state(name, &tok);
    runner.close().await;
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

/// One connection, one request. True when the daemon should stop.
async fn serve_one(sock: TcpStream, tok: &str, runner: &mut Runner, shots: &Path, name: &str) -> bool {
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
    match req["op"].as_str().unwrap_or("") {
        "ping" => {
            reply(&mut wr, json!({"ok": true, "text": format!("pid {}", std::process::id())})).await;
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
            let o = runner.run(tool, &req["args"]).await;
            let image = o.picture.as_deref().and_then(|img| save_picture(shots, name, img));
            reply(&mut wr, json!({"ok": o.ok, "text": o.text, "image": image})).await;
            runner.after(&o).await;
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

    fn p(a: &[&str]) -> Parsed {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn commands_become_tool_calls() {
        assert_eq!(build("click", &p(&["7"])).unwrap(), ("click", json!({"id": 7})));
        assert_eq!(build("open", &p(&["https://x.test/", "--budget", "3000"])).unwrap(), ("open", json!({"url": "https://x.test/", "budget": 3000})));
        assert_eq!(build("type", &p(&["4", "hello world", "--submit"])).unwrap(), ("type", json!({"id": 4, "text": "hello world", "submit": true})));
        assert_eq!(build("find", &p(&["total", "price"])).unwrap(), ("find", json!({"query": "total price"})));
        assert_eq!(build("scroll", &p(&["up", "0.5"])).unwrap(), ("scroll", json!({"direction": "up", "amount": 0.5})));
        assert_eq!(build("click-at", &p(&["10", "-5", "--id", "3"])).unwrap(), ("click_at", json!({"x": 10.0, "y": -5.0, "id": 3})));
        assert_eq!(build("tab", &p(&["switch", "2"])).unwrap(), ("tab", json!({"action": "switch", "index": 2})));
    }

    #[test]
    fn fill_takes_text_and_json() {
        let (_, a) = build("fill", &p(&["3=a=b", "5:=true", "6:=[\"x\",\"y\"]"])).unwrap();
        assert_eq!(a, json!({"fields": [{"id": 3, "value": "a=b"}, {"id": 5, "value": true}, {"id": 6, "value": ["x", "y"]}]}));
        assert!(build("fill", &p(&["x=1"])).is_err());
        assert!(build("fill", &p(&["5:=nope"])).is_err());
    }

    #[test]
    fn bad_input_is_an_error_not_a_guess() {
        assert!(build("click", &p(&[])).is_err());
        assert!(build("click", &p(&["abc"])).is_err());
        assert!(build("tab", &p(&["nope"])).is_err());
        assert!(parse(&["--nope".to_string()]).is_err());
        assert!(valid_name("work-1") && !valid_name("a/b") && !valid_name(""));
    }

    #[test]
    fn every_command_builds_into_an_allowed_tool() {
        // a typo in either list would only show at run time
        for (cmd, a) in [("open", vec!["u"]), ("read", vec![]), ("find", vec!["x"]), ("outline", vec![]), ("expand", vec!["1"]), ("click", vec!["1"]),
            ("click-at", vec!["1", "2"]), ("type", vec!["1", "t"]), ("select", vec!["1", "o"]), ("fill", vec!["1=a"]), ("upload", vec!["1", "f"]),
            ("scroll", vec![]), ("tab", vec!["list"]), ("handoff", vec![]), ("resume", vec![]), ("screenshot", vec![])]
        {
            let (tool, _) = build(cmd, &p(&a)).unwrap();
            assert!(TOOLS.contains(&tool), "{cmd} builds {tool}, which the daemon would refuse");
            assert!(is_command(cmd));
        }
    }
}
