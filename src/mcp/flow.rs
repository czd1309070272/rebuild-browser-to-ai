//! Dev mode `export_test`: every action that worked is written down as Playwright code as it
//! happens, so a flow the AI explored once can be handed over as a regression test. Locators are
//! built from what the element is (test id, role and name, CSS path), never from the element ids
//! that change after every action.

use super::*;
use anyhow::bail;
use std::collections::BTreeMap;
use std::sync::Mutex;

struct Rec {
    open: bool,
    lines: Vec<String>,
}

struct Flow {
    steps: Vec<Rec>,
    /// options for `test.use({...})` (those that cannot change in the middle of a test)
    use_opts: BTreeMap<String, String>,
    /// locators that are a weak guess (CSS paths, names that are not unique), for the header
    fragile: Vec<String>,
    password: bool,
}

static FLOW: Mutex<Flow> = Mutex::new(Flow { steps: Vec::new(), use_opts: BTreeMap::new(), fragile: Vec::new(), password: false });

/// Tools whose steps are written down.
pub(super) fn wants(name: &str) -> bool {
    matches!(name, "open" | "click" | "type" | "select" | "upload" | "fill" | "check" | "wait_for" | "evaluate" | "emulate" | "click_at" | "tab" | "visual_diff")
}

/// A locator worked out before the action (the page changes under it), for one element.
#[derive(Default, Clone, Debug)]
pub(super) struct Loc {
    expr: String,
    tag: String,
    kind: String,
    password: bool,
    fragile: Option<String>,
}

#[derive(Default, Clone, Debug)]
pub(super) struct Pre {
    locs: Vec<Loc>,
}

pub(super) fn js_str(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\'' => o.push_str("\\'"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o.push('\'');
    o
}

fn re_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if "\\^$.*+?()[]{}|/".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

fn role_of_kind(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "button" => "button",
        "link" => "link",
        "input" => "textbox",
        "toggle" => "checkbox",
        "select" => "combobox",
        "tab" => "tab",
        "heading" => "heading",
        _ => return None,
    })
}

fn nth(e: String, t: &Value) -> String {
    match t["nth"].as_u64().filter(|n| *n >= 1) {
        Some(n) => format!("{e}.nth({})", n - 1),
        None => e,
    }
}

/// A locator for what the AI named with `target`.
pub(super) fn target_expr(t: &Value) -> String {
    // `within` scopes the search to the inside of a match of that selector
    let root = match t["within"].as_str().filter(|w| !w.trim().is_empty()) {
        Some(w) => format!("page.locator({})", js_str(w)),
        None => "page".to_string(),
    };
    let e = if let Some(v) = t["testid"].as_str() {
        format!("{root}.getByTestId({})", js_str(v))
    } else if let Some(c) = t["css"].as_str() {
        format!("{root}.locator({})", js_str(c))
    } else {
        let text = t["text"].as_str().filter(|x| !x.is_empty());
        match (t["role"].as_str().or_else(|| t["kind"].as_str().and_then(role_of_kind)), text) {
            (Some(r), Some(x)) => format!("{root}.getByRole({}, {{ name: {} }})", js_str(r), js_str(x)),
            (Some(r), None) => format!("{root}.getByRole({})", js_str(r)),
            (None, x) => format!("{root}.getByText({})", js_str(x.unwrap_or(""))),
        }
    };
    nth(e, t)
}

