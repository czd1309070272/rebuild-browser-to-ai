//! Minimal MCP server over stdio (newline-delimited JSON-RPC). Logs go to stderr only.
//!
//! The work of one tool call lives in `Runner`, which the CLI's background process (`aib daemon`)
//! uses too: both front ends get the same page text, diffs, ids and recovery behaviour.

use crate::cdp::Mode;
use crate::session::Session;
use anyhow::{Context, Result, anyhow, bail};

use serde_json::{Value, json};

use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

mod dev;
mod flow;
mod register;
mod render;
mod shot;
mod steps;
mod tools;

use render::*;
use tools::*;

const CALL_CAP: std::time::Duration = std::time::Duration::from_secs(90); // longest a single tool call may take

/// What one tool call produced.
pub struct Outcome {
    pub ok: bool,
    pub text: String,
    /// a JPEG, for the tools that return a picture
    pub picture: Option<Vec<u8>>,
    pub ms: u128,
    info: (String, Value, bool, u128), // for the evidence trail
}

/// The browser session and the side channels around it (the evidence trail).
pub struct Runner {
    session: Option<Session>,
    evidence: Option<crate::evidence::Evidence>,
    /// recording now (the folder is kept while it is switched off)
    evidence_on: bool,
    /// where the browser was after the last step that changed the page: what a new browser needs
    checkpoint: Option<crate::session::Checkpoint>,
    /// the browser froze or died: the next call starts a new one there
    recover: Option<crate::session::Checkpoint>,
}

/// Tools that act on what an element id names, or on the focus: after a restart the ids are new,
/// so they are not carried out on a guess.
fn needs_old_ids(name: &str, args: &Value) -> bool {
    matches!(name, "click" | "click_at" | "type" | "press" | "select" | "fill" | "upload" | "expand")
        || (matches!(name, "scroll" | "remember") && args["id"].is_u64())
}

impl Runner {
    pub(crate) async fn qr_origin(&self) -> Result<String> {
        self.session.as_ref().context("open a login page first")?.plugin_origin().await
    }

    pub(crate) async fn image_bytes(&mut self, tool: &str, args: &Value) -> Result<Vec<u8>> {
        match tool {
            "screenshot" => {
                let outcome = self.run(tool, args).await;
                if !outcome.ok {
                    bail!("{}", outcome.text);
                }
                let picture = outcome.picture.context("screenshot returned no image")?;
                if picture.len() > 2 * 1024 * 1024 {
                    bail!("screenshot exceeds the 2 MiB pipe limit");
                }
                Ok(picture)
            }
            "media" => {
                if args["kind"] != "image" || !args["save_to"].is_null() || !args["pick"].is_null() {
                    bail!("use --kind image --contains <exact label> with --image-stdout");
                }
                let label = args["contains"].as_str().map(str::trim).filter(|s| !s.is_empty()).context("an exact image label is required")?;
                let session = self.session.as_ref().context("open the target page first")?;
                session.check_domain().await?;
                let image = tokio::time::timeout(Duration::from_secs(20), session.visible_image_bytes(label)).await.context("image read timed out")??;
                session.check_domain().await?;
                Ok(image)
            }
            _ => bail!("this command does not support image output"),
        }
    }

    pub(crate) async fn selection_plugin(&self, name: &str, req: &Value) -> Result<Value> {
        let session = self.session.as_ref().ok_or_else(|| anyhow!("open the target page first"))?;
        if req["op"] == "plugin_catalog" {
            return crate::plugin::site::catalog(&session.plugin_origin().await?);
        }
        crate::plugin::run::execute(session, name, req).await
    }

    pub async fn new() -> Self {
        let evidence = crate::evidence::Evidence::start();
        if let Some(e) = &evidence {
            eprintln!("aib: evidence (screenshot + log per action, not shown to the AI): {}", e.dir().display());
        }
        let evidence_on = evidence.is_some();
        Self { session: None, evidence, evidence_on, checkpoint: None, recover: None }
    }

    /// What `aib status` and the launcher show about this process, after the pid: the evidence
    /// trail, the picture view.
    pub fn status_text(&self) -> String {
        let mut s = String::new();
        if let Some(p) = self.session.as_ref().and_then(|s| s.last.as_ref()) {
            if !p.url.is_empty() && !p.url.contains(", ") {
                s.push_str(&format!(", at {}", p.url));
            }
        }
        s.push_str(if self.evidence_on { ", evidence on" } else { ", evidence off" });
        if crate::vision::enabled() {
            s.push_str(", pictures on");
        }
        s
    }

    fn quick(name: &str, args: &Value, ok: bool, text: String) -> Outcome {
        Outcome { ok, text, picture: None, ms: 0, info: (name.to_string(), args.clone(), ok, 0) }
    }

    /// The `evidence` tool: switch the trail on or off while running, or say where it is.
    fn evidence_tool(&mut self, args: &Value) -> Outcome {
        let mode = args["mode"].as_str().unwrap_or("status");
        match mode {
            "on" => {
                if self.evidence.is_none() {
                    self.evidence = crate::evidence::Evidence::start_now();
                }
                self.evidence_on = self.evidence.is_some();
            }
            "off" => self.evidence_on = false,
            "status" => {}
            other => return Self::quick("evidence", args, false, format!("evidence: mode must be on, off or status, got {other:?}")),
        }
        let text = match (&self.evidence, self.evidence_on) {
            (Some(e), true) => format!("evidence trail is on: a screenshot and a log line for every step that changes the page, in {} ({} so far). They stay on the user's computer; you do not receive them.", e.dir().display(), e.count()),
            (Some(e), false) => format!("evidence trail is off ({} steps were recorded in {}). `evidence on` starts it again.", e.count(), e.dir().display()),
            (None, _) => "evidence trail is off (nothing recorded). `evidence on` starts it.".to_string(),
        };
        Self::quick("evidence", args, true, text)
    }

