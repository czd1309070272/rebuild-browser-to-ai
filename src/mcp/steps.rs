//! Dev mode `steps`: a list of tool calls run in one round trip. It stops at the first one that
//! fails and says which; only the last step (or the failing one) shows the page in full, the
//! others get one line, so a ten-step flow costs about what one step does.

use super::*;
use anyhow::bail;

pub(super) const MAX_STEPS: usize = 30;
/// Longest a whole batch may take (one step alone is still held to `CALL_CAP`).
pub(super) const STEPS_CAP: Duration = Duration::from_secs(180);

/// Tools that make no sense inside a batch: a batch is text only and nobody is there to hand over to.
const NOT_IN_STEPS: [&str; 5] = ["steps", "screenshot", "click_at", "handoff", "evidence"];

/// Tools whose reply is a verdict, not a page: shown in full when they fail.
fn is_verdict(tool: &str) -> bool {
    matches!(tool, "check" | "wait_for" | "visual_diff")
}

fn failed_verdict(tool: &str, out: &str) -> bool {
    is_verdict(tool) && (out.starts_with("FAIL") || out.starts_with("TIMEOUT") || out.starts_with("DIFF"))
}

/// The arguments of a step as a short line: `{"target":{"text":"Save"}}`.
fn what(args: &Value) -> String {
    let mut a = args.clone();
    if let Some(o) = a.as_object_mut() {
        o.remove("tool");
    }
    let s = a.to_string();
    let s = if s == "{}" { String::new() } else { format!(" {s}") };
    if s.chars().count() > 100 { format!("{}…", s.chars().take(100).collect::<String>()) } else { s }
}

/// One line for a step that is not the last: what it landed on, plus whatever deserves attention
/// (notes before the page, a click that did nothing, errors the page threw). A clean receipt is left out.
fn brief(tool: &str, out: &str) -> String {
    if is_verdict(tool) {
        // PASS: the head line; the receipt only when it found something
        let mut keep: Vec<&str> = vec![out.lines().next().unwrap_or("")];
        keep.extend(attention(out));
        return keep.join("\n");
    }
    let lines: Vec<&str> = out.lines().collect();
    let Some(h) = lines.iter().position(|l| l.starts_with("# ")) else {
        // not a page (tab list, console, network, inspect, evaluate ...): short enough to show, cut if not
        let body = out.find("\n\n[dev] no new errors").map_or(out, |i| &out[..i]);
        return cut(body, 400);
    };
    let mut keep: Vec<String> = Vec::new();
    for l in &lines[..h] {
        // (the login-form hint repeats on every page of a flow with a form; the end of the reply has it once)
        if !l.trim().is_empty() && !l.starts_with("?? ") {
            keep.push(l.to_string());
        }
    }
    let title = lines[h].trim_start_matches("# ").trim();
    let url = lines.get(h + 1).copied().unwrap_or("");
    keep.push(format!("→ {title} — {url}"));
    keep.extend(attention(out).into_iter().map(str::to_owned));
    keep.join("\n")
}

/// The `[dev]` blocks of a reply that report a problem; "no new errors" is not one.
fn attention(out: &str) -> Vec<&str> {
    let mut res: Vec<&str> = Vec::new();
    let mut on = false;
    for l in out.lines() {
        if l.starts_with("[dev]") {
            on = !l.starts_with("[dev] no new errors");
            if on {
                res.push(l);
            }
        } else if on && (l.starts_with("  ") || l.starts_with("(+")) {
            res.push(l);
        } else {
            on = false;
        }
    }
    res
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.to_string() }
}

/// Checks the whole list before anything runs, so a typo in step 7 does not leave 6 steps done.
fn parse(args: &Value) -> Result<Vec<(String, Value)>> {
    let list = args["steps"].as_array().ok_or_else(|| anyhow!("missing `steps` (array of {{tool, ...that tool's arguments}})"))?;
    if list.is_empty() {
        bail!("`steps` is empty");
    }
    if list.len() > MAX_STEPS {
        bail!("{} steps is too many for one call (at most {MAX_STEPS}); split them", list.len());
    }
    let known: Vec<String> = tools().as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(str::to_owned)).collect();
    let mut out = Vec::new();
    for (i, st) in list.iter().enumerate() {
        let n = i + 1;
        let tool = st["tool"].as_str().ok_or_else(|| anyhow!("step {n}: missing `tool` (the name of the tool to call)"))?;
        if NOT_IN_STEPS.contains(&tool) {
            bail!("step {n}: `{tool}` cannot be used inside steps");
        }
        if !known.iter().any(|k| k == tool) {
            bail!("step {n}: unknown tool {tool:?}");
        }
        let mut a = st.clone();
        a.as_object_mut().map(|o| o.remove("tool"));
        out.push((tool.to_string(), a));
    }
    Ok(out)
}

