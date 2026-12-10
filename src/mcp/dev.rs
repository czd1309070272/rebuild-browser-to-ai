//! Dev mode replies: what an action broke (appended to every reply), and the `console` and
//! `network` tools for the details.

use super::*;
use crate::session::record::{Console, Req};
use anyhow::bail;

/// Lines listed in a reply before the rest is summed up.
const RECEIPT_LINES: usize = 6;
const LIST_DEFAULT: usize = 30;
const BODY_MAX: usize = 4000;

fn is_error(c: &Console) -> bool {
    c.level == "error" || c.level == "exception"
}

/// "/api/x?y=1" for the page's own host, "host/api/x" for any other; cut to a readable length.
fn short_url(url: &str, page_host: &str) -> String {
    let host = crate::dev::url_host(url);
    let rest = url.split("//").nth(1).unwrap_or(url);
    let path = rest.find('/').map_or("/", |i| &rest[i..]);
    let s = if host == page_host { path.to_string() } else { format!("{host}{path}") };
    if s.chars().count() > 90 { format!("{}…", s.chars().take(90).collect::<String>()) } else { s }
}

fn outcome(r: &Req) -> String {
    match (&r.status, &r.error) {
        (_, Some(e)) if !r.canceled => e.clone(),
        (_, Some(e)) if e.starts_with("skipped") => e.clone(),
        (_, Some(_)) => "canceled".into(),
        (Some(s), None) => s.to_string(),
        (None, None) => "pending".into(),
    }
}

fn size(b: u64) -> String {
    if b >= 1_048_576 { format!("{:.1} MB", b as f64 / 1_048_576.0) } else if b >= 1024 { format!("{:.1} KB", b as f64 / 1024.0) } else { format!("{b} B") }
}

fn req_line(r: &Req, page_host: &str) -> String {
    let mut extra: Vec<String> = Vec::new();
    if let Some(ms) = r.ms {
        extra.push(format!("{ms} ms"));
    }
    if let Some(b) = r.bytes.filter(|b| *b > 0) {
        extra.push(size(b));
    }
    let extra = if extra.is_empty() { String::new() } else { format!(" ({})", extra.join(", ")) };
    format!("#{} {} {} → {}{extra}", r.seq, r.method, short_url(&r.url, page_host), outcome(r))
}

/// Same message repeated: "text ×3".
fn grouped<T: Clone>(items: &[T], key: impl Fn(&T) -> String) -> Vec<(T, usize)> {
    let mut out: Vec<(T, usize)> = Vec::new();
    for it in items {
        match out.iter_mut().find(|(o, _)| key(o) == key(it)) {
            Some((_, n)) => *n += 1,
            None => out.push((it.clone(), 1)),
        }
    }
    out
}

fn times(n: usize) -> String {
    if n > 1 { format!(" ×{n}") } else { String::new() }
}