    /// One tool call, start to finish.
    pub async fn run(&mut self, name: &str, args: &Value) -> Outcome {
        if name == "evidence" {
            return self.evidence_tool(args);
        }
        // A browser that froze or died is replaced by one on the same page (cookies, typed values).
        // A call that names an element by id is answered with the new page instead: the ids are new.
        let mut front_note: Option<String> = None;
        let (mut name, mut args) = (name, args);
        let read_args = json!({});
        if name == "open" {
            self.recover = None; // an address given on purpose replaces the page that was lost
        } else if self.session.is_none() {
            if let Some(cp) = self.recover.take() {
                match tokio::time::timeout(Duration::from_secs(60), Session::recover(cp)).await {
                    Ok(Ok((s, note))) => {
                        self.session = Some(s);
                        if needs_old_ids(name, args) {
                            front_note = Some(format!("{note}. Your {name} was NOT carried out: its element ids belong to the old page. Pick from this page"));
                            (name, args) = ("read", &read_args);
                        } else {
                            front_note = Some(note);
                        }
                    }
                    _ => front_note = Some("the browser froze and could not be restarted on the same page; open the page again".into()),
                }
            }
        }
        let name = name;
        let args = args;
        let t = Instant::now();
        // no tool call may leave the AI waiting for ever, whatever the page does
        // (a batch keeps each of its steps to CALL_CAP itself, and the whole to its own limit)
        let cap = if name == "steps" { steps::STEPS_CAP + Duration::from_secs(15) } else { CALL_CAP };
        let res = match tokio::time::timeout(cap, call(&mut self.session, name, args)).await {
            Ok(r) => r,
            Err(_) => Err(anyhow!(
                "{name} did not finish within {} s and was abandoned (the page may be frozen, blocked by a dialog, or never finishing loading). Call read to see what is on screen, or open the page again.",
                cap.as_secs()
            )),
        };
        let ms = t.elapsed().as_millis();
        let (mut ok, mut text) = match &res {
            Ok(t) => (true, t.clone()),
            Err(e) => (false, e.to_string()),
        };
        // a frozen page cannot be revived: close that browser so the next call starts clean
        // (logins live in the profile and survive)
        if self.session.as_ref().is_some_and(|s| s.stalled()) {
            if let Some(s) = self.session.take() {
                let _ = tokio::time::timeout(Duration::from_secs(10), s.close()).await;
            }
            // the page as it was before this call: the next call opens a new browser there
            self.recover = self.checkpoint.take();
            text.push_str(if self.recover.is_some() {
                "\n(The page stopped responding, so the browser was closed. The next call starts a new one on the same page with its cookies and typed values; this call's action may not have happened.)"
            } else {
                "\n(The page stopped responding, so the browser was restarted. Open the page again.)"
            });
        }
        if let Some(n) = front_note {
            text = format!("({n})\n{text}");
        }
        // a picture goes out with its context; a failed one says why
        let mut picture: Option<Vec<u8>> = None;
        if ok && name == "screenshot" {
            if let Some(s) = self.session.as_ref() {
                match shot::take(s, args).await {
                    Ok((img, t)) => {
                        picture = Some(img);
                        text = t;
                    }
                    Err(e) => {
                        ok = false;
                        text = e;
                    }
                }
            }
        }
        if ok && name == "click_at" {
            if let Some((img, head)) = match self.session.as_ref() {
                Some(s) => shot::landing(s).await,
                None => None,
            } {
                picture = Some(img);
                text = format!("{head}\n\n{text}");
            }
        }
        Outcome { ok, text, picture, ms, info: (name.to_string(), args.clone(), ok, ms) }
    }

    /// After the reply went out (so the AI never waits on it): the evidence trail.
    pub async fn after(&mut self, o: &Outcome) {
        let (tool, targs, ok, ms) = &o.info;
        // where the page stands now, for a restart if it freezes (not after a call that failed)
        if *ok && (crate::evidence::Evidence::wants(tool) || self.checkpoint.is_none()) {
            if let Some(s) = self.session.as_ref() {
                if let Some(cp) = s.checkpoint().await {
                    self.checkpoint = Some(cp);
                }
            }
        }
        if let Some(ev) = self.evidence.as_mut().filter(|_| self.evidence_on) {
            if crate::evidence::Evidence::wants(tool) {
                if let Some(s) = self.session.as_ref() {
                    let shot = s.screenshot().await.map(|(img, _)| img);
                    let url = s.last.as_ref().map(|p| p.url.as_str()).unwrap_or("");
                    ev.record(tool, targs, *ok, *ms, url, shot.as_deref());
                }
            }
        }
    }

    pub async fn close(&mut self) {
        if let Some(s) = self.session.take() {
            s.close().await;
        }
    }
}