/// A locator from what the page says about an element, and a note when it is a weak one.
fn facts_loc(f: &Value) -> Loc {
    let tag = f["tag"].as_str().unwrap_or("").to_string();
    let password = f["password"].as_bool() == Some(true);
    let kind = f["type"].as_str().unwrap_or("").to_string();
    let mk = |expr: String, fragile: Option<String>| Loc { expr, tag: tag.clone(), kind: kind.clone(), password, fragile };
    let what = || format!("<{tag}{}>", f["name"].as_str().filter(|n| !n.is_empty()).map(|n| format!(" \"{n}\"")).unwrap_or_default());
    if let Some(t) = f["testid"].as_object() {
        let (attr, v) = (t["attr"].as_str().unwrap_or(""), t["value"].as_str().unwrap_or(""));
        if t["count"].as_u64() == Some(1) {
            return mk(
                if attr == "data-testid" { format!("page.getByTestId({})", js_str(v)) } else { format!("page.locator({})", js_str(&format!("[{attr}=\"{v}\"]"))) },
                None,
            );
        }
    }
    let role = f["role"].as_str().unwrap_or("");
    let name = f["name"].as_str().unwrap_or("");
    if !role.is_empty() && !name.is_empty() {
        let same = &f["same"];
        let base = format!("page.getByRole({}, {{ name: {} }})", js_str(role), js_str(name));
        return if same["count"].as_u64().unwrap_or(1) > 1 {
            mk(format!("{base}.nth({})", same["index"].as_u64().unwrap_or(0)), Some(format!("{} shares its role and name with {} others, picked by position", what(), same["count"].as_u64().unwrap_or(1) - 1)))
        } else {
            mk(base, None)
        };
    }
    if let Some(p) = f["placeholder"].as_str().filter(|p| !p.is_empty()) {
        return mk(format!("page.getByPlaceholder({})", js_str(p)), None);
    }
    if let (Some(id), Some(1)) = (f["id"].as_str().filter(|i| !i.is_empty()), f["idCount"].as_u64()) {
        // an id that looks generated (long digits, hashes) will not survive a rebuild
        let numbered = id.split(['-', '_']).any(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
        let generated = id.chars().filter(|c| c.is_ascii_digit()).count() >= 4 || id.contains(':') || numbered;
        return mk(format!("page.locator({})", js_str(&format!("[id=\"{id}\"]"))), generated.then(|| format!("{} is found by an id that looks generated: {id}", what())));
    }
    let css = f["css"].as_str().unwrap_or("");
    mk(format!("page.locator({})", js_str(css)), Some(format!("{} has no test id, role name or id; found by position: {css}", what())))
}

/// The element references of a call, in order: the one `id`/`target`, or one per `fill` field.
fn refs(name: &str, args: &Value) -> Vec<Value> {
    if name == "fill" {
        return args["fields"].as_array().into_iter().flatten().cloned().collect();
    }
    vec![args.clone()]
}

/// Before an action: a locator for each element it will touch.
pub(super) async fn pre(s: &mut Session, name: &str, args: &Value) -> Pre {
    if !matches!(name, "click" | "type" | "select" | "upload" | "fill" | "check") {
        return Pre::default();
    }
    let mut locs = Vec::new();
    for r in refs(name, args) {
        if let Some(t) = r.get("target").filter(|t| !t.is_null()) {
            // the AI's own words for the element are the locator; the element is still looked up
            // for what kind of thing it is (a password must never be written into a script)
            let mut loc = Loc { expr: target_expr(t), ..Default::default() };
            if let Ok(id) = s.resolve_target(t, true).await {
                if let Ok(f) = s.locator_facts(id).await {
                    let facts = facts_loc(&f);
                    loc.tag = facts.tag;
                    loc.kind = facts.kind;
                    loc.password = facts.password;
                }
            }
            locs.push(loc);
        } else if let Some(id) = r["id"].as_u64() {
            match s.locator_facts(id as u32).await {
                Ok(f) => locs.push(facts_loc(&f)),
                Err(_) => locs.push(Loc::default()),
            }
        } else {
            locs.push(Loc::default());
        }
    }
    Pre { locs }
}

fn mark_password(l: &Loc) -> bool {
    l.password
}

/// `expect` lines for the page itself (`has_text`, `no_text`, `url`, `title`).
fn page_expects(a: &Value, timeout: Option<u64>) -> Vec<String> {
    let opt = timeout.map(|t| format!(", {{ timeout: {t} }}")).unwrap_or_default();
    let opt1 = timeout.map(|t| format!("{{ timeout: {t} }}")).unwrap_or_default();
    let mut l = Vec::new();
    if let Some(t) = a["has_text"].as_str() {
        l.push(format!("await expect(page.locator('body')).toContainText({}{opt});", js_str(t)));
    }
    if let Some(t) = a["no_text"].as_str() {
        l.push(format!("await expect(page.locator('body')).not.toContainText({}{opt});", js_str(t)));
    }
    if let Some(u) = a["url"].as_str() {
        l.push(format!("await expect(page).toHaveURL(new RegExp({}){}{});", js_str(&re_escape(u)), if opt1.is_empty() { "" } else { ", " }, opt1));
    }
    if let Some(t) = a["title"].as_str() {
        l.push(format!("await expect(page).toHaveTitle(new RegExp({}){}{});", js_str(&re_escape(t)), if opt1.is_empty() { "" } else { ", " }, opt1));
    }
    l
}

/// `expect` lines for one element (`check` with an element).
fn element_expects(loc: &str, a: &Value) -> Vec<String> {
    let mut l = Vec::new();
    if let Some(t) = a["text"].as_str() {
        if a["exact"].as_bool() == Some(true) {
            l.push(format!("await expect({loc}).toHaveText({});", js_str(t)));
        } else {
            l.push(format!("await expect({loc}).toContainText({});", js_str(t)));
        }
    }
    if let Some(v) = a["value"].as_str() {
        l.push(format!("await expect({loc}).toHaveValue({});", js_str(v)));
    }
    if let Some(b) = a["checked"].as_bool() {
        l.push(format!("await expect({loc}).{}toBeChecked();", if b { "" } else { "not." }));
    }
    if let Some(b) = a["visible"].as_bool() {
        l.push(format!("await expect({loc}).{}();", if b { "toBeVisible" } else { "toBeHidden" }));
    }
    if let Some(b) = a["enabled"].as_bool() {
        l.push(format!("await expect({loc}).{}();", if b { "toBeEnabled" } else { "toBeDisabled" }));
    }
    if let Some(b) = a["focused"].as_bool() {
        l.push(format!("await expect({loc}).{}toBeFocused();", if b { "" } else { "not." }));
    }
    if let Some(b) = a["valid"].as_bool() {
        l.push(format!("expect(await {loc}.evaluate(e => e.checkValidity())).toBe({b});"));
    }
    l
}

fn wait_lines(a: &Value) -> Vec<String> {
    let timeout = a["timeout"].as_u64();
    let mut l = page_expects(a, timeout);
    if let Some(t) = a.get("target").filter(|t| !t.is_null()) {
        let loc = target_expr(t);
        let opt = timeout.map(|t| format!("{{ timeout: {t} }}")).unwrap_or_default();
        let m = match a["until"].as_str().unwrap_or("present") {
            "gone" => "not.toBeAttached",
            "visible" => "toBeVisible",
            "hidden" => "toBeHidden",
            "enabled" => "toBeEnabled",
            "disabled" => "toBeDisabled",
            _ => "toBeAttached",
        };
        l.push(format!("await expect({loc}).{m}({opt});"));
    }
    if a["network_idle"].as_bool() == Some(true) {
        l.push("await page.waitForLoadState('networkidle');".into());
    }
    if let Some(q) = a["quiet_ms"].as_u64() {
        l.push(format!("// aib: waited until the text stopped changing for {q} ms; assert the final text instead of a fixed wait"));
    }
    l
}

fn emulate_lines(a: &Value, use_opts: &mut BTreeMap<String, String>) -> Vec<String> {
    use crate::session::{net_preset, preset};
    let mut l = Vec::new();
    if a["reset"].as_bool() == Some(true) {
        use_opts.clear();
        l.push("await page.setViewportSize({ width: 1280, height: 800 });".into());
        l.push("await context.setOffline(false);".into());
        l.push("await page.emulateMedia({ colorScheme: null, reducedMotion: null });".into());
    }
    let size = match a["viewport"].as_str() {
        Some(name) => preset(name).map(|v| v.map(|v| (v.width, v.height, v.scale, v.mobile)).unwrap_or((1280, 800, 1.0, false))),
        None if !a["width"].is_null() => Some((a["width"].as_u64().unwrap_or(1280) as u32, a["height"].as_u64().unwrap_or(800) as u32, a["scale"].as_f64().unwrap_or(1.0), a["mobile"].as_bool().unwrap_or(false))),
        None => None,
    };
    if let Some((w, h, scale, mobile)) = size {
        l.push(format!("await page.setViewportSize({{ width: {w}, height: {h} }});"));
        for k in ["deviceScaleFactor", "isMobile", "hasTouch"] {
            use_opts.remove(k);
        }
        if mobile || scale != 1.0 {
            use_opts.insert("deviceScaleFactor".into(), format!("{scale}"));
            use_opts.insert("isMobile".into(), mobile.to_string());
            use_opts.insert("hasTouch".into(), mobile.to_string());
        }
    }
    if let Some(c) = a["color_scheme"].as_str() {
        l.push(format!("await page.emulateMedia({{ colorScheme: {} }});", if c == "auto" { "null".to_string() } else { js_str(c) }));
    }
    if let Some(m) = a["reduced_motion"].as_bool() {
        l.push(format!("await page.emulateMedia({{ reducedMotion: {} }});", if m { "'reduce'" } else { "'no-preference'" }));
    }
    let cdp = |l: &mut Vec<String>, method: &str, params: String| l.push(format!("await (await context.newCDPSession(page)).send('{method}', {params});"));
    if let Some(n) = a["network"].as_str() {
        match net_preset(n).flatten() {
            Some(n) if n.offline => l.push("await context.setOffline(true);".into()),
            Some(n) => {
                l.push("await context.setOffline(false);".into());
                cdp(&mut l, "Network.emulateNetworkConditions", format!("{{ offline: false, latency: {}, downloadThroughput: {}, uploadThroughput: {} }}", n.latency_ms, n.down_kbps * 125.0, n.up_kbps * 125.0));
            }
            None => {
                l.push("await context.setOffline(false);".into());
                cdp(&mut l, "Network.emulateNetworkConditions", "{ offline: false, latency: 0, downloadThroughput: -1, uploadThroughput: -1 }".into());
            }
        }
    } else if !a["latency_ms"].is_null() || !a["download_kbps"].is_null() || !a["upload_kbps"].is_null() {
        let (lat, down, up) = (a["latency_ms"].as_f64().unwrap_or(0.0), a["download_kbps"].as_f64().unwrap_or(0.0), a["upload_kbps"].as_f64().unwrap_or(0.0));
        let bps = |k: f64| if k > 0.0 { format!("{}", k * 125.0) } else { "-1".into() };
        cdp(&mut l, "Network.emulateNetworkConditions", format!("{{ offline: false, latency: {lat}, downloadThroughput: {}, uploadThroughput: {} }}", bps(down), bps(up)));
    }
    if let Some(c) = a["cpu_slowdown"].as_f64() {
        cdp(&mut l, "Emulation.setCPUThrottlingRate", format!("{{ rate: {c} }}"));
    }
    if let Some(g) = a.get("geolocation").filter(|g| !g.is_null()) {
        if g["off"].as_bool() == Some(true) {
            l.push("await context.setGeolocation(null);".into());
        } else {
            l.push("await context.grantPermissions(['geolocation']);".into());
            l.push(format!(
                "await context.setGeolocation({{ latitude: {}, longitude: {}, accuracy: {} }});",
                g["latitude"].as_f64().unwrap_or(0.0),
                g["longitude"].as_f64().unwrap_or(0.0),
                g["accuracy"].as_f64().unwrap_or(10.0)
            ));
        }
    }
    for (k, key) in [("timezone", "timezoneId"), ("locale", "locale")] {
        if let Some(v) = a[k].as_str() {
            if v == "auto" || v.trim().is_empty() {
                use_opts.remove(key);
            } else {
                use_opts.insert(key.into(), js_str(v.trim()));
                l.push(format!("// aib: {k} {v} is set for the whole test in test.use() above (it cannot change mid-test)"));
            }
        }
    }
    l
}

/// Write a successful call down. `out` is its reply (a `check` or `wait_for` is kept only if it passed).
pub(super) fn record(name: &str, args: &Value, out: &str, pre: &Pre) {
    if !wants(name) {
        return;
    }
    let mut f = FLOW.lock().unwrap();
    let mut lines: Vec<String> = Vec::new();
    let mut open = false;
    let mut fragile: Vec<String> = Vec::new();
    let mut password = false;
    let loc = |i: usize| -> String { pre.locs.get(i).map(|l| l.expr.clone()).filter(|e| !e.is_empty()).unwrap_or_else(|| "page.locator('body') /* aib: element not found */".into()) };
    let note_loc = |i: usize, fragile: &mut Vec<String>, password: &mut bool| {
        if let Some(l) = pre.locs.get(i) {
            if let Some(w) = &l.fragile {
                fragile.push(w.clone());
            }
            if mark_password(l) {
                *password = true;
            }
        }
    };
    match name {
        "open" => {
            open = true;
            lines.push(format!("await page.goto({});", js_str(args["url"].as_str().unwrap_or(""))));
        }
        "click" => {
            note_loc(0, &mut fragile, &mut password);
            lines.push(format!("await {}.click();", loc(0)));
        }
        "type" => {
            note_loc(0, &mut fragile, &mut password);
            let l = pre.locs.first();
            let secret = l.is_some_and(mark_password);
            let text = if secret { "process.env.TEST_PASSWORD ?? ''".to_string() } else { js_str(args["text"].as_str().unwrap_or("")) };
            lines.push(format!("await {}.fill({text});", loc(0)));
            if args["submit"].as_bool() == Some(true) {
                lines.push(format!("await {}.press('Enter');", loc(0)));
            }
        }
        "select" => {
            note_loc(0, &mut fragile, &mut password);
            lines.push(format!("await {}.selectOption({});", loc(0), js_str(args["value"].as_str().unwrap_or(""))));
        }
        "upload" => {
            note_loc(0, &mut fragile, &mut password);
            let paths: Vec<String> = args["paths"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(js_str)).collect();
            lines.push(format!("await {}.setInputFiles([{}]); // aib: use paths that exist where the test runs", loc(0), paths.join(", ")));
        }
        "fill" => {
            for (i, fld) in args["fields"].as_array().into_iter().flatten().enumerate() {
                note_loc(i, &mut fragile, &mut password);
                let l = pre.locs.get(i);
                let secret = l.is_some_and(mark_password);
                let tag = l.map(|l| l.tag.as_str()).unwrap_or("");
                let kind = l.map(|l| l.kind.as_str()).unwrap_or("");
                let v = &fld["value"];
                let code = if let Some(b) = v.as_bool() {
                    format!("await {}.setChecked({b});", loc(i))
                } else if let Some(arr) = v.as_array() {
                    format!("await {}.selectOption([{}]);", loc(i), arr.iter().filter_map(|x| x.as_str().map(js_str)).collect::<Vec<_>>().join(", "))
                } else {
                    let s = v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string());
                    if tag == "select" {
                        format!("await {}.selectOption({});", loc(i), js_str(&s))
                    } else if matches!(kind, "checkbox" | "radio") {
                        format!("await {}.check();", loc(i))
                    } else if secret {
                        format!("await {}.fill(process.env.TEST_PASSWORD ?? '');", loc(i))
                    } else {
                        format!("await {}.fill({});", loc(i), js_str(&s))
                    }
                };
                lines.push(code);
            }
        }
        "check" => {
            if !out.starts_with("PASS") {
                return;
            }
            note_loc(0, &mut fragile, &mut password);
            lines.extend(page_expects(args, None));
            let on_element = ["text", "value", "checked", "visible", "enabled", "focused", "valid"].iter().any(|k| !args[k].is_null());
            if on_element {
                lines.extend(element_expects(&loc(0), args));
            }
        }
        "wait_for" => {
            if !out.starts_with("PASS") {
                return;
            }
            lines = wait_lines(args);
        }
        "visual_diff" => {
            if !out.starts_with("PASS") {
                return;
            }
            let ratio = args["max_diff_percent"].as_f64().unwrap_or(0.0) / 100.0;
            let full = if args["full_page"].as_bool() == Some(true) { "fullPage: true" } else { "" };
            let opts = [full.to_string(), if ratio > 0.0 { format!("maxDiffPixelRatio: {ratio}") } else { String::new() }].into_iter().filter(|o| !o.is_empty()).collect::<Vec<_>>().join(", ");
            lines.push("// aib: the first run writes the picture; keep it with `npx playwright test --update-snapshots`".into());
            lines.push(format!("await expect(page).toHaveScreenshot({}{});", js_str(&format!("{}.png", args["name"].as_str().unwrap_or("page"))), if opts.is_empty() { String::new() } else { format!(", {{ {opts} }}") }));
        }
        "evaluate" => {
            let first = args["expression"].as_str().unwrap_or("").lines().next().unwrap_or("");
            lines.push(format!("// aib: evaluate (read only, not replayed): {}", first.chars().take(120).collect::<String>()));
        }
        "emulate" => {
            lines = emulate_lines(args, &mut f.use_opts);
        }
        "click_at" => {
            lines.push(format!("// aib: click_at ({}, {}) cannot be replayed reliably; click the element by what it is", args["x"], args["y"]));
        }
        "tab" => match args["action"].as_str().unwrap_or("") {
            "switch" | "close" => lines.push(format!("// aib: tab {} {} (not replayed)", args["action"].as_str().unwrap_or(""), args["index"])),
            _ => return,
        },
        _ => return,
    }
    if lines.is_empty() {
        return;
    }
    f.fragile.extend(fragile);
    f.password |= password;
    f.steps.push(Rec { open, lines });
}