pub(super) async fn run(session: &mut Option<Session>, args: &Value) -> Result<String> {
    if !crate::dev::enabled() {
        bail!("steps is not available here: it needs development mode (AIB_DEV=1)");
    }
    let list = parse(args)?;
    let total = list.len();
    let started = Instant::now();
    let mut lines: Vec<String> = Vec::new();
    let mut last_out = String::new();
    let mut stop: Option<(usize, String, bool)> = None; // (step, why, whether the reply is a page)

    for (i, (tool, a)) in list.iter().enumerate() {
        let n = i + 1;
        let left = STEPS_CAP.saturating_sub(started.elapsed());
        if left < Duration::from_secs(1) {
            stop = Some((n, format!("the batch used up its {} s; run the rest in another call", STEPS_CAP.as_secs()), false));
            break;
        }
        let cap = left.min(CALL_CAP);
        let label = format!("{n} {tool}{}", what(a));
        let res = match tokio::time::timeout(cap, call_one(session, tool, a)).await {
            Ok(r) => r,
            Err(_) => Err(anyhow!("did not finish within {} s and was abandoned", cap.as_secs())),
        };
        // a frozen page ends the batch: serve() restarts the browser after this call
        let frozen = session.as_ref().is_some_and(|s| s.stalled());
        match res {
            Err(e) => {
                lines.push(format!("✗ {label}\n    {}", e.to_string().replace('\n', "\n    ")));
                stop = Some((n, "error".into(), frozen));
                break;
            }
            Ok(out) if failed_verdict(tool, &out) => {
                lines.push(format!("✗ {label}"));
                last_out = out;
                stop = Some((n, "verdict".into(), frozen));
                break;
            }
            Ok(out) => {
                if n == total {
                    lines.push(format!("✓ {label}"));
                    last_out = out;
                } else {
                    let b = brief(tool, &out).replace('\n', "\n    ");
                    lines.push(format!("✓ {label}\n    {b}"));
                }
            }
        }
    }

    let done = lines.iter().filter(|l| l.starts_with('✓')).count();
    let mut head = match &stop {
        None => format!("DONE: {done} of {total} steps"),
        Some((n, _, _)) => format!("STOPPED at step {n} of {total} ({done} done)"),
    };
    if let Some((_, why, _)) = &stop {
        if why != "error" && why != "verdict" {
            head = format!("{head}: {why}");
        }
    }
    let mut res = format!("{head}\n{}", lines.join("\n"));
    match &stop {
        None => {
            // the last step's reply in full: the page the flow ended on
            if !last_out.is_empty() {
                res = format!("{res}\n\n{last_out}");
            }
        }
        Some((_, why, frozen)) => {
            if why == "verdict" {
                res = format!("{res}\n\n{last_out}");
            }
            if let Some((n, _, _)) = stop.as_ref().filter(|(n, _, _)| *n < total) {
                let rest = if n + 1 == total { format!("step {total}") } else { format!("steps {}–{total}", n + 1) };
                res = format!("{res}\n({rest} not run)");
            }
            // what the page looks like where it stopped, so no one has to ask
            if !*frozen && session.as_ref().is_some_and(|s| s.last.is_some()) {
                if let Ok(page) = call_one(session, "read", &json!({})).await {
                    res = format!("{res}\n\nThe page now:\n{page}");
                }
            }
        }
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_receipt_is_not_attention() {
        assert!(attention("x\n\n[dev] no new errors (3 requests)").is_empty());
    }

    #[test]
    fn an_error_receipt_is_kept_with_its_lines() {
        let out = "# T\nhttp://x/\n- a\n\n[dev] 1 failed request since the last reply:\n  !! POST /api → 500\n  (+2 more: call console / network)";
        let a = attention(out);
        assert_eq!(a.len(), 3, "{a:?}");
        assert!(a[1].contains("500"));
    }

    #[test]
    fn brief_gives_title_and_url_not_the_page() {
        let out = "(target {\"text\":\"Save\"} → [3 button: Save])\n# Title\nhttp://x/a\n- long\n- page\n\n[dev] no new errors (2 requests)";
        let b = brief("click", out);
        assert!(b.contains("→ Title — http://x/a"));
        assert!(b.contains("target"));
        assert!(!b.contains("long"));
        assert!(!b.contains("no new errors"));
    }

    #[test]
    fn a_passing_check_is_its_head_line() {
        let b = brief("check", "PASS: 2 of 2 checks\nPASS page url contains \"x\"\nPASS element 3 text contains \"y\"");
        assert_eq!(b, "PASS: 2 of 2 checks");
    }

    #[test]
    fn verdicts_that_fail_are_failures() {
        assert!(failed_verdict("check", "FAIL: 1 of 2 checks failed"));
        assert!(failed_verdict("wait_for", "TIMEOUT after 500 ms: 1 of 1 conditions still not met"));
        assert!(!failed_verdict("check", "PASS: 1 of 1 checks"));
        assert!(!failed_verdict("click", "FAIL"));
    }

    #[test]
    fn the_list_is_checked_before_anything_runs() {
        let e = |v: Value| parse(&v).unwrap_err().to_string();
        assert!(e(json!({})).contains("missing `steps`"));
        assert!(e(json!({"steps": []})).contains("empty"));
        assert!(e(json!({"steps": [{"url": "x"}]})).contains("step 1: missing `tool`"));
        assert!(e(json!({"steps": [{"tool": "steps"}]})).contains("cannot be used"));
        assert!(e(json!({"steps": [{"tool": "screenshot"}]})).contains("cannot be used"));
        assert!(e(json!({"steps": [{"tool": "nope"}]})).contains("unknown tool"));
        let many: Vec<Value> = (0..31).map(|_| json!({"tool": "read"})).collect();
        assert!(e(json!({"steps": many})).contains("too many"));
    }
}