/// What happened in the page since the previous reply: uncaught errors, console errors and
/// failed requests. One short line when everything was fine.
pub(super) fn receipt(s: &mut Session) -> Option<String> {
    if !crate::dev::enabled() || s.log.is_none() {
        return None;
    }
    let now = s.dev_seq();
    let since = std::mem::replace(&mut s.receipt_at, now);
    let page = s.dev_page_host();
    let cons: Vec<Console> = s.dev_console(since).into_iter().filter(|c| c.seq <= now).collect();
    let reqs: Vec<Req> = s.dev_net(since).into_iter().filter(|r| r.seq <= now).collect();
    let errors: Vec<Console> = cons.iter().filter(|c| is_error(c)).cloned().collect();
    let warnings = cons.iter().filter(|c| c.level == "warning").count();
    // browsers ask for /favicon.ico by themselves; a missing one is not what the action broke
    let failed: Vec<Req> = reqs.iter().filter(|r| r.failed() && !r.url.split(['?', '#']).next().unwrap_or("").ends_with("/favicon.ico")).cloned().collect();
    if errors.is_empty() && failed.is_empty() {
        let w = if warnings > 0 { format!(", {warnings} console warning{}: call console", if warnings > 1 { "s" } else { "" }) } else { String::new() };
        return Some(format!("[dev] no new errors ({} requests{w})", reqs.len()));
    }
    let plural = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let mut head: Vec<String> = Vec::new();
    if !errors.is_empty() {
        head.push(plural(errors.len(), "console error"));
    }
    if !failed.is_empty() {
        head.push(plural(failed.len(), "failed request"));
    }
    let mut lines: Vec<String> = Vec::new();
    for (c, n) in grouped(&errors, |c| format!("{}|{}|{}", c.level, c.text, c.at)) {
        let at = if c.at.is_empty() { String::new() } else { format!(" ({})", c.at) };
        lines.push(format!("  !! {}: {}{at}{}", if c.level == "exception" { "uncaught" } else { "console.error" }, c.text, times(n)));
    }
    for (r, n) in grouped(&failed, |r| format!("{}|{}|{}", r.method, r.url, outcome(r))) {
        lines.push(format!("  !! {}{}", req_line(&r, &page), times(n)));
    }
    let more = lines.len().saturating_sub(RECEIPT_LINES);
    lines.truncate(RECEIPT_LINES);
    if more > 0 {
        lines.push(format!("  (+{more} more: call console / network)"));
    }
    if warnings > 0 {
        lines.push(format!("  ({warnings} console warning{}: call console)", if warnings > 1 { "s" } else { "" }));
    }
    Some(format!("[dev] {} since the last reply:\n{}", head.join(", "), lines.join("\n")))
}

/// Dev mode `target`: say which element is meant by what it is (test id, selector, visible text)
/// rather than by a number that changes after every action. Returns the arguments with the
/// targets replaced by element ids of the page as it is now, and a line saying what was picked.
pub(super) async fn resolve_targets(s: &mut Session, args: &Value) -> Result<Option<(Value, String)>> {
    let single = args.get("target").filter(|t| !t.is_null());
    let in_fields = args["fields"].as_array().is_some_and(|f| f.iter().any(|f| f.get("target").is_some_and(|t| !t.is_null())));
    if single.is_none() && !in_fields {
        return Ok(None);
    }
    if !crate::dev::enabled() {
        bail!("target is not available here: it needs development mode (AIB_DEV=1); use the element id");
    }
    let mut out = args.clone();
    let mut notes: Vec<String> = Vec::new();
    let mut fresh = true;
    async fn pick(s: &mut Session, t: &Value, fresh: bool) -> Result<(u32, String)> {
        let id = s.resolve_target(t, fresh).await?;
        let who = s.element(id).map(|e| format!("[{id} {}: {}]", e.kind, e.label)).unwrap_or_else(|| format!("[{id}]"));
        Ok((id, format!("target {t} → {who}")))
    }
    if let Some(t) = single {
        let (id, note) = pick(s, t, std::mem::replace(&mut fresh, false)).await?;
        out["id"] = json!(id);
        out.as_object_mut().map(|o| o.remove("target"));
        notes.push(note);
    }
    if let Some(fields) = out["fields"].as_array_mut() {
        for f in fields.iter_mut() {
            let Some(t) = f.get("target").filter(|t| !t.is_null()).cloned() else { continue };
            let (id, note) = pick(s, &t, std::mem::replace(&mut fresh, false)).await?;
            f["id"] = json!(id);
            f.as_object_mut().map(|o| o.remove("target"));
            notes.push(note);
        }
    }
    Ok(Some((out, notes.join("\n"))))
}

