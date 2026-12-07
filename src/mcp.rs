//! Minimal MCP server over stdio (newline-delimited JSON-RPC). Logs go to stderr only.

use crate::cdp::Mode;
use crate::session::Session;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const CALL_CAP: std::time::Duration = std::time::Duration::from_secs(90); // longest a single tool call may take
const DEFAULT_BUDGET: usize = 8_000; // chars per page
const MAX_LINE: usize = 1_500;
/// lines listed under "appeared after this action"
const NEW_LINES_MAX: usize = 15;

fn tools() -> Value {
    let id = json!({"type": "integer", "description": "element id from the latest page text"});
    let budget = json!({"type": "integer", "description": "max characters (not bytes) per page of output (default 8000)"});
    json!([
        {"name": "open", "description": "Open a URL in the AI browser. Returns page 1 of the page as compact text; interactive elements carry numeric ids like [3 ...] used by click/type/select. Big landmarks (nav/aside/footer) are collapsed to one line: use expand. Long pages are paginated: use read with page.",
         "inputSchema": {"type": "object", "properties": {"url": {"type": "string"}, "budget": budget}, "required": ["url"]}},
        {"name": "read", "description": "Read a page of the current document, or one section from outline (refreshes element ids; ids stay valid across pages).",
         "inputSchema": {"type": "object", "properties": {"page": {"type": "integer", "description": "1-based page number (default 1)"}, "section": {"type": "integer", "description": "section number from outline"}, "budget": budget}}},
        {"name": "find", "description": "Search the current page (including collapsed regions) for text and return only the matching lines with their section. Much cheaper than reading a long page to look for something. Content that loads lazily (comments, infinite lists) only exists after it has been scrolled into view.",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "budget": budget}, "required": ["query"]}},
        {"name": "screenshot", "description": "Image of what is on screen now. Use when the text view seems to miss something (graphics, canvas, iframes, odd layouts) or to check a visual state.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "outline", "description": "List the headings of the current page with their sizes, numbered; then read section=N reads just that part. Use it on long pages.",
         "inputSchema": {"type": "object", "properties": {"budget": budget}}},
        {"name": "expand", "description": "Show a collapsed region (the 'expand region N' placeholders) from the current page.",
         "inputSchema": {"type": "object", "properties": {"region": {"type": "integer"}, "page": {"type": "integer"}, "budget": budget}, "required": ["region"]}},
        {"name": "handoff", "description": "Hand the current page to the USER in a visible browser window, for anything only a human should do: logging in (QR scan, password, SMS code), 2FA, captcha / human verification, payment confirmation. Never enter credentials or solve verifications yourself. Verification pages open a window automatically; for logins call this yourself. Afterwards tell the user what to do, wait until they say they are done, then call read. Logins persist in the profile between runs.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "resume", "description": "Call after the user says their step (login / verification) is done: closes the visible window and returns to the fast headless browser on the page the user ended on, keeping the login. Returns that page.",
         "inputSchema": {"type": "object", "properties": {"budget": budget}}},
        {"name": "scroll", "description": "Scroll the page like a user (real wheel events), so lazy-loaded content such as comments, infinite lists and images appears. Returns only what is now on screen; fixed/sticky headers and sidebars are left out.",
         "inputSchema": {"type": "object", "properties": {"direction": {"type": "string", "enum": ["down", "up", "top", "bottom"], "description": "default down"}, "amount": {"type": "number", "description": "screens to scroll for down/up (default 1; fractions like 0.5 allowed)"}, "budget": budget}}},
        {"name": "tab", "description": "Tabs. Links that open in a new tab (target=_blank, window.open) are followed automatically; use this to list tabs, switch to one, or close one. Returns the list, or the page of the tab you switched to.",
         "inputSchema": {"type": "object", "properties": {"action": {"type": "string", "enum": ["list", "switch", "close"]}, "index": {"type": "integer", "description": "1-based tab number from list"}, "budget": budget}, "required": ["action"]}},
        {"name": "click", "description": "Click an element by id. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "budget": budget}, "required": ["id"]}},
        {"name": "type", "description": "Replace the value of a field by id (input, textarea, editable/rich-text area; date/time/colour/range inputs take their own format, e.g. date YYYY-MM-DD); optionally press Enter. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "text": {"type": "string"}, "submit": {"type": "boolean"}, "budget": budget}, "required": ["id", "text"]}},
        {"name": "select", "description": "Choose an option (by visible text or value) in a select element; for a multiple select separate values with |. Custom dropdowns ([n combobox], read-only picker inputs) are not selects: use fill, which opens them, types to filter and clicks the option. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "value": {"type": "string"}, "budget": budget}, "required": ["id", "value"]}},
        {"name": "fill", "description": "Fill several form fields in one call, without submitting. Each value goes the way its field takes it: text for inputs/textareas/editable areas, option text or value for selects and custom dropdowns (combobox or read-only picker input: opened, filtered by typing if it is searchable, and the matching option clicked; an array picks several in a multi-select; \"A / B / C\" walks a cascader level by level), true/false for checkboxes, radios and switches, a file path (or array of paths) for file inputs and upload/drop areas. Fields that fail are listed with the reason; the rest are still filled. Review the returned page, then click the submit button yourself. Fill in personal data only when the user gave it for this form.",
         "inputSchema": {"type": "object", "properties": {"fields": {"type": "array", "items": {"type": "object", "properties": {"id": id, "value": {}}, "required": ["id", "value"]}}, "budget": budget}, "required": ["fields"]}},
        {"name": "clear_site", "description": "Forget one site in this browser: delete its cookies (the site and its subdomains, which signs the user out there) and the data it stored (local storage, IndexedDB, caches). Only when the user asked for it, or with their agreement after you explained why (e.g. a site keeps showing a broken or stale state). One site per call; there is no 'clear everything' here.",
         "inputSchema": {"type": "object", "properties": {"site": {"type": "string", "description": "host, e.g. example.com"}, "reason": {"type": "string", "description": "why, in a few words (shown back)"}}, "required": ["site", "reason"]}},
        {"name": "upload", "description": "Give files (paths on this computer) to a file input, an upload area ([n upload]) or a drop area ([n dropzone]: the files are dropped on it). Only upload files the user asked you to upload.",
         "inputSchema": {"type": "object", "properties": {"id": id, "paths": {"type": "array", "items": {"type": "string"}}, "budget": budget}, "required": ["id", "paths"]}}
    ])
}

pub async fn serve() -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    let mut session: Option<Session> = None;
    let dash = crate::dash::start().await;
    let mut evidence = crate::evidence::Evidence::start();
    if let Some(e) = &evidence {
        eprintln!("aib: evidence (screenshot + log per action, not shown to the AI): {}", e.dir().display());
    }
    let mut announced = false;

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let method = req["method"].as_str().unwrap_or("");
        let Some(id) = req.get("id").cloned() else { continue }; // notification: no reply
        let mut current_seq: Option<u64> = None;
        let mut call_info: Option<(String, Value, bool, u128)> = None; // for the evidence trail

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
                let watching = dash.as_ref().is_some_and(|d| d.lock().unwrap().watching());
                // before an action on an element: where it is, and what the page looked like
                let mut before: Option<(Option<[f64; 4]>, Option<(Vec<u8>, f64)>)> = None;
                if watching && matches!(name.as_str(), "click" | "type" | "select") {
                    if let (Some(s), Some(id)) = (session.as_ref(), args["id"].as_u64()) {
                        let bx = s.element_box(id as u32).await;
                        before = Some((bx, s.screenshot().await));
                    }
                }
                let t = Instant::now();
                // no tool call may leave the AI waiting for ever, whatever the page does
                let res = match tokio::time::timeout(CALL_CAP, call(&mut session, &name, &args)).await {
                    Ok(r) => r,
                    Err(_) => Err(anyhow!(
                        "{name} did not finish within {} s and was abandoned (the page may be frozen, blocked by a dialog, or never finishing loading). Call read to see what is on screen, or open the page again.",
                        CALL_CAP.as_secs()
                    )),
                };
                let ms = t.elapsed().as_millis();
                let (ok, mut text) = match &res {
                    Ok(t) => (true, t.clone()),
                    Err(e) => (false, e.to_string()),
                };
                // a frozen page cannot be revived: close that browser so the next call starts clean
                // (logins live in the profile and survive)
                if session.as_ref().is_some_and(|s| s.stalled()) {
                    if let Some(s) = session.take() {
                        let _ = tokio::time::timeout(Duration::from_secs(10), s.close()).await;
                    }
                    text.push_str("\n(The page stopped responding, so the browser was restarted. Open the page again.)");
                }
                call_info = Some((name.clone(), args.clone(), ok, ms));
                if let Some(d) = &dash {
                    let mut d = d.lock().unwrap();
                    let seq = d.push(&name, &args, ms, ok, text.clone());
                    current_seq = Some(seq);
                    if let Some((bx, shot)) = before {
                        if let Some(e) = d.event_mut(seq) {
                            e.target = bx;
                            if let Some((img, vw)) = shot {
                                e.before = Some(img);
                                e.vw = vw;
                            }
                        }
                    }
                    if !announced {
                        announced = true;
                        // at the end, so verification/login warnings stay on the first line
                        text = format!("{text}\n[the user can watch this browser live at http://127.0.0.1:{}]", d.port);
                    }
                }
                let shot = if ok && name == "screenshot" {
                    match session.as_ref() {
                        Some(s) => s.screenshot().await,
                        None => None,
                    }
                } else {
                    None
                };
                Ok(if let Some((img, _)) = shot {
                    use base64::Engine;
                    let data = base64::engine::general_purpose::STANDARD.encode(img);
                    json!({"content": [
                        {"type": "image", "data": data, "mimeType": "image/jpeg"},
                        {"type": "text", "text": text}
                    ]})
                } else if ok {
                    json!({"content": [{"type": "text", "text": format!("{text}\n\n({ms} ms)")}]})
                } else {
                    json!({"isError": true, "content": [{"type": "text", "text": text}]})
                })
            }
            _ => Err(json!({"code": -32601, "message": format!("method not found: {method}")})),
        };
        let msg = match reply {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };
        out.write_all(format!("{msg}\n").as_bytes()).await?;
        out.flush().await?;

        // after replying (so the AI never waits on it): page state + screenshot for the watch page
        if let (Some(d), Some(seq), Some(s)) = (&dash, current_seq, session.as_ref()) {
            let watching = d.lock().unwrap().watching();
            let shot = if watching { s.screenshot().await } else { None };
            let mut d = d.lock().unwrap();
            if let Some(p) = &s.last {
                d.url = p.url.clone();
                d.title = p.title.clone();
            }
            d.headed = s.is_headed();
            if let (Some((img, vw)), Some(e)) = (shot, d.event_mut(seq)) {
                e.after = Some(img);
                if e.vw == 0.0 {
                    e.vw = vw;
                }
            }
        }

        // evidence trail: a screenshot of the page after each action, written to disk only
        if let (Some(ev), Some((tool, targs, ok, ms))) = (evidence.as_mut(), call_info.as_ref()) {
            if crate::evidence::Evidence::wants(tool) {
                if let Some(s) = session.as_ref() {
                    let shot = s.screenshot().await.map(|(img, _)| img);
                    let url = s.last.as_ref().map(|p| p.url.as_str()).unwrap_or("");
                    ev.record(tool, targs, *ok, *ms, url, shot.as_deref());
                }
            }
        }
    }

    if let Some(s) = session {
        s.close().await;
    }
    Ok(())
}