/// With `remote`, the tools run in the browsers of that other computer (its `aib serve`) instead of
/// a browser of this one; the tool list and the replies are the same.
pub async fn serve(remote: Option<crate::cli::remote::Remote>) -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    let mut runner = if remote.is_none() { Some(Runner::new().await) } else { None };
    // A side door so this session shows up next to CLI ones in `aib status` / the launcher, and
    // can be stopped from there too. Only for a local session: a `--remote` one already shows up
    // through that other computer's own server.
    let reg = if runner.is_some() { register::start().await } else { None };

    loop {
        let line = tokio::select! {
            l = lines.next_line() => l?,
            conn = accept(&reg) => {
                if let (Ok(sock), Some(r)) = (conn, &reg) {
                    r.handle(sock, &mut runner).await;
                }
                continue;
            }
        };
        let Some(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let method = req["method"].as_str().unwrap_or("");
        let Some(id) = req.get("id").cloned() else { continue }; // notification: no reply
        let mut done: Option<Outcome> = None;

        let reply = match method {
            "initialize" => Ok(json!({
                "protocolVersion": req["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "aib", "version": env!("CARGO_PKG_VERSION")}
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("").to_string();
                let args = req["params"]["arguments"].clone();
                let o = match (runner.as_mut(), remote.as_ref()) {
                    (Some(r), _) => r.run(&name, &args).await,
                    (None, Some(rem)) => forward(rem, &name, &args).await,
                    (None, None) => Runner::quick(&name, &args, false, "no browser".into()),
                };
                let res = if let Some(img) = &o.picture {
                    use base64::Engine;
                    let data = base64::engine::general_purpose::STANDARD.encode(img);
                    json!({"content": [
                        {"type": "image", "data": data, "mimeType": "image/jpeg"},
                        {"type": "text", "text": o.text}
                    ]})
                } else if o.ok {
                    json!({"content": [{"type": "text", "text": format!("{}\n\n({} ms)", o.text, o.ms)}]})
                } else {
                    json!({"isError": true, "content": [{"type": "text", "text": o.text}]})
                };
                done = Some(o);
                Ok(res)
            }
            _ => Err(json!({"code": -32601, "message": format!("method not found: {method}")})),
        };
        let msg = match reply {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };
        out.write_all(format!("{msg}\n").as_bytes()).await?;
        out.flush().await?;

        if let (Some(o), Some(r)) = (&done, runner.as_mut()) {
            r.after(o).await;
        }
    }

    if let Some(r) = reg {
        r.forget();
    }
    if let Some(mut r) = runner {
        r.close().await;
    }
    Ok(())
}

/// The registration's listener, or a future that never resolves when there is none (so `select!`
/// just never picks this branch instead of needing a guard on it).
async fn accept(reg: &Option<register::Registration>) -> std::io::Result<TcpStream> {
    match reg {
        Some(r) => r.accept().await,
        None => std::future::pending().await,
    }
}

/// One tool call on another computer.
async fn forward(rem: &crate::cli::remote::Remote, name: &str, args: &Value) -> Outcome {
    let session = std::env::var("AIB_SESSION").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "default".into());
    let t = Instant::now();
    let wait = if name == "steps" { Duration::from_secs(200) } else { Duration::from_secs(130) };
    let mut o = match crate::cli::remote::call(rem, &session, json!({"op": "call", "name": name, "args": args}), wait).await {
        Ok(v) => Runner::quick(name, args, v["ok"].as_bool() == Some(true), v["text"].as_str().unwrap_or("").to_string()),
        Err(e) => Runner::quick(name, args, false, e.to_string()),
    };
    o.ms = t.elapsed().as_millis();
    o
}

/// How long a verification page gets to let a real browser through by itself.
const CHALLENGE_WAIT_S: u64 = 12;

/// An address typed without its scheme ("127.0.0.1:8765/a.html", "example.com/x") gets one: http
/// for this machine and bare IP addresses, https for everything else. Anything that already has a
/// scheme (or is a file path of the machine) is left as it is.
pub(crate) fn normalize_url(raw: &str) -> String {
    let u = raw.trim();
    let lower = u.to_ascii_lowercase();
    let schemes = ["about:", "data:", "file:", "chrome:", "blob:", "javascript:", "mailto:", "view-source:"];
    let b = u.as_bytes();
    let drive_path = b.len() > 2 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') && b[0].is_ascii_alphabetic();
    if u.is_empty() || u.contains("://") || drive_path || schemes.iter().any(|s| lower.starts_with(s)) {
        return u.to_string();
    }
    let authority = u.split(['/', '?', '#']).next().unwrap_or("");
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h,
        _ => authority,
    };
    let local = host.eq_ignore_ascii_case("localhost") || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok();
    format!("{}://{u}", if local { "http" } else { "https" })
}

/// The same page apart from the query and the #fragment (a filter, a dialog opened through the address).
fn same_path(a: &str, b: &str) -> bool {
    let cut = |u: &str| u.split(['?', '#']).next().unwrap_or("").to_string();
    cut(a) == cut(b)
}

fn region_hash(lines: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.hash(&mut h);
    h.finish()
}

fn string_arg(args: &Value, k: &str) -> Result<String> {
    args[k].as_str().map(str::to_owned).ok_or_else(|| anyhow!("missing string `{k}`"))
}

fn returns_action_page(name: &str) -> bool {
    matches!(name, "click" | "click_at" | "type" | "press" | "select" | "fill" | "upload")
}

async fn call(session: &mut Option<Session>, name: &str, args: &Value) -> Result<String> {
    if name == "steps" {
        return steps::run(session, args).await;
    }
    call_one(session, name, args).await
}

/// One tool call (`steps` runs several of these). In dev mode a call that worked is also written
/// down as test code (see `export_test`); the locator of the element is worked out first, because
/// the page changes under the action.
async fn call_one(session: &mut Option<Session>, name: &str, args: &Value) -> Result<String> {
    if name == "open" {
        crate::cdp::access::check(&normalize_url(&string_arg(args, "url")?))?;
    } else if name == "tab" && matches!(args["action"].as_str(), Some("switch" | "close")) {
        // Allow recovery from a blocked popup without reading its page.
        crate::cdp::access::policy()?;
    } else if let Some(s) = session.as_ref() {
        s.check_domain().await?;
    }
    let out = call_recorded(session, name, args).await?;
    if let Some(s) = session.as_ref() {
        s.check_domain().await?;
    }
    Ok(out)
}

async fn call_recorded(session: &mut Option<Session>, name: &str, args: &Value) -> Result<String> {
    if !crate::dev::enabled() || !flow::wants(name) {
        return call_inner(session, name, args).await;
    }
    let pre = match session.as_mut() {
        Some(s) => flow::pre(s, name, args).await,
        None => Default::default(),
    };
    let out = call_inner(session, name, args).await?;
    flow::record(name, args, &out, &pre);
    Ok(out)
}

async fn call_inner(session: &mut Option<Session>, name: &str, args: &Value) -> Result<String> {
    // an address without a scheme is completed (the browser would refuse it with a raw error)
    let completed: Value;
    let args = match (name, args["url"].as_str()) {
        ("open", Some(raw)) if normalize_url(raw) != raw => {
            completed = {
                let mut a = args.clone();
                a["url"] = json!(normalize_url(raw));
                a
            };
            &completed
        }
        _ => args,
    };
    let mut temp_note: Option<&str> = None;
    if session.is_none() {
        let mode = if std::env::var("AIB_HEADED").is_ok_and(|v| v == "1") { Mode::Visible } else { Mode::Headless };
        *session = Some(Session::start(mode, None).await?);
        if !session.as_ref().unwrap().browser.persistent() {
            temp_note = Some(
                "note: another aib holds the saved browser profile, so this session uses a temporary one: \
sign-ins and cookies from it are not kept",
            );
        }
    }
    if name == "handoff" {
        let old = session.take().unwrap();
        *session = Some(old.handoff().await?);
    } else if name == "resume" {
        let old = session.take().unwrap();
        *session = Some(old.resume_headless().await?);
    }
    // Sites that challenged the headless view before are opened in a background window directly;
    // other sites go back to the fast headless view (a window a human is using stays as it is).
    let mut opened = false;
    if name == "open" {
        let url = string_arg(args, "url")?;
        let want = if crate::sites::needs_window(&url) { Mode::Background } else { Mode::Headless };
        let cur = session.as_ref().unwrap().mode();
        if cur != Mode::Visible && cur != want {
            let old = session.take().unwrap();
            *session = Some(old.switch_mode(want, Some(&url)).await?);
            opened = true;
        }
    }
    // the site the AI is trying to reach (a verification often redirects to another host)
    let intended: Option<String> = if name == "open" {
        args["url"].as_str().map(str::to_owned)
    } else {
        session.as_ref().unwrap().last.as_ref().map(|p| p.url.clone())
    };
    let s = session.as_mut().unwrap();
    if name != "scroll" {
        s.last_view.clear(); // a new view: the next scroll shows everything on screen again
        s.last_view_top = None;
    }
    // dev mode: `target` (test id, selector, visible text) becomes the id of the page as it is now
    let resolved: Option<(Value, String)> = if matches!(name, "click" | "type" | "select" | "upload" | "fill" | "check" | "inspect") {
        dev::resolve_targets(s, args).await?
    } else {
        None
    };
    let (args, target_note) = match &resolved {
        Some((a, n)) => (a, Some(n.clone())),
        None => (args, None),
    };
    let uint = |k: &str| args[k].as_u64().map(|v| v as u32).ok_or_else(|| anyhow!("missing integer `{k}`"));
    let string = |k: &str| args[k].as_str().map(str::to_owned).ok_or_else(|| anyhow!("missing string `{k}`"));
    let budget = args["budget"].as_u64().map(|b| b as usize).filter(|&b| b >= 500).unwrap_or_else(|| {
        std::env::var("AIB_BUDGET").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_BUDGET)
    });
    let mut pageno = 1usize;
    let mut region: Option<u32> = None;
    let mut scrolled: Option<(f64, f64, f64)> = None; // (top, height, doc height) after a scroll
    let mut section: Option<usize> = None;
    let cached = matches!(name, "find" | "outline"); // answered from the page's text, no picture of the whole page
    let mut fill_note: Option<String> = None;
    let mut click_note: Option<String> = None;
    let mut toggle_tag = None;
    // what was on the page before an action, to point out controls it made appear (dropdown
    // options, suggestions, dialogs) when they land outside the part of the page shown
    let action = returns_action_page(name);
    let after_read = action && args["after_read"] == true;
    let before: Option<(String, std::collections::HashSet<i64>)> = action
        .then(|| s.last.as_ref().map(|p| (p.url.clone(), p.elements.iter().map(|e| e.backend_node_id).collect())))
        .flatten();

    // the lines of the page as it was before an action: afterwards only what changed is returned
    // when the page stayed the same (a click that opens a menu does not need the whole page again)
    let before_lines: Option<(String, Vec<String>)> = (action && !after_read)
        .then(|| s.last.as_ref().map(|p| (p.url.clone(), p.lines.clone())))
        .flatten();
    // what the collapsed regions held, to say when an action changed one of them
    let before_regions: Vec<u64> = if before_lines.is_some() {
        s.last.as_ref().map(|p| p.regions.iter().map(|r| region_hash(&r.lines)).collect()).unwrap_or_default()
    } else {
        Vec::new()
    };

    match name {
        "open" if opened => {}
        "open" => s.goto(&string("url")?).await?,
        "read" => {
            pageno = args["page"].as_u64().unwrap_or(1).max(1) as usize;
            section = args["section"].as_u64().map(|v| v as usize);
            s.wait_idle().await; // a human may have just changed the page
        }
        // a page that fills itself in after loading (fetch, framework render) must not be searched
        // as it was when open returned
        "find" | "outline" => s.wait_idle().await,
        "handoff" | "resume" => {}
        "console" | "network" => {
            if !crate::dev::enabled() {
                return Err(anyhow!("{name} is not available here: it needs development mode (AIB_DEV=1)"));
            }
            return if name == "console" { Ok(dev::console(s, args)) } else { dev::network(s, args).await };
        }
        "wait_for" => {
            if !crate::dev::enabled() {
                return Err(anyhow!("wait_for is not available here: it needs development mode (AIB_DEV=1)"));
            }
            if s.last.is_none() {
                return Err(anyhow!("no page loaded; call open first"));
            }
            let r = dev::wait_for(s, args).await?;
            // what the page threw while we waited, and the page as it is now
            let _ = s.snapshot().await;
            let tail = dev::receipt(s).map(|r| format!("\n\n{r}")).unwrap_or_default();
            return Ok(format!("{r}{tail}"));
        }
        "storage" | "perf" | "a11y" | "visual_diff" => {
            if !crate::dev::enabled() {
                return Err(anyhow!("{name} is not available here: it needs development mode (AIB_DEV=1)"));
            }
            if name == "visual_diff" && !crate::vision::enabled() {
                return Err(anyhow!("visual_diff is not available here: it needs the picture view (AIB_VISION=1)"));
            }
            if s.last.is_none() {
                return Err(anyhow!("no page loaded; call open first"));
            }
            return match name {
                "storage" => dev::storage(s, args).await,
                "perf" => s.dev_perf().await,
                "a11y" => s.dev_a11y().await,
                _ => dev::visual_diff(s, args).await,
            };
        }
        "media" => {
            if s.last.is_none() {
                return Err(anyhow!("no page loaded; call open first"));
            }
            s.wait_idle().await; // lazy content has landed
            return s.media(args).await;
        }
        "export_test" => {
            if !crate::dev::enabled() {
                return Err(anyhow!("export_test is not available here: it needs development mode (AIB_DEV=1)"));
            }
            return flow::export(args);
        }
        "evaluate" | "emulate" => {
            if !crate::dev::enabled() {
                return Err(anyhow!("{name} is not available here: it needs development mode (AIB_DEV=1)"));
            }
            let out = if name == "evaluate" { dev::evaluate(s, args).await? } else { dev::emulate(s, args).await? };
            // the script or the new screen size may have changed the page: fresh ids, and what it threw
            let _ = s.snapshot().await;
            let tail = dev::receipt(s).map(|r| format!("\n\n{r}")).unwrap_or_default();
            return Ok(format!("{out}{tail}"));
        }
        "inspect" => {
            if !crate::dev::enabled() {
                return Err(anyhow!("inspect is not available here: it needs development mode (AIB_DEV=1)"));
            }
            return dev::inspect(s, args).await;
        }
        "check" => {
            if !crate::dev::enabled() {
                return Err(anyhow!("check is not available here: it needs development mode (AIB_DEV=1)"));
            }
            if s.last.is_none() {
                return Err(anyhow!("no page loaded; call open first"));
            }
            return dev::check(s, args).await;
        }
        "screenshot" => {
            if !crate::vision::enabled() {
                return Err(anyhow!("screenshots are not available here: the text view is the only view"));
            }
            if s.last.is_none() {
                return Err(anyhow!("no page loaded; call open first"));
            }
            return Ok(match args["id"].as_u64() {
                Some(id) => format!("Screenshot of element {id}."),
                None => "Screenshot of the current viewport.".into(),
            });
        }
        "expand" => {
            region = Some(uint("region")?);
            pageno = args["page"].as_u64().unwrap_or(1).max(1) as usize;
            // a region that held a loading message when it was listed may be filled in by now
            s.wait_idle().await;
        }
        "scroll" => {
            let dir = args["direction"].as_str().unwrap_or("down");
            if let Some(id) = args["id"].as_u64() {
                fill_note = Some(s.scroll_in(id as u32, dir, args["amount"].as_f64().unwrap_or(1.0)).await?);
            } else {
                s.scroll(dir, args["amount"].as_f64().unwrap_or(1.0)).await?;
                scrolled = Some(s.viewport().await);
            }
        }
        "press" => {
            let key = string("key")?;
            s.press_key(args["id"].as_u64().map(|v| v as u32), &key).await?;
        }
        "tab" => match args["action"].as_str().unwrap_or("") {
            "list" => return s.tab_list().await,
            "switch" => s.tab_switch(uint("index")? as usize).await?,
            "close" => s.tab_close(uint("index")? as usize).await?,
            other => return Err(anyhow!("tab action must be list, switch or close, got {other:?}")),
        },
        "clear_site" => {
            let site = string("site")?;
            let reason = string("reason")?;
            let host = crate::session::site_host(&site).ok_or_else(|| anyhow!("give one site's host, like example.com (got {site:?})"))?;
            let (cookies, origins) = s.clear_site(&site).await?;
            return Ok(format!(
                "Cleared {host} ({reason}): removed {cookies} cookies and the data stored by {origins} host(s). \
Sign-ins on {host} are gone; reload or open the site to continue."
            ));
        }
        "remember" => {
            let name = string("name")?;
            let id = args["id"].as_u64().map(|v| v as u32);
            let note = args["note"].as_str().map(str::to_owned);
            return Ok(s.remember(&name, id, note).await?);
        }
        "recall" => {
            let name = args["name"].as_str().map(str::to_owned);
            return Ok(s.recall(name.as_deref()).await?);
        }
        "forget" => {
            let name = string("name")?;
            return Ok(s.forget(&name)?);
        }
        "forget_site" => return Ok(s.forget_site()?),
        "extract" => {
            let page = s.last.as_ref().ok_or_else(|| anyhow!("no page loaded; call open first"))?;
            let head = format!("# {}\n{}", page.title, page.url);
            let id = uint("id")?;
            let pageno = args["page"].as_u64().unwrap_or(1).max(1) as usize;
            let (header, rows) = s.extract_table(id).await?;
            let width = header.as_ref().map(Vec::len);
            let summary = format!(
                "table {id}: {} data row(s){}",
                rows.len(),
                header.as_ref().map(|h| format!(", header: {}", h.join(" | "))).unwrap_or_default()
            );
            let full_head = format!("{head}\n{summary}");
            if rows.is_empty() {
                return Ok(full_head);
            }
            let lines: Vec<String> = rows
                .iter()
                .map(|r| {
                    let line = r.join(" | ");
                    match width {
                        Some(w) if r.len() < w => format!("{line}  [only {} of {w} columns]", r.len()),
                        _ => line,
                    }
                })
                .collect();
            return Ok(render(&full_head, &lines, pageno, budget));
        }
        "click" => {
            let id = uint("id").map_err(|_| anyhow!("missing integer `id` (or a `target`)"))?;
            // look at what is under the pointer before clicking, say so afterwards: dev mode tells
            // every reason a click can fail, other modes only that something covers the element
            if let Ok(d) = s.diagnose(id).await {
                click_note = if crate::dev::enabled() { dev::click_problem(&d) } else { dev::covered_note(&d) };
            }
            // A multi-select can keep its hidden checkbox unchecked even after adding
            // a selection. Track an exact, unique removal label on the same page.
            if let Some(page) = &s.last {
                if let Some(el) = page.elements.iter().find(|e| e.id == id && e.kind == "toggle" && !e.label.is_empty()) {
                    let tag = format!("remove {}", el.label);
                    let count = page.elements.iter().filter(|e| e.kind == "click" && e.label == tag).count();
                    toggle_tag = Some((id, tag, count));
                }
            }
            fill_note = s.click(id).await?;
        }
        "click_at" => {
            if !crate::vision::enabled() {
                return Err(anyhow!("click_at is not available here: click by element id"));
            }
            let num = |k: &str| args[k].as_f64().ok_or_else(|| anyhow!("missing number `{k}`"));
            s.click_at(num("x")?, num("y")?, args["id"].as_u64().map(|v| v as u32)).await?;
        }
        "type" => fill_note = s.type_text(uint("id")?, &string("text")?, args["submit"].as_bool().unwrap_or(false)).await?,
        "select" => s.select(uint("id")?, &string("value")?).await?,
        "upload" => {
            let paths: Vec<String> = args["paths"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
            if paths.is_empty() {
                return Err(anyhow!("missing `paths` (array of file paths)"));
            }
            s.upload(uint("id")?, &paths).await?
        }
        "fill" => {
            let fields: Vec<(u32, Value)> = args["fields"]
                .as_array()
                .ok_or_else(|| anyhow!("missing `fields` (array of {{id, value}})"))?
                .iter()
                .filter_map(|f| Some((f["id"].as_u64()? as u32, f["value"].clone())))
                .collect();
            let total = fields.len();
            let errs = s.fill(&fields).await?;
            if !errs.is_empty() {
                fill_note = Some(format!("fill: {} of {total} fields failed: {}", errs.len(), errs.join("; ")));
            }
        }
        _ => return Err(anyhow!("unknown tool {name}")),
    }

    let prev_keys: Option<std::collections::HashSet<String>> = (name == "scroll")
        .then(|| s.last.as_ref().map(|p| p.view_lines.iter().map(|l| content_key(l)).collect()))
        .flatten();
    // every call looks at the page as it is now (ids stay stable), expand included; a call that
    // only looks reuses the last look when the page has not changed since
    if after_read || (name == "read" && args["fresh"] == true) {
        // Replace the normal post-action snapshot, never take a second one.
        // Even field-only changes on very large pages must be observed.
        s.snapshot().await?;
    } else if matches!(name, "read" | "find" | "outline" | "expand") {
        s.snapshot_if_changed().await?;
    } else if matches!(name, "click" | "type" | "select" | "fill" | "upload" | "press") {
        if let Some(nodes) = s.snapshot_after_action().await? {
            let note = format!(
                "this page is big ({nodes} nodes) and nothing on it changed except what is typed or chosen in its fields, so it was not read again; read shows the field values"
            );
            fill_note = Some(match fill_note.take() {
                Some(f) => format!("{f}; {note}"),
                None => note,
            });
        }
    } else {
        s.snapshot().await?;
    }
    if cached {
        let page = s.last.as_ref().ok_or_else(|| anyhow!("no page loaded; call open first"))?;
        let head = format!("# {}\n{}", page.title, page.url);
        return Ok(if name == "find" {
            render_find(&head, &page.view_lines, &string("query")?, budget)
        } else {
            render_outline(&head, &page.lines, budget)
        });
    }
    // A verification page. The headless view is a common reason for it: remember the site and
    // retry in a real browser window kept in the background (no spoofing, no solving: many
    // verifications let a real browser through by themselves). If it is still there, a human is
    // needed: bring the window on screen.
    let mut auto_opened = false;
    let mut moved_note: Option<String> = None;
    let challenged = |s: &Session| s.last.as_ref().is_some_and(|p| p.challenge.is_some());
    if region.is_none() && !s.is_headed() && challenged(s) {
        if s.mode() == Mode::Headless {
            let here = s.last.as_ref().map(|p| p.url.clone()).unwrap_or_default();
            let url = intended.filter(|u| crate::sites::host_key(u).is_some()).unwrap_or(here);
            crate::sites::remember(&url);
            let old = session.take().unwrap();
            let mut fresh = old.switch_mode(Mode::Background, None).await?;
            fresh.snapshot().await?;
            *session = Some(fresh);
            moved_note = Some(
                "this site showed a human verification to the headless view; aib now opens it in a real browser window kept in the background".into(),
            );
        }
        let s = session.as_mut().unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(CHALLENGE_WAIT_S);
        while challenged(s) && std::time::Instant::now() < end {
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
            s.wait_idle().await;
            s.snapshot().await?;
        }
        // AIB_AUTO_HANDOFF=off: report the verification but don't pop a window (unattended test runs)
        let auto = std::env::var("AIB_AUTO_HANDOFF").map_or(true, |v| v != "off");
        if auto && challenged(s) {
            let old = session.take().unwrap();
            let mut fresh = old.handoff().await?;
            fresh.snapshot().await?;
            *session = Some(fresh);
            auto_opened = true;
        }
    }
    if let (Some(n), Some(sm)) = (moved_note, session.as_mut()) {
        sm.tab_note = Some(match sm.tab_note.take() {
            Some(t) => format!("{n}; {t}"),
            None => n,
        });
    }
    let s = session.as_ref().unwrap();
    let page = s.last.as_ref().ok_or_else(|| anyhow!("no page loaded; call open first"))?;
    // the browser's own error page (a refused or failed open): not worth a page of text in the
    // browser's language with clickable help links
    if page.url.starts_with("chrome-error:") {
        return Ok("[the tab shows the browser's error page: the last address could not be loaded. open another address]".into());
    }

    let (head, lines): (String, &[String]) = match region {
        Some(r) => {
            let reg = page
                .regions
                .iter()
                .find(|x| x.id == r)
                .ok_or_else(|| anyhow!("no region {r}; regions: 1..={}", page.regions.len()))?;
            let label = if reg.label.is_empty() { String::new() } else { format!(" {:?}", reg.label) };
            (format!("# region {r}: {}{label}\n{}", reg.kind, page.url), &reg.lines)
        }
        None => match section {
            Some(k) => {
                let (a, b) = section_range(&page.lines, k)
                    .ok_or_else(|| anyhow!("no section {k}; call outline to see the numbers"))?;
                (format!("# {}\n{}\n(section {k})", page.title, page.url), &page.lines[a..b])
            }
            None => (format!("# {}\n{}", page.title, page.url), &page.lines[..]),
        },
    };
    if let (Some((id, tag, previous)), Some((url, _))) = (toggle_tag, &before) {
        if url == &page.url {
            let current = page.elements.iter().filter(|e| e.kind == "click" && e.label == tag).count();
            match (previous, current) {
                (0, 1) => fill_note = Some(format!("toggle {id}: selection tag added")),
                (1, 0) => fill_note = Some(format!("toggle {id}: selection tag removed")),
                _ => {}
            }
        }
    }
    // after a scroll, show exactly what is on screen now (not a page of the whole document)
    let mut shown_now: std::collections::HashSet<String> = Default::default();
    // an action that left the page where it was: only the lines that differ from before
    let mut diff_out: Option<String> = None;
    if let (Some((u, old)), None, None) = (&before_lines, region, section) {
        // same page: the same address, or the same path with another query (a filter, a dialog
        // opened through the address); the address is named when it differs
        if same_path(u, &page.url) && page.challenge.is_none() && std::env::var("AIB_ACTION_DIFF").map_or(true, |v| v != "off") {
            let short;
            let diff_head = if *u == page.url {
                short = head.lines().next().unwrap_or("").to_string(); // title only: the address is the same
                short.as_str()
            } else {
                head.as_str()
            };
            diff_out = render_changes(diff_head, lines, old, budget);
        }
    }
    let diffed = diff_out.is_some();
    let mut out = if let Some(mut d) = diff_out {
        // a change inside a collapsed region would otherwise read as "nothing changed"
        let moved: Vec<String> = page
            .regions
            .iter()
            .filter(|r| !before_regions.contains(&region_hash(&r.lines)))
            .map(|r| r.id.to_string())
            .collect();
        if !moved.is_empty() {
            // "nothing changed" would be wrong: something did, in a part that is folded away
            if let Some(a) = d.find("[nothing on the page changed") {
                let end = d[a..].find("]\n").map_or(d.len(), |e| a + e + 2);
                d.replace_range(a..end, "");
            }
        }
        if (1..=4).contains(&moved.len()) {
            d.push_str(&format!("[collapsed region {} changed or is new: expand {}]\n", moved.join(", "), moved[0]));
        } else if moved.len() > 4 {
            d.push_str(&format!("[{} collapsed regions changed or are new: expand N to look]\n", moved.len()));
        }
        d
    } else if let (Some((top, vh, doc_h)), None) = (scrolled, region) {
        if doc_h <= vh + 2.0 && top <= 0.0 {
            // a page that does not scroll: the whole page is on screen, not worth printing again
            let boxes: Vec<&String> = page.lines.iter().filter(|l| l.contains(" scrollbox ")).take(4).collect();
            let mut m = format!("{head}\n[this page does not scroll: all of it ({} px) is on screen already, read shows it]\n", doc_h as i64);
            if !boxes.is_empty() {
                m.push_str("boxes with their own scrollbar (scroll --id N moves one):\n");
                for b in boxes {
                    m.push_str(b);
                    m.push('\n');
                }
            }
            m
        } else {
            render_viewport(&head, page, &s.last_view, prev_keys.as_ref(), top, vh, doc_h, budget, &mut shown_now)
        }
    } else {
        render(&head, lines, pageno, budget)
    };
    if let (false, Some((u, seen))) = (diffed, &before) {
        if *u == page.url {
            let fresh: Vec<String> = page
                .elements
                .iter()
                .filter(|e| !seen.contains(&e.backend_node_id))
                .map(|e| format!("[{} ", e.id))
                .collect();
            let lines: Vec<&String> = page
                .lines
                .iter()
                .filter(|l| fresh.iter().any(|f| l.contains(f.as_str())) && !out.contains(l.as_str()))
                .take(NEW_LINES_MAX)
                .collect();
            if !lines.is_empty() {
                let list: Vec<&str> = lines.iter().map(|l| l.as_str()).collect();
                out = format!("{out}

(appeared after this action, further down the page:)
{}", list.join("
"));
            }
        }
    }
    if let Some((u, _)) = &before {
        if !same_path(u, &page.url) && page.challenge.is_none() {
            out = format!("(this action moved to another page: ids of the previous page do not apply here, use the ones below)\n{out}");
        }
    }
    if let Some(n) = target_note {
        out = format!("({n})\n{out}");
    }
    if let Some(n) = fill_note {
        out = format!("({n})
{out}");
    }
    if let Some(n) = temp_note {
        out = format!("({n})
{out}");
    }
    if region.is_none() {
        if let Some(why) = &page.challenge {
            let opened = if auto_opened { "A visible browser window was opened automatically" } else { "A visible browser window is open" };
            out = format!(
                "!! HUMAN VERIFICATION REQUIRED ({why}). Do not try to solve or bypass it. {opened}: tell the user to complete the verification there, wait for them to say it is done, then call read.\n\n{out}"
            );
        } else if page.has_password && !s.is_headed() {
            out = format!(
                "?? LOGIN FORM on this page. If the task needs the user logged in, call handoff so the user can log in in a visible window (never enter their credentials yourself); the login is saved in the persistent profile.\n\n{out}"
            );
        } else if page.has_password {
            out = format!(
                "?? LOGIN FORM on this page, and a visible window is open: if the task needs the user logged in, ask them to log in there, wait for them to say it is done, then call read.\n\n{out}"
            );
        }
    }
    if let Some(sm) = session.as_mut() {
        if let Some((top, _, _)) = scrolled {
            sm.last_view = shown_now;
            sm.last_view_top = Some(top);
        }
        if let Some(note) = sm.tab_note.take() {
            // keep a verification/login warning on the first line; the note goes right after it
            out = match out.find("\n\n").filter(|_| out.starts_with("!!") || out.starts_with("??")) {
                Some(k) => format!("{}\n({note}){}", &out[..k], &out[k..]),
                None => format!("({note})\n{out}"),
            };
        }
    }
    // dev mode: say what the page did meanwhile (errors, failed requests), so no one has to ask
    if region.is_none() && matches!(name, "open" | "read" | "click" | "click_at" | "type" | "press" | "select" | "fill" | "upload" | "scroll" | "tab" | "resume" | "handoff") {
        if let Some(n) = click_note {
            out = format!("{out}\n\n{n}");
        }
        if let Some(r) = session.as_mut().and_then(dev::receipt) {
            out = format!("{out}\n\n{r}");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod url_tests {
    use super::{normalize_url, same_path};

    #[test]
    fn addresses_get_a_scheme() {
        assert_eq!(normalize_url("127.0.0.1:8765/a.html"), "http://127.0.0.1:8765/a.html");
        assert_eq!(normalize_url("localhost:3000"), "http://localhost:3000");
        assert_eq!(normalize_url("example.com/x?y=1"), "https://example.com/x?y=1");
        assert_eq!(normalize_url("https://a.test/"), "https://a.test/");
        assert_eq!(normalize_url("about:blank"), "about:blank");
        assert_eq!(normalize_url("D:\\pages\\a.html"), "D:\\pages\\a.html");
    }

    #[test]
    fn same_page_ignores_query_and_fragment() {
        assert!(same_path("http://a/x?q=1", "http://a/x?q=2#h"));
        assert!(!same_path("http://a/x", "http://a/y"));
    }
}