/// The `wait_for` tool: wait until everything asked for holds at once, then say so; on timeout say
/// which conditions were still not met and what the page showed.
pub(super) async fn wait_for(s: &mut Session, args: &Value) -> Result<String> {
    let has = |k: &str| !args[k].is_null();
    if !["url", "title", "has_text", "no_text", "target", "quiet_ms", "network_idle"].iter().any(|k| has(k)) {
        bail!("nothing to wait for: give at least one of has_text, no_text, url, title, target (with until), quiet_ms, network_idle");
    }
    let target = args.get("target").filter(|t| !t.is_null());
    let mut c = args.clone();
    if let Some(t) = target {
        // `until` belongs to the target
        let until = args["until"].as_str().unwrap_or("present");
        if !["present", "gone", "visible", "hidden", "enabled", "disabled"].contains(&until) {
            bail!("until must be one of present, gone, visible, hidden, enabled, disabled");
        }
        let mut t = t.clone();
        let set = |k: &str| t[k].as_str().is_some_and(|s| !s.trim().is_empty());
        if set("testid") as usize + set("css") as usize + (set("text") || set("role")) as usize != 1 {
            bail!("target needs one of testid, css, or text and/or role (optionally kind, nth and within), e.g. {{\"text\": \"Send\", \"role\": \"button\"}}");
        }
        t["until"] = json!(until);
        c["target"] = t;
    } else if has("until") {
        bail!("until goes with a target");
    }
    let timeout = args["timeout"].as_u64().unwrap_or(10_000).clamp(100, 60_000);
    let w = s.wait_for(&c, timeout).await?;
    let failed = w.rows.iter().filter(|(ok, _)| !ok).count();
    let head = if w.ok { format!("PASS: everything held after {} ms", w.ms) } else { format!("TIMEOUT after {} ms: {failed} of {} conditions still not met", w.ms, w.rows.len()) };
    Ok(format!("{head}\n{}", w.rows.into_iter().map(|(_, l)| l).collect::<Vec<_>>().join("\n")))
}

/// The `storage` tool: cookies and web storage of the page (own hosts only).
pub(super) async fn storage(s: &mut Session, args: &Value) -> Result<String> {
    let kind = args["kind"].as_str().unwrap_or("all");
    if !["all", "cookies", "local", "session", "indexeddb", "caches"].contains(&kind) {
        bail!("kind must be all, cookies, local, session, indexeddb or caches, got {kind:?}");
    }
    s.dev_storage(kind, args["contains"].as_str().unwrap_or(""), args["reveal"].as_bool() == Some(true)).await
}

/// The `visual_diff` tool: save a baseline picture of the page, or say what changed since.
pub(super) async fn visual_diff(s: &mut Session, args: &Value) -> Result<String> {
    let name = args["name"].as_str().ok_or_else(|| anyhow!("missing string `name` (the baseline's name, like home-desktop)"))?;
    let save = match args["action"].as_str().unwrap_or("compare") {
        "compare" => false,
        "save" => true,
        other => bail!("action must be compare or save, got {other:?}"),
    };
    let threshold = args["threshold"].as_u64().unwrap_or(6).min(255) as u32;
    let max = args["max_diff_percent"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0);
    s.dev_visual(name, save, args["full_page"].as_bool() == Some(true), threshold, max).await
}

/// The `evaluate` tool: run a script in the page and return its value. Own hosts only.
pub(super) async fn evaluate(s: &mut Session, args: &Value) -> Result<String> {
    let expr = args["expression"].as_str().filter(|e| !e.trim().is_empty()).ok_or_else(|| anyhow!("missing string `expression` (the script to run in the page)"))?;
    let timeout = args["timeout"].as_u64().unwrap_or(10_000);
    let cap = args["max_chars"].as_u64().unwrap_or(4_000).clamp(200, 20_000) as usize;
    s.dev_evaluate(expr, timeout, cap).await
}