/// How long a verification page gets to let a real browser through by itself.
const CHALLENGE_WAIT_S: u64 = 12;

fn string_arg(args: &Value, k: &str) -> Result<String> {
    args[k].as_str().map(str::to_owned).ok_or_else(|| anyhow!("missing string `{k}`"))
}

async fn call(session: &mut Option<Session>, name: &str, args: &Value) -> Result<String> {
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
    let uint = |k: &str| args[k].as_u64().map(|v| v as u32).ok_or_else(|| anyhow!("missing integer `{k}`"));
    let string = |k: &str| args[k].as_str().map(str::to_owned).ok_or_else(|| anyhow!("missing string `{k}`"));
    let budget = args["budget"].as_u64().map(|b| b as usize).filter(|&b| b >= 500).unwrap_or_else(|| {
        std::env::var("AIB_BUDGET").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_BUDGET)
    });
    let mut pageno = 1usize;
    let mut region: Option<u32> = None;
    let mut scrolled: Option<(f64, f64, f64)> = None; // (top, height, doc height) after a scroll
    let mut section: Option<usize> = None;
    let cached = matches!(name, "find" | "outline"); // served from the last snapshot
    let mut fill_note: Option<String> = None;
    // what was on the page before an action, to point out controls it made appear (dropdown
    // options, suggestions, dialogs) when they land outside the part of the page shown
    let before: Option<(String, std::collections::HashSet<i64>)> = matches!(name, "click" | "type" | "select" | "fill" | "upload")
        .then(|| s.last.as_ref().map(|p| (p.url.clone(), p.elements.iter().map(|e| e.backend_node_id).collect())))
        .flatten();

    match name {
        "open" if opened => {}
        "open" => s.goto(&string("url")?).await?,
        "read" => {
            pageno = args["page"].as_u64().unwrap_or(1).max(1) as usize;
            section = args["section"].as_u64().map(|v| v as usize);
            s.wait_idle().await; // a human may have just changed the page
        }
        "handoff" | "resume" | "find" | "outline" => {}
        "screenshot" => {
            if s.last.is_none() {
                return Err(anyhow!("no page loaded; call open first"));
            }
            return Ok("Screenshot of the current viewport. Pictures are not loaded in the headless view (for speed), so they appear blank; text, layout and controls are real.".into());
        }
        "expand" => {
            region = Some(uint("region")?);
            pageno = args["page"].as_u64().unwrap_or(1).max(1) as usize;
        }
        "scroll" => {
            let dir = args["direction"].as_str().unwrap_or("down");
            s.scroll(dir, args["amount"].as_f64().unwrap_or(1.0)).await?;
            scrolled = Some(s.viewport().await);
        }
        "tab" => match args["action"].as_str().unwrap_or("") {
            "list" => return Ok(s.tab_list().await),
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
        "click" => s.click(uint("id")?).await?,
        "type" => s.type_text(uint("id")?, &string("text")?, args["submit"].as_bool().unwrap_or(false)).await?,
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
    // expand is served from the last snapshot; everything else re-snapshots (ids refresh)
    if region.is_none() && !cached {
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
    // after a scroll, show exactly what is on screen now (not a page of the whole document)
    let mut shown_now: std::collections::HashSet<String> = Default::default();
    let mut out = if let (Some((top, vh, doc_h)), None) = (scrolled, region) {
        render_viewport(&head, page, &s.last_view, prev_keys.as_ref(), top, vh, doc_h, budget, &mut shown_now)
    } else {
        render(&head, lines, pageno, budget)
    };
    if let Some((u, seen)) = &before {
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
    Ok(out)
}

/// Lines longer than MAX_LINE are split (at a space when possible) instead of cut, so no text is
/// ever unreachable; continuation pieces start with "… ".
fn chunk_lines(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        let chars: Vec<char> = l.chars().collect();
        if chars.len() <= MAX_LINE {
            out.push(l.clone());
            continue;
        }
        let mut start = 0;
        while start < chars.len() {
            let mut end = (start + MAX_LINE).min(chars.len());
            if end < chars.len() {
                if let Some(sp) = (start + MAX_LINE / 2..end).rev().find(|&k| chars[k] == ' ') {
                    end = sp;
                }
            }
            let piece: String = chars[start..end].iter().collect();
            out.push(if start == 0 { piece } else { format!("… {}", piece.trim_start()) });
            start = end;
        }
    }
    out
}

/// Split lines into pages of at most `budget` chars (never splitting a line) and render one.
fn paginate(lines: &[String], budget: usize) -> Vec<(usize, usize)> {
    let mut pages: Vec<(usize, usize)> = Vec::new();
    let (mut start, mut used) = (0usize, 0usize);
    for (i, l) in lines.iter().enumerate() {
        let len = l.chars().count() + 1;
        if used + len > budget && i > start {
            pages.push((start, i));
            start = i;
            used = 0;
        }
        used += len;
    }
    pages.push((start, lines.len()));
    pages
}

fn render(head: &str, lines: &[String], pageno: usize, budget: usize) -> String {
    let chunked = chunk_lines(lines);
    let lines = &chunked[..];
    let pages = paginate(lines, budget);
    let total = pages.len();
    if pageno > total {
        return format!("{head}\n\n(page {pageno} out of range; this page has {total} page(s))");
    }
    let (a, b) = pages[pageno - 1];
    let total_chars: usize = lines.iter().map(|l| l.chars().count() + 1).sum();
    let mut out = format!("{head}\n[page {pageno}/{total}, {total_chars} chars total]\n\n");
    for l in &lines[a..b] {
        out.push_str(l);
        out.push('\n');
    }
    if pageno < total {
        out.push_str(&format!("[… more: read page={}]", pageno + 1));
    }
    out
}

/// Lines whose document position falls inside the viewport, in output order.
#[allow(clippy::too_many_arguments)]
fn render_viewport(
    head: &str,
    page: &crate::reform::Reformed,
    seen: &std::collections::HashSet<String>,
    prev_keys: Option<&std::collections::HashSet<String>>,
    top: f64,
    vh: f64,
    doc_h: f64,
    budget: usize,
    shown_now: &mut std::collections::HashSet<String>,
) -> String {
    let (lo, hi) = (top, top + vh);
    let mut out = format!(
        "{head}\n[viewport y={}..{} of {} px{}{}]\n\n",
        top as i64,
        (top + vh).min(doc_h.max(vh)) as i64,
        doc_h as i64,
        if top <= 0.0 { ", at top" } else { "" },
        if top + vh >= doc_h - 2.0 { ", at bottom" } else { ", scroll down for more" },
    );
    let (mut used, mut shown, mut cut, mut pinned, mut repeated) = (0usize, 0usize, false, 0usize, 0usize);
    let mut folded: Vec<(u32, usize)> = Vec::new(); // region, lines of it on this screen
    // Content that loaded above the screen after the AI scrolled past it (lazy comments, late
    // inserts) would otherwise never be seen: lines above the viewport that did not exist in the
    // previous snapshot are shown first.
    let mut above = 0usize;
    if let Some(prev) = prev_keys {
        for k in 0..page.view_lines.len() {
            let l = &page.view_lines[k];
            if page.view_y2[k] >= lo || page.view_fixed[k] || page.hidden_in.contains_key(&page.view_serial[k]) {
                continue;
            }
            let key = strip_ids(l);
            if prev.contains(&content_key(l)) {
                continue;
            }
            let len = l.chars().count() + 1;
            if used + len > budget / 2 {
                break;
            }
            if above == 0 {
                out.push_str("[appeared above the screen since the last read:]\n");
            }
            above += 1;
            used += len;
            out.push_str(l);
            out.push('\n');
            shown_now.insert(format!("{key}@{}", page.view_y[k].round() as i64));
        }
        if above > 0 {
            out.push_str("[on screen now:]\n");
        }
    }
    for k in 0..page.view_lines.len() {
        let (l, y, y2) = (&page.view_lines[k], page.view_y[k], page.view_y2[k]);
        // a line belongs to this screen if any part of it is on screen
        if y2 < lo || y > hi {
            continue;
        }
        // fixed/sticky headers and sidebars repeat on every screen: leave them out of scroll output
        if page.view_fixed[k] {
            pinned += 1;
            continue;
        }
        // folded parts (long lists, big nav) stay folded here too: one placeholder per region
        if let Some(&r) = page.hidden_in.get(&page.view_serial[k]) {
            match folded.iter_mut().find(|(id, _)| *id == r) {
                Some((_, n)) => *n += 1,
                None => {
                    folded.push((r, 1));
                    let kind = page.regions.iter().find(|x| x.id == r).map_or("list", |x| x.kind.as_str());
                    let ph = format!("[+ {kind} region {r} continues here - expand region {r}]");
                    out.push_str(&ph);
                    out.push('\n');
                    used += ph.len() + 1;
                }
            }
            continue;
        }
        // the same line at the same place was shown by the previous scroll (screen overlap): skip.
        // Same text elsewhere on the page is a different line and is kept.
        let key = format!("{}@{}", strip_ids(l), y.round() as i64);
        shown_now.insert(key.clone());
        if seen.contains(&key) {
            repeated += 1;
            continue;
        }
        let len = l.chars().count() + 1;
        if used + len > budget && shown > 0 {
            cut = true;
            break;
        }
        used += len;
        shown += 1;
        out.push_str(l);
        out.push('\n');
    }
    if repeated > 0 {
        out.push_str(&format!("[{repeated} lines already shown by the previous scroll omitted]\n"));
    }
    if pinned > 0 {
        out.push_str(&format!("[{pinned} lines of fixed/sticky header or sidebar omitted; read shows them]\n"));
    }
    if shown == 0 {
        out.push_str("(nothing readable in this viewport; scroll further, or use read to see the whole page)\n");
    } else if cut {
        out.push_str("[… viewport content truncated by budget; raise budget or scroll in smaller steps]\n");
    }
    out
}

/// Heading level of an output line ("## Foo" -> 2), if it is a heading.
fn heading_level(l: &str) -> Option<usize> {
    let n = l.bytes().take_while(|&b| b == b'#').count();
    (n > 0 && n <= 6 && l.as_bytes().get(n) == Some(&b' ')).then_some(n)
}

/// Section k (1-based, as numbered by outline) = from its heading to the next heading of the same or
/// a higher level.
fn section_range(lines: &[String], k: usize) -> Option<(usize, usize)> {
    let heads: Vec<(usize, usize)> =
        lines.iter().enumerate().filter_map(|(i, l)| heading_level(l).map(|lv| (i, lv))).collect();
    let &(start, lv) = heads.get(k.checked_sub(1)?)?;
    let end = heads.iter().find(|&&(i, l2)| i > start && l2 <= lv).map_or(lines.len(), |&(i, _)| i);
    Some((start, end))
}

fn render_outline(head: &str, lines: &[String], budget: usize) -> String {
    let heads: Vec<(usize, usize)> =
        lines.iter().enumerate().filter_map(|(i, l)| heading_level(l).map(|lv| (i, lv))).collect();
    let mut out = format!("{head}\n[outline: {} headings; read section=N to read one]\n\n", heads.len());
    if heads.is_empty() {
        out.push_str("(this page has no headings; use find to look for text, or read page=N)\n");
        return out;
    }
    let lens: Vec<usize> = lines.iter().map(|l| l.chars().count() + 1).collect();
    for (k, &(i, lv)) in heads.iter().enumerate() {
        let end = heads.iter().skip(k + 1).find(|&&(_, l2)| l2 <= lv).map_or(lines.len(), |&(j, _)| j);
        let size: usize = lens[i..end].iter().sum();
        let title = lines[i][lv + 1..].trim();
        let line = format!("{}§{} {} ({} chars)\n", "  ".repeat(lv.saturating_sub(1)), k + 1, title, size);
        if out.len() + line.len() > budget {
            out.push_str("[… outline truncated by budget]\n");
            break;
        }
        out.push_str(&line);
    }
    out
}

/// Lines containing the query (case-insensitive; falls back to "all words present"), each with the
/// section it sits in. Searches everything, including collapsed regions.
fn render_find(head: &str, lines: &[String], query: &str, budget: usize) -> String {
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() {
        return format!("{head}\n(empty query)");
    }
    let lower: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
    let mut hits: Vec<usize> = (0..lines.len()).filter(|&i| lower[i].contains(&q)).collect();
    let mut mode = "exact";
    if hits.is_empty() && words.len() > 1 {
        hits = (0..lines.len()).filter(|&i| words.iter().all(|w| lower[i].contains(w))).collect();
        mode = "all words";
    }
    let mut out = format!("{head}\n[find {query:?}: {} matching lines ({mode})]\n\n", hits.len());
    if hits.is_empty() {
        out.push_str("(no match; try fewer or different words, or outline to see the sections)\n");
        return out;
    }
    let mut section = String::new();
    let mut last_section_shown = String::new();
    let mut next = 0;
    for (i, l) in lines.iter().enumerate() {
        if heading_level(l).is_some() {
            section = l.clone();
        }
        if next >= hits.len() {
            break;
        }
        if hits[next] != i {
            continue;
        }
        next += 1;
        let mut block = String::new();
        if section != last_section_shown && !section.is_empty() && &section != l {
            block.push_str(&format!("in {}\n", section.chars().take(100).collect::<String>()));
            last_section_shown = section.clone();
        }
        block.push_str("> ");
        block.push_str(&window(l, &lower[i], words[0], 300));
        block.push('\n');
        if out.len() + block.len() > budget {
            out.push_str(&format!("[… {} more matches not shown; narrow the query]\n", hits.len() - next + 1));
            break;
        }
        out.push_str(&block);
    }
    out
}

/// At most `max` chars of `line`, centred on the first occurrence of `word`.
fn window(line: &str, lower: &str, word: &str, max: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= max {
        return line.to_string();
    }
    let at = lower.find(word).map(|b| lower[..b].chars().count()).unwrap_or(0);
    let start = at.saturating_sub(max / 3).min(chars.len() - max);
    let mut s: String = chars[start..start + max].iter().collect();
    if start > 0 {
        s.insert(0, '…');
    }
    if start + max < chars.len() {
        s.push('…');
    }
    s
}

/// What a line says, ignoring how it is wrapped: ids, "click:"/"button:" markers and brackets go, so
/// text that merely became clickable after hydration still counts as the same content.
fn content_key(l: &str) -> String {
    strip_ids(l)
        .replace("click: ", "")
        .replace("button: ", "")
        .chars()
        .filter(|c| !matches!(c, '[' | ']'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A line with element ids removed ("[12 foo]" -> "[foo]"), so lines compare equal across snapshots
/// even when lazy content shifted the numbering.
fn strip_ids(l: &str) -> String {
    let b = l.as_bytes();
    let mut out = String::with_capacity(l.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'[' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < b.len() && b[j] == b' ' {
                out.push('[');
                i = j + 1;
                continue;
            }
        }
        let ch = l[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