/// Start over: nothing recorded.
pub(super) fn clear() {
    let mut f = FLOW.lock().unwrap();
    f.steps.clear();
    f.use_opts.clear();
    f.fragile.clear();
    f.password = false;
}

/// Where a test may be saved: a relative `.ts` path inside the folder aib runs in, nothing that
/// climbs out of it and no hidden files.
fn save_path(p: &str) -> Result<std::path::PathBuf> {
    let path = std::path::Path::new(p);
    let plain = path.components().all(|c| matches!(c, std::path::Component::Normal(n) if !n.to_string_lossy().starts_with('.')));
    if path.is_absolute() || !plain || !(p.ends_with(".spec.ts") || p.ends_with(".test.ts")) {
        bail!("save_to must be a relative path inside the current folder, ending in .spec.ts or .test.ts (like tests/login.spec.ts), got {p:?}");
    }
    Ok(path.to_path_buf())
}

/// The recorded flow as a Playwright test.
pub(super) fn export(args: &Value) -> Result<String> {
    let name = args["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("recorded flow");
    let from_last = match args["from"].as_str().unwrap_or("start") {
        "start" => false,
        "last_open" => true,
        other => bail!("from must be start or last_open, got {other:?}"),
    };
    let base = args["base_url"].as_str().map(|b| b.trim_end_matches('/').to_string()).filter(|b| !b.is_empty());
    let out = {
        let f = FLOW.lock().unwrap();
        if f.steps.is_empty() {
            bail!("nothing recorded yet: open a page and act on it first (open, click, type, check, wait_for ...)");
        }
        let start = if from_last { f.steps.iter().rposition(|s| s.open).unwrap_or(0) } else { 0 };
        let steps = &f.steps[start..];
        let mut body: Vec<String> = Vec::new();
        for s in steps {
            for l in &s.lines {
                let l = match (&base, l.strip_prefix("await page.goto(")) {
                    (Some(b), Some(rest)) => {
                        let url = rest.trim_start_matches('\'');
                        match url.strip_prefix(b.as_str()) {
                            Some(p) => {
                                let p = p.split("');").next().unwrap_or("");
                                format!("await page.goto('{}');", if p.is_empty() { "/" } else { p })
                            }
                            None => l.clone(),
                        }
                    }
                    _ => l.clone(),
                };
                body.push(l);
            }
        }
        let mut head = vec![
            "// Generated by aib from a recorded session. Locators come from what each element is (test id,".to_string(),
            "// role and name); review them before committing, and run it with `npx playwright test`.".to_string(),
        ];
        let mut seen: Vec<&String> = Vec::new();
        for w in &f.fragile {
            if !seen.contains(&w) {
                seen.push(w);
            }
        }
        if !seen.is_empty() {
            head.push("//".into());
            head.push("// Weak locators (a test id or a role-and-name would hold up better):".into());
            for w in seen.iter().take(10) {
                head.push(format!("//  - {w}"));
            }
        }
        if f.password {
            head.push("//".into());
            head.push("// A password field was filled: the script reads it from the TEST_PASSWORD environment variable.".into());
        }
        let mut s = head.join("\n");
        s.push_str("\nimport { test, expect } from '@playwright/test';\n\n");
        let mut uses: Vec<String> = f.use_opts.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        if let Some(b) = &base {
            uses.insert(0, format!("baseURL: {}", js_str(b)));
        }
        if !uses.is_empty() {
            s.push_str(&format!("test.use({{ {} }});\n\n", uses.join(", ")));
        }
        s.push_str(&format!("test({}, async ({{ page, context }}) => {{\n", js_str(name)));
        for l in &body {
            s.push_str(&format!("  {l}\n"));
        }
        s.push_str("});\n");
        let asserts = body.iter().filter(|l| l.contains("expect(")).count();
        let acts = body.len() - asserts;
        let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        s.push_str(&format!("\n// {} and {} recorded{}\n", plural(acts, "action"), plural(asserts, "assertion"), if start > 0 { " (from the last open)" } else { "" }));
        s
    };
    let reply = match args["save_to"].as_str().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => {
            let path = save_path(p)?;
            if path.exists() && args["overwrite"].as_bool() != Some(true) {
                bail!("{} already exists: choose another save_to, or pass overwrite=true to replace it", path.display());
            }
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir).map_err(|e| anyhow!("cannot create {}: {e}", dir.display()))?;
            }
            std::fs::write(&path, &out).map_err(|e| anyhow!("cannot write {}: {e}", path.display()))?;
            format!("Saved the Playwright test to {} ({} lines). Run it with `npx playwright test {}`.", path.display(), out.lines().count(), path.display())
        }
        // in a fence, so it can be saved as it is (the reply ends with a timing line of its own)
        None => format!("Playwright test, ready to save as a .spec.ts file:\n\n```ts\n{out}```"),
    };
    if args["clear"].as_bool() == Some(true) {
        clear();
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_are_escaped() {
        assert_eq!(js_str("it's"), "'it\\'s'");
        assert_eq!(js_str("a\\b\nc"), "'a\\\\b\\nc'");
        assert_eq!(re_escape("a.b/c?"), "a\\.b\\/c\\?");
    }

    #[test]
    fn targets_become_locators() {
        assert_eq!(target_expr(&json!({"testid": "go"})), "page.getByTestId('go')");
        assert_eq!(target_expr(&json!({"css": "li > a", "nth": 2})), "page.locator('li > a').nth(1)");
        assert_eq!(target_expr(&json!({"text": "Save", "kind": "button"})), "page.getByRole('button', { name: 'Save' })");
        assert_eq!(target_expr(&json!({"text": "Hello"})), "page.getByText('Hello')");
    }

    #[test]
    fn facts_prefer_a_test_id_then_role_and_name_then_a_path() {
        let l = facts_loc(&json!({"tag": "button", "role": "button", "name": "Save", "testid": {"attr": "data-testid", "value": "save", "count": 1}, "same": {"count": 1, "index": 0}}));
        assert_eq!(l.expr, "page.getByTestId('save')");
        assert!(l.fragile.is_none());
        let l = facts_loc(&json!({"tag": "button", "role": "button", "name": "Save", "same": {"count": 1, "index": 0}}));
        assert_eq!(l.expr, "page.getByRole('button', { name: 'Save' })");
        let l = facts_loc(&json!({"tag": "button", "role": "button", "name": "Delete", "same": {"count": 3, "index": 1}}));
        assert!(l.expr.ends_with(".nth(1)") && l.fragile.is_some());
        let l = facts_loc(&json!({"tag": "div", "role": "", "name": "", "id": "", "idCount": 0, "css": "main > div:nth-of-type(2)"}));
        assert_eq!(l.expr, "page.locator('main > div:nth-of-type(2)')");
        assert!(l.fragile.unwrap().contains("by position"));
        let l = facts_loc(&json!({"tag": "div", "id": "react-select-3-input", "idCount": 1, "role": "", "name": ""}));
        assert!(l.fragile.is_some());
        let l = facts_loc(&json!({"tag": "span", "testid": {"attr": "data-cy", "value": "x", "count": 1}}));
        assert_eq!(l.expr, "page.locator('[data-cy=\"x\"]')");
    }

    #[test]
    fn checks_become_expectations() {
        let l = element_expects("page.getByTestId('e')", &json!({"value": "a@b.co", "enabled": false, "valid": true, "text": "Hi", "exact": true}));
        assert!(l.iter().any(|x| x.contains("toHaveValue('a@b.co')")));
        assert!(l.iter().any(|x| x.contains("toBeDisabled()")));
        assert!(l.iter().any(|x| x.contains("checkValidity()") && x.ends_with("toBe(true);")));
        assert!(l.iter().any(|x| x.contains("toHaveText('Hi')")));
        let p = page_expects(&json!({"has_text": "Welcome", "no_text": "Error", "url": "/done?x", "title": "Home"}), None);
        assert_eq!(p.len(), 4);
        assert!(p[0].contains("toContainText('Welcome')") && p[1].contains("not.toContainText"));
        assert!(p[2].contains("RegExp('\\\\/done\\\\?x')"));
    }

    #[test]
    fn waits_become_retrying_expectations() {
        let l = wait_lines(&json!({"has_text": "Ready", "timeout": 3000, "target": {"css": "#a"}, "until": "gone", "network_idle": true, "quiet_ms": 300}));
        assert!(l[0].contains("toContainText('Ready', { timeout: 3000 })"));
        assert!(l.iter().any(|x| x.contains("page.locator('#a')") && x.contains("not.toBeAttached")));
        assert!(l.iter().any(|x| x.contains("networkidle")));
        assert!(l.iter().any(|x| x.starts_with("// aib: waited")));
    }

    #[test]
    fn emulation_becomes_playwright_settings() {
        let mut u = BTreeMap::new();
        let l = emulate_lines(&json!({"viewport": "mobile", "color_scheme": "dark", "network": "offline", "timezone": "Asia/Tokyo"}), &mut u);
        assert!(l.iter().any(|x| x.contains("setViewportSize({ width: 375, height: 812 })")));
        assert!(l.iter().any(|x| x.contains("colorScheme: 'dark'")));
        assert!(l.iter().any(|x| x.contains("setOffline(true)")));
        assert_eq!(u.get("timezoneId").map(String::as_str), Some("'Asia/Tokyo'"));
        assert_eq!(u.get("isMobile").map(String::as_str), Some("true"));
        let l = emulate_lines(&json!({"network": "slow-3g"}), &mut u);
        assert!(l.iter().any(|x| x.contains("latency: 400") && x.contains("downloadThroughput: 50000")));
        emulate_lines(&json!({"reset": true}), &mut u);
        assert!(u.is_empty());
    }
}