/// Turns the arguments of `emulate` into the settings that should hold afterwards: what was not
/// mentioned stays as it was, `reset` clears everything, `desktop` / `auto` / `none` / `off` /
/// `1` clear one setting.
pub(super) fn emulation(cur: &crate::session::Emu, args: &Value) -> Result<crate::session::Emu> {
    use crate::session::{Emu, Net, Viewport, net_preset, preset};
    let has = |k: &str| !args[k].is_null();
    let mut e = if args["reset"].as_bool() == Some(true) { Emu::default() } else { cur.clone() };
    let num = |k: &str| -> Result<Option<f64>> {
        match &args[k] {
            Value::Null => Ok(None),
            v => v.as_f64().map(Some).ok_or_else(|| anyhow!("{k} must be a number")),
        }
    };
    // screen
    let custom = has("width") || has("height") || has("scale") || has("mobile");
    if let Some(name) = args["viewport"].as_str() {
        if custom {
            bail!("give a viewport preset or width and height, not both");
        }
        e.viewport = preset(name).ok_or_else(|| anyhow!("viewport must be mobile, tablet, laptop or desktop (or give width and height), got {name:?}"))?;
    } else if custom {
        let (w, h) = (num("width")?, num("height")?);
        let (Some(w), Some(h)) = (w, h) else { bail!("width and height go together") };
        if !(200.0..=4000.0).contains(&w) || !(200.0..=4000.0).contains(&h) {
            bail!("width and height must be between 200 and 4000");
        }
        let mobile = args["mobile"].as_bool().unwrap_or(false);
        let scale = num("scale")?.unwrap_or(1.0);
        if !(0.5..=4.0).contains(&scale) {
            bail!("scale must be between 0.5 and 4");
        }
        e.viewport = Some(Viewport { width: w as u32, height: h as u32, scale, mobile });
    }
    // preferences
    if let Some(c) = args["color_scheme"].as_str() {
        e.scheme = match c {
            "light" | "dark" => Some(c.to_string()),
            "auto" => None,
            _ => bail!("color_scheme must be light, dark or auto"),
        };
    }
    if let Some(m) = args["reduced_motion"].as_bool() {
        e.reduced_motion = m;
    }
    // connection
    let net_custom = has("latency_ms") || has("download_kbps") || has("upload_kbps");
    if let Some(name) = args["network"].as_str() {
        if net_custom {
            bail!("give a network preset or latency_ms / download_kbps / upload_kbps, not both");
        }
        e.net = net_preset(name).ok_or_else(|| anyhow!("network must be offline, slow-3g, fast-3g, 4g or none (or give latency_ms and download_kbps), got {name:?}"))?;
    } else if net_custom {
        let (lat, down, up) = (num("latency_ms")?.unwrap_or(0.0), num("download_kbps")?.unwrap_or(0.0), num("upload_kbps")?.unwrap_or(0.0));
        if lat < 0.0 || down < 0.0 || up < 0.0 {
            bail!("latency_ms, download_kbps and upload_kbps cannot be negative");
        }
        e.net = Some(Net { offline: false, latency_ms: lat, down_kbps: down, up_kbps: up, name: "custom".into() });
    }
    if let Some(c) = num("cpu_slowdown")? {
        if !(1.0..=20.0).contains(&c) {
            bail!("cpu_slowdown must be between 1 (normal) and 20");
        }
        e.cpu = (c > 1.0).then_some(c);
    }
    // place and language
    if let Some(g) = args.get("geolocation").filter(|g| !g.is_null()) {
        if g["off"].as_bool() == Some(true) {
            e.geo = None;
        } else {
            let (Some(lat), Some(lon)) = (g["latitude"].as_f64(), g["longitude"].as_f64()) else {
                bail!("geolocation needs latitude and longitude (or {{\"off\": true}})");
            };
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                bail!("latitude must be within ±90 and longitude within ±180");
            }
            e.geo = Some((lat, lon, g["accuracy"].as_f64().unwrap_or(10.0).max(0.0)));
        }
    }
    for (k, slot) in [("timezone", &mut e.timezone), ("locale", &mut e.locale)] {
        if let Some(v) = args[k].as_str() {
            *slot = (v != "auto" && !v.trim().is_empty()).then(|| v.trim().to_string());
        }
    }
    Ok(e)
}

/// The `emulate` tool: how the page is seen, connected and located. With nothing to change it
/// reports what is in force.
pub(super) async fn emulate(s: &mut Session, args: &Value) -> Result<String> {
    let old = s.emu().clone();
    let new = emulation(&old, args)?;
    s.emu_validate(&new).await?;
    let (had_lang, has_lang) = (old.locale.is_some(), new.locale.is_some());
    s.set_emu(new);
    match s.emu_apply_current(had_lang && !has_lang).await {
        Ok(seen) => Ok(format!("Emulating:\n{}\n{seen}\n(element ids are fresh; call read to see the page at this size)", s.emu().describe())),
        Err(e) => {
            // the browser refused one of them (a time zone it does not know, say): put back what was there
            let back = old.clone();
            s.set_emu(old);
            // (the language of the refused settings may have gone through before the failure)
            let _ = s.emu_apply_current(!back.locale.is_some()).await;
            Err(anyhow!("the browser did not accept that, nothing was changed: {e}"))
        }
    }
}

/// `"text"`, cut to a readable length.
fn q(s: &str) -> String {
    let s = if s.chars().count() > 80 { format!("{}…", s.chars().take(80).collect::<String>()) } else { s.to_string() };
    format!("\"{s}\"")
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// The `check` tool: assertions with a definite answer and the actual value, so nothing has to be
/// judged from a picture. Element expectations need `id`; page ones (`url`, `title`, `has_text`,
/// `no_text`) do not.
pub(super) async fn check(s: &mut Session, args: &Value) -> Result<String> {
    let id = args["id"].as_u64().map(|n| n as u32);
    let has = |k: &str| !args[k].is_null();
    let on_element = ["text", "value", "checked", "visible", "enabled", "focused", "valid"].iter().any(|k| has(k));
    let on_page = ["url", "title", "has_text", "no_text"].iter().any(|k| has(k));
    if !on_element && !on_page {
        bail!("nothing to check: give at least one of text, value, checked, visible, enabled, focused, valid (with id) or url, title, has_text, no_text");
    }
    if on_element && id.is_none() {
        bail!("text, value, checked, visible, enabled, focused and valid are about an element: give its id or a target");
    }
    s.wait_idle().await;
    let mut rows: Vec<(bool, String)> = Vec::new();
    if on_element {
        let id = id.unwrap();
        let who = s.element(id).map(|e| format!("[{id} {}: {}]", e.kind, e.label)).unwrap_or_else(|| format!("[{id}]"));
        let f = s.probe(id).await?;
        let mut row = |ok: bool, what: &str, want: String, got: String| {
            rows.push((ok, if ok { format!("PASS {who} {what} {want}") } else { format!("FAIL {who} {what}: expected {want}, actual {got}") }));
        };
        if let Some(want) = args["text"].as_str() {
            let (got, want) = (f["text"].as_str().unwrap_or(""), norm(want));
            let exact = args["exact"].as_bool() == Some(true);
            let ok = if exact { got == want } else { got.contains(&want) };
            row(ok, if exact { "text is" } else { "text contains" }, q(&want), q(got));
        }
        if let Some(want) = args["value"].as_str() {
            let got = f["value"].as_str();
            match got {
                None => row(false, "value", q(want), "(not a field: it has no value)".into()),
                Some(g) if g.starts_with('\0') => row(false, "value", q(want), format!("(password, {} chars: its value is not read)", g.trim_start_matches("\0password:"))),
                Some(g) => {
                    let shown = f["shown"].as_str().unwrap_or("");
                    row(g == want || (!shown.is_empty() && shown == want), "value is", q(want), if shown.is_empty() || shown == g { q(g) } else { format!("{} (shown as {})", q(g), q(shown)) });
                }
            }
        }
        for (k, key) in [("checked", "checked"), ("visible", "visible"), ("enabled", "enabled"), ("focused", "focused"), ("valid", "valid")] {
            if let Some(want) = args[k].as_bool() {
                match f[key].as_bool() {
                    None => row(false, k, yes(want).into(), format!("(not applicable to a {})", f["tag"].as_str().unwrap_or("this element"))),
                    Some(got) => {
                        let why = if k == "valid" && !got { format!(" ({})", f["message"].as_str().unwrap_or("")) } else { String::new() };
                        row(got == want, &format!("{k} is"), yes(want).into(), format!("{}{why}", yes(got)));
                    }
                }
            }
        }
    }
    if on_page {
        let f = s.page_facts().await?;
        let (url, title, text) = (f["url"].as_str().unwrap_or(""), f["title"].as_str().unwrap_or(""), f["text"].as_str().unwrap_or(""));
        let mut row = |ok: bool, what: &str, want: String, got: String| {
            rows.push((ok, if ok { format!("PASS page {what} {want}") } else { format!("FAIL page {what}: expected {want}, actual {got}") }));
        };
        if let Some(w) = args["url"].as_str() {
            row(url.contains(w), "url contains", q(w), q(url));
        }
        if let Some(w) = args["title"].as_str() {
            row(title.contains(w), "title contains", q(w), q(title));
        }
        if let Some(w) = args["has_text"].as_str() {
            let w = norm(w);
            row(text.contains(&w), "shows the text", q(&w), "(not found on the page)".into());
        }
        if let Some(w) = args["no_text"].as_str() {
            let w = norm(w);
            let at = text.find(&w);
            let near = at.map(|i| text[i.saturating_sub(30)..].chars().take(100).collect::<String>()).unwrap_or_default();
            row(at.is_none(), "does not show the text", q(&w), format!("found: …{}…", norm(&near)));
        }
    }
    let failed = rows.iter().filter(|(ok, _)| !ok).count();
    let head = if failed == 0 { format!("PASS: {} of {} checks", rows.len(), rows.len()) } else { format!("FAIL: {failed} of {} checks failed", rows.len()) };
    Ok(format!("{head}\n{}", rows.into_iter().map(|(_, l)| l).collect::<Vec<_>>().join("\n")))
}

/// What is wrong with clicking this element, from `diagnose`; None when nothing is.
pub(super) fn click_problem(d: &Value) -> Option<String> {
    let s = |k: &str| d[k].as_str().map(str::to_owned);
    let mut why: Vec<String> = Vec::new();
    if let Some(h) = s("hidden") {
        why.push(format!("it is hidden ({h})"));
    } else if d["sized"].as_bool() == Some(false) {
        why.push("it has no size (width or height is 0), so there is nothing to click on".into());
    } else if d["inView"].as_bool() == Some(false) {
        why.push(format!("it is outside the viewport {:?} even after scrolling to it (a clipped or hidden scroll container?)", d["rect"]));
    }
    if d["disabled"].as_bool() == Some(true) {
        why.push(match s("disabledBy") {
            Some(by) => format!("it is disabled by {by}"),
            None => "it is disabled".into(),
        });
    }
    if let Some(n) = s("noPointer") {
        why.push(format!("pointer-events:none on {n}, so mouse clicks pass through it"));
    }
    if let Some(c) = s("covered") {
        why.push(format!("{c} is on top of it at the click point {:?}, so the click lands there", d["point"]));
    }
    if why.is_empty() { None } else { Some(format!("[dev] this click probably did nothing useful: {}. Call inspect id for the details.", why.join("; "))) }
}

/// Outside dev mode: only the one reason a click goes astray that the page text cannot show,
/// something drawn on top of the element (a modal, a banner, a menu).
pub(super) fn covered_note(d: &Value) -> Option<String> {
    let c = d["covered"].as_str()?;
    Some(format!(
        "[this click landed on {c}, which covers the element, so the element itself was not clicked; close or dismiss that first (its own button, or press Escape)]"
    ))
}

/// The `inspect` tool: why an element behaves as it does for the mouse.
pub(super) async fn inspect(s: &mut Session, args: &Value) -> Result<String> {
    let Some(id) = args["id"].as_u64() else { bail!("missing integer `id`") };
    let d = s.diagnose(id as u32).await?;
    let st = &d["style"];
    let g = |k: &str| st[k].as_str().unwrap_or("").to_string();
    let mut out = format!(
        "{}\nbox: x={} y={} {}x{} px (viewport {}x{}){}\nstyle: display:{} visibility:{} opacity:{} pointer-events:{} position:{} z-index:{}\ndisabled: {}",
        d["what"].as_str().unwrap_or(""),
        d["rect"][0], d["rect"][1], d["rect"][2], d["rect"][3], d["viewport"][0], d["viewport"][1],
        if d["inView"].as_bool() == Some(true) { "" } else { " — outside the viewport" },
        g("display"), g("visibility"), g("opacity"), g("pointerEvents"), g("position"), g("zIndex"),
        d["disabledBy"].as_str().map(|b| format!("yes, by {b}")).unwrap_or_else(|| yes(d["disabled"].as_bool() == Some(true)).to_string()),
    );
    out += &format!("\ncovered by: {}", d["covered"].as_str().map(|c| format!("{c} at {:?}", d["point"])).unwrap_or_else(|| "nothing (it takes the click)".into()));
    if let Some(n) = d["noPointer"].as_str() {
        out += &format!("\npointer-events:none on: {n}");
    }
    if let Some(h) = d["hidden"].as_str() {
        out += &format!("\nhidden: {h}");
    }
    out += &match click_problem(&d) {
        Some(p) => format!("\nverdict: {}", p.trim_start_matches("[dev] ").split(". Call inspect").next().unwrap_or("")),
        None => "\nverdict: a click should reach it".to_string(),
    };
    Ok(out)
}

fn level_ok(filter: &str, c: &Console) -> bool {
    match filter {
        "error" => is_error(c),
        "warning" => is_error(c) || c.level == "warning",
        _ => true,
    }
}

/// The `console` tool: what the page printed and threw.
pub(super) fn console(s: &mut Session, args: &Value) -> String {
    let now = s.dev_seq();
    let since = if args["new"].as_bool() == Some(true) { s.console_at } else { 0 };
    s.console_at = now;
    let level = args["level"].as_str().unwrap_or("all");
    let contains = args["contains"].as_str().map(str::to_lowercase);
    let limit = args["limit"].as_u64().map(|n| n as usize).filter(|n| *n > 0).unwrap_or(LIST_DEFAULT);
    let all: Vec<Console> = s
        .dev_console(since)
        .into_iter()
        .filter(|c| c.seq <= now && level_ok(level, c))
        .filter(|c| contains.as_ref().is_none_or(|q| c.text.to_lowercase().contains(q) || c.at.to_lowercase().contains(q)))
        .collect();
    if all.is_empty() {
        return format!("no console messages{}", if since > 0 { " since the last call" } else { "" });
    }
    let skipped = all.len().saturating_sub(limit);
    let mut out: Vec<String> = Vec::new();
    for (c, n) in grouped(&all[skipped..], |c| format!("{}|{}|{}", c.level, c.text, c.at)) {
        let at = if c.at.is_empty() { String::new() } else { format!(" ({})", c.at) };
        out.push(format!("#{} {}: {}{at}{}", c.seq, c.level, c.text, times(n)));
    }
    let head = if skipped > 0 { format!("{} messages, the last {limit}:\n", all.len()) } else { format!("{} message{}:\n", all.len(), if all.len() == 1 { "" } else { "s" }) };
    format!("{head}{}", out.join("\n"))
}

fn secret(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(n.as_str(), "authorization" | "cookie" | "set-cookie" | "proxy-authorization" | "x-api-key")
        || ["token", "secret", "password", "api-key", "apikey"].iter().any(|w| n.contains(w))
}

fn header_lines(h: &[(String, String)]) -> String {
    if h.is_empty() {
        return "  (none)".into();
    }
    h.iter()
        .map(|(k, v)| {
            let v = if secret(k) { "<hidden>".to_string() } else if v.chars().count() > 160 { format!("{}…", v.chars().take(160).collect::<String>()) } else { v.clone() };
            format!("  {k}: {v}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `network` tool: the requests the page made, or one of them in full.
pub(super) async fn network(s: &mut Session, args: &Value) -> Result<String> {
    let page = s.dev_page_host();
    if let Some(n) = args["id"].as_u64() {
        let r = s.dev_net(0).into_iter().find(|r| r.seq == n).ok_or_else(|| anyhow!("no request #{n} on this tab; call network to list them"))?;
        let mut out = format!("#{} {} {}\nstatus: {}", r.seq, r.method, r.url, outcome(&r));
        if !r.mime.is_empty() {
            out += &format!("\ntype: {}", r.mime);
        }
        if let Some(ms) = r.ms {
            out += &format!("\ntime: {ms} ms");
        }
        if let Some(b) = r.bytes {
            out += &format!("\nsize: {}", size(b));
        }
        out += &format!("\nrequest headers:\n{}\nresponse headers:\n{}", header_lines(&r.req_headers), header_lines(&r.res_headers));
        let body = if r.error.is_some() || r.status.is_none() {
            "(no response body)".to_string()
        } else if !crate::dev::dev_host(crate::dev::url_host(&r.url)) {
            format!("(body hidden: {} is not one of your own hosts; list it in AIB_DEV_HOSTS to see it)", crate::dev::url_host(&r.url))
        } else {
            match s.dev_body(&r, BODY_MAX).await {
                Ok(b) if b.is_empty() => "(empty)".into(),
                Ok(b) => b,
                Err(e) => format!("(not available: {e})"),
            }
        };
        return Ok(format!("{out}\nbody:\n{body}"));
    }
    let now = s.dev_seq();
    let since = if args["new"].as_bool() == Some(true) { s.net_at } else { 0 };
    s.net_at = now;
    let only_failed = args["status"].as_str() == Some("failed");
    let contains = args["contains"].as_str().map(str::to_lowercase);
    let method = args["method"].as_str().map(str::to_uppercase);
    let kind = args["type"].as_str().map(str::to_lowercase);
    let limit = args["limit"].as_u64().map(|n| n as usize).filter(|n| *n > 0).unwrap_or(LIST_DEFAULT);
    let all: Vec<Req> = s
        .dev_net(since)
        .into_iter()
        .filter(|r| r.seq <= now)
        .filter(|r| !only_failed || r.failed())
        .filter(|r| contains.as_ref().is_none_or(|q| r.url.to_lowercase().contains(q)))
        .filter(|r| method.as_ref().is_none_or(|m| &r.method == m))
        .filter(|r| kind.as_ref().is_none_or(|k| r.kind.to_lowercase() == *k))
        .collect();
    if all.is_empty() {
        return Ok(format!("no requests{}", if since > 0 { " since the last call" } else { "" }));
    }
    let skipped = all.len().saturating_sub(limit);
    let failed = all.iter().filter(|r| r.failed()).count();
    let lines: Vec<String> = all[skipped..].iter().map(|r| format!("{}{}", if r.failed() { "!! " } else { "   " }, req_line(r, &page))).collect();
    let head = if skipped > 0 { format!("{} requests ({failed} failed), the last {limit}:", all.len()) } else { format!("{} request{} ({failed} failed):", all.len(), if all.len() == 1 { "" } else { "s" }) };
    Ok(format!("{head}\n{}\n(network id=N shows one in full)", lines.join("\n")))
}
