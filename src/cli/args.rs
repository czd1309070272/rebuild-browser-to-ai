//! From a command line to a tool call: which options each command takes, and the arguments they
//! make. Nothing here touches the browser.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const COMMANDS: &[&str] = &[
    "open", "read", "find", "outline", "expand", "extract", "click", "click-at", "type", "press", "select", "fill", "upload", "scroll", "tab", "handoff",
    "resume", "screenshot", "media", "remember", "recall", "forget", "forget-site", "console", "network", "check", "wait-for", "steps", "evaluate", "emulate", "storage", "perf", "a11y",
    "visual-diff", "export-test", "inspect", "evidence", "status", "stop", "qr-handoff", "serve", "remote", "daemon", "help",
];

/// Tools only development mode (`AIB_DEV=1`) provides.
pub const DEV_TOOLS: &[&str] = &[
    "console", "network", "check", "wait_for", "steps", "evaluate", "emulate", "storage", "perf", "a11y", "visual_diff", "export_test", "inspect",
];

/// What a command line may ask the daemon for.
pub const TOOLS: &[&str] = &[
    "open", "read", "find", "outline", "expand", "extract", "click", "click_at", "type", "press", "select", "fill", "upload", "scroll", "tab", "handoff",
    "resume", "screenshot", "media", "remember", "recall", "forget", "forget_site", "console", "network", "check", "wait_for", "steps", "evaluate", "emulate", "storage", "perf", "a11y",
    "visual_diff", "export_test", "inspect", "evidence",
];

pub fn is_command(a: &str) -> bool {
    COMMANDS.contains(&a)
}

pub fn is_dev_command(cmd: &str) -> bool {
    DEV_TOOLS.contains(&cmd.replace('-', "_").as_str())
}

/// True when the arguments name an element by what it is (a dev-mode feature of several tools).
pub fn uses_target(args: &Value) -> bool {
    args.get("target").is_some_and(|t| !t.is_null()) || args["fields"].as_array().is_some_and(|f| f.iter().any(|f| f.get("target").is_some_and(|t| !t.is_null())))
}

pub const HELP: &str = "aib: an AI-only browser. Commands (each prints the page as text; ids like [12 ...] are used by click/type/select):
  aib plugin help                 local plugin lifecycle and verification

  aib open <url>                  open a page
  aib read [--page N] [--section N] [--fresh]
  --after-read on click/click-at/type/press/select/fill/upload returns a fresh page with the action.
  aib find <text>                 only the lines of the page that contain it
  aib outline                     the page's headings, numbered
  aib expand <region>             show a collapsed region
  aib extract <id> [--page N]     a table's rows and columns, not plain text (id from read/open/find)
  aib click <id>
  aib type <id> <text> [--submit] replace a field's value (`-` as text reads stdin)
  aib select <id> <option>
  aib fill <id>=<text> ...        several fields at once; <id>:=<json> for true/false/lists (5:=true)
  aib upload <id> <file> ...
  aib press <key> [--id N]        press a key on the focused element (or on element N): Enter, Escape, Tab, ArrowDown, Control+a ...
  aib scroll [down|up|top|bottom] [screens] [--id N]   --id: scroll the box element N is in (a terms text, a list), not the page
  aib tab list | switch <n> | close <n>
  aib remember <name> [--id N] [--note TEXT]   save how to find an element again, and/or a note of experience, for this site
  aib recall [<name>]             read it back (without a name: everything remembered for this site)
  aib forget <name> | aib forget-site           delete one site memory, or everything remembered for this site
  aib handoff | resume            give the page to the user (login, verification), take it back
  aib qr-handoff [--port N] [--ttl SECONDS] [--success-path /PATH]   show the current login QR on a temporary local link
  aib qr-handoff stop             revoke the link and clear the current image
  aib screenshot [id] [--grid] [--no-marks] [--viewport-only]   saved as a file (needs AIB_VISION=1)
  aib screenshot [id] --image-stdout   write JPEG bytes to stdout without saving (local CLI)
  aib media [--kind image|video|audio|track] [--contains T] [--limit N]   the page's pictures, videos, sounds with addresses
  aib media --kind image --contains <exact label> --image-stdout   pipe one visible PNG or JPEG without saving (local CLI)
  aib media --save-to <folder> [--pick 1,3-5] [--max-mb N] [--size large|shown]   write them into a folder (only when asked to);
                                  a thumbnail whose big picture the page names is saved as the big one unless --size shown
  aib click-at <x> <y> [--id N]   click a point (needs AIB_VISION=1)
  aib evidence [on|off|status]    the evidence trail: a screenshot and a log line per step, saved locally by default
  aib evidence list [TASK_ID]     latest 40 browser runs, or image IDs within one run
  aib evidence get IMAGE_ID [--json]   save one JPEG locally, or return JSON with base64
  aib status | aib stop [--all]   running sessions; close a session's browser
  aib serve [--listen ADDR:PORT] [--token T] [--allow private|any|NETS] [--start|--install|--uninstall|--show|--regen-token]
                                  on a computer you want to control from elsewhere: the small server (default 0.0.0.0:7799, token required)
  aib remote add <name> <host[:port]> <token> | discover [--json] | pair <name> <host:port> <token> [device-id] | list | remove <name> | ping <name>   the computers this one may control
  aib remote proxy NAME SSH_CONFIG SSH_ALIAS REMOTE_NAME WINDOWS_EXE WINDOWS_HOME   read-only via paired Windows CLI
  aib remote tunnel NAME LAN_CONFIG LAN_ALIAS WAN_CONFIG WAN_ALIAS [PORT] | status | pause | resume | reconnect | off
  --remote NAME (or AIB_REMOTE)   run any command on that computer's browsers: aib --remote pc2 open <url>; aib mcp --remote pc2

Development mode (the session must be started with AIB_DEV=1; for testing your own web app):
  aib console [--level error|warning|all] [--contains T] [--new] [--limit N]
  aib network [<request>] [--status failed|all] [--contains T] [--method M] [--type T] [--new] [--limit N]
  aib check [<id>] [--shows T [--exact]] [--value V] [--checked|--visible|--enabled|--focused|--valid true|false]
            [--url T] [--title T] [--has-text T] [--no-text T]      PASS/FAIL without a picture
  aib wait-for [--has-text T] [--no-text T] [--url T] [--title T] [--quiet-ms N] [--network-idle] [--timeout MS]
            [element options --until present|gone|visible|hidden|enabled|disabled]
  aib inspect [<id>]              why an element does or does not take a click
  aib evaluate <js> [--timeout MS] [--max-chars N]     your own hosts only (`-` reads stdin)
  aib steps '<json array>'        several calls in one go: [{\"tool\":\"click\",\"text\":\"Save\"}] (`-` reads stdin)
  aib emulate [--viewport mobile|tablet|laptop|desktop] [--width N --height N --scale F --mobile true|false]
            [--color-scheme light|dark|auto] [--reduced-motion true|false] [--network offline|slow-3g|fast-3g|4g|none]
            [--latency-ms N --download-kbps N --upload-kbps N] [--cpu-slowdown N]
            [--geolocation LAT,LON[,ACCURACY]|off] [--timezone T] [--locale L] [--reset]
  aib storage [--kind all|cookies|local|session|indexeddb|caches] [--contains T] [--reveal]
  aib perf | aib a11y
  aib visual-diff <name> [--save] [--full-page] [--threshold N] [--max-diff-percent F]   (needs AIB_VISION=1)
  aib export-test [--name T] [--from start|last_open] [--base-url U] [--save-to tests/x.spec.ts [--overwrite]] [--clear]
In development mode an element can be named by what it is instead of by id: click, type, select, upload, inspect, check,
wait-for and fill take --testid X | --css X | --text X | --role X [--kind K] [--nth N] [--within CSS], and then no id is given:
  aib click --text Save        aib type \"me@example.com\" --role textbox --text Email --submit
  aib fill --fields '[{\"target\":{\"text\":\"Email\"},\"value\":\"me@example.com\"}]'

Options: --session NAME (or AIB_SESSION; each session has its own browser), --budget N (characters per page of output), --remote NAME.
The browser stays open between commands and closes after 30 minutes without one (AIB_DAEMON_IDLE=<seconds>).
Also: aib <url> [--json] (one-shot), aib mcp (MCP server), aib login [url], aib clear [site] [--yes].
";

/// The part of `HELP` that is about one command (its usage lines, plus how to name an element and
/// the global options where they apply). Cut from `HELP` so the two cannot drift apart.
pub fn command_help(cmd: &str) -> Option<String> {
    let lines: Vec<&str> = HELP.lines().collect();
    let names = |l: &str| -> Vec<String> {
        // "  aib status | aib stop [--all]", "  aib handoff | resume": every command a usage line names
        let Some(rest) = l.strip_prefix("  aib ") else { return vec![] };
        let mut out = vec![rest.split_whitespace().next().unwrap_or("").to_string()];
        if let Some((_, after)) = rest.split_once(" | ") {
            out.push(after.trim_start_matches("aib ").split_whitespace().next().unwrap_or("").to_string());
        }
        out
    };
    let mut out = String::new();
    let mut i = 0;
    while i < lines.len() {
        if names(lines[i]).iter().any(|n| n == cmd) {
            // two examples share a line in HELP: keep this command's
            out.push_str(lines[i].split("        aib ").next().unwrap_or(""));
            out.push('\n');
            while i + 1 < lines.len() && lines[i + 1].starts_with("            ") {
                i += 1;
                out.push_str(lines[i]);
                out.push('\n');
            }
        }
        i += 1;
    }
    if out.is_empty() {
        return None;
    }
    let (spec, target) = opts(cmd);
    if spec.iter().any(|o| o.flag == "after-read") {
        out.push_str("\n--after-read returns the fresh page in the action reply (same budget as read).\n");
    }
    if target {
        out.push_str("\nWith AIB_DEV=1 the element can be named instead of numbered: --testid X | --css X | --text X | --role X [--kind K] [--nth N] [--within CSS]\n  e.g. aib click --text Save\n");
    }
    if is_dev_command(cmd) {
        out.push_str("\nDevelopment-mode command: start the session with AIB_DEV=1 (aib stop first if it is already running without it).\n");
    }
    out.push_str("\nOptions for every command: --session NAME (or AIB_SESSION), --budget N (characters per page of output).\n`aib help` lists all commands.\n");
    Some(out)
}

// ---- options ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Str,
    Int,
    Num,
    /// `--flag true|false`
    Bool,
    /// the flag alone: true
    On,
    /// the flag alone: false
    Off,
}

struct Opt {
    flag: &'static str,
    /// the argument it sets; `target.x` goes into the `target` object
    arg: &'static str,
    kind: Kind,
}

const fn o(flag: &'static str, arg: &'static str, kind: Kind) -> Opt {
    Opt { flag, arg, kind }
}

use Kind::*;

static NONE: &[Opt] = &[];
/// An element named by what it is (dev mode).
static TARGET: &[Opt] = &[
    o("testid", "target.testid", Str),
    o("css", "target.css", Str),
    o("text", "target.text", Str),
    o("role", "target.role", Str),
    o("kind", "target.kind", Str),
    o("nth", "target.nth", Int),
    o("within", "target.within", Str),
];

/// The options of a command, and whether it also takes the element-naming ones.
fn opts(cmd: &str) -> (&'static [Opt], bool) {
    const AFTER: Opt = o("after-read", "after_read", On);
    static ACTION: &[Opt] = &[AFTER];
    static READ: &[Opt] = &[o("fresh", "fresh", On), o("page", "page", Int), o("section", "section", Int)];
    static EXPAND: &[Opt] = &[o("page", "page", Int)];
    static ID: &[Opt] = &[o("id", "id", Int)];
    static ACTION_ID: &[Opt] = &[o("id", "id", Int), AFTER];
    static TYPE: &[Opt] = &[o("submit", "submit", On), AFTER];
    static SCREENSHOT: &[Opt] = &[o("grid", "grid", On), o("no-marks", "marks", Off), o("viewport-only", "viewport_only", On), o("image-stdout", "", On)];
    static REMOTE: &[Opt] = &[o("json", "json", On)];
    static STOP: &[Opt] = &[o("all", "all", On)];
    static QR_HANDOFF: &[Opt] = &[o("port", "", Int), o("ttl", "", Int), o("success-path", "", Str)];
    static CONSOLE: &[Opt] = &[o("level", "level", Str), o("contains", "contains", Str), o("new", "new", On), o("limit", "limit", Int)];
    static NETWORK: &[Opt] = &[
        o("status", "status", Str),
        o("contains", "contains", Str),
        o("method", "method", Str),
        o("type", "type", Str),
        o("new", "new", On),
        o("limit", "limit", Int),
    ];
    static CHECK: &[Opt] = &[
        o("shows", "text", Str),
        o("exact", "exact", On),
        o("value", "value", Str),
        o("checked", "checked", Bool),
        o("visible", "visible", Bool),
        o("enabled", "enabled", Bool),
        o("focused", "focused", Bool),
        o("valid", "valid", Bool),
        o("url", "url", Str),
        o("title", "title", Str),
        o("has-text", "has_text", Str),
        o("no-text", "no_text", Str),
    ];
    static WAIT_FOR: &[Opt] = &[
        o("has-text", "has_text", Str),
        o("no-text", "no_text", Str),
        o("url", "url", Str),
        o("title", "title", Str),
        o("until", "until", Str),
        o("quiet-ms", "quiet_ms", Int),
        o("network-idle", "network_idle", On),
        o("timeout", "timeout", Int),
    ];
    static EVALUATE: &[Opt] = &[o("timeout", "timeout", Int), o("max-chars", "max_chars", Int)];
    static EMULATE: &[Opt] = &[
        o("viewport", "viewport", Str),
        o("width", "width", Int),
        o("height", "height", Int),
        o("scale", "scale", Num),
        o("mobile", "mobile", Bool),
        o("color-scheme", "color_scheme", Str),
        o("reduced-motion", "reduced_motion", Bool),
        o("network", "network", Str),
        o("latency-ms", "latency_ms", Num),
        o("download-kbps", "download_kbps", Num),
        o("upload-kbps", "upload_kbps", Num),
        o("cpu-slowdown", "cpu_slowdown", Num),
        o("timezone", "timezone", Str),
        o("locale", "locale", Str),
        o("reset", "reset", On),
        o("geolocation", "", Str), // LAT,LON[,ACCURACY] or off: read by hand
    ];
    static MEDIA: &[Opt] = &[
        o("image-stdout", "", On),
        o("kind", "kind", Str),
        o("contains", "contains", Str),
        o("limit", "limit", Int),
        o("save-to", "save_to", Str),
        o("pick", "pick", Str),
        o("max-mb", "max_mb", Num),
        o("size", "size", Str),
    ];
    static STORAGE: &[Opt] = &[o("kind", "kind", Str), o("contains", "contains", Str), o("reveal", "reveal", On)];
    static VISUAL_DIFF: &[Opt] = &[
        o("save", "", On), // becomes action=save
        o("full-page", "full_page", On),
        o("threshold", "threshold", Int),
        o("max-diff-percent", "max_diff_percent", Num),
    ];
    static EXPORT: &[Opt] = &[
        o("name", "name", Str),
        o("from", "from", Str),
        o("base-url", "base_url", Str),
        o("save-to", "save_to", Str),
        o("overwrite", "overwrite", On),
        o("clear", "clear", On),
    ];
    static SERVE: &[Opt] = &[
        o("listen", "listen", Str),
        o("token", "token", Str),
        o("allow", "allow", Str),
        o("install", "install", On),
        o("uninstall", "uninstall", On),
        o("show", "show", On),
        o("start", "start", On),
        o("hidden", "hidden", On),
        o("regen-token", "regen-token", On),
    ];
    static FILL: &[Opt] = &[o("fields", "", Str), AFTER]; // a JSON list, read by hand
    static REMEMBER: &[Opt] = &[o("id", "id", Int), o("note", "note", Str)];
    match cmd {
        "read" => (READ, false),
        "expand" | "extract" => (EXPAND, false),
        "remember" => (REMEMBER, false),
        "click-at" | "press" => (ACTION_ID, false),
        "scroll" => (ID, false), // --id N
        "type" => (TYPE, true),
        "click" | "select" | "upload" => (ACTION, true),
        "inspect" => (NONE, true),
        "screenshot" => (SCREENSHOT, false),
        "remote" | "evidence" => (REMOTE, false),
        "stop" => (STOP, false),
        "console" => (CONSOLE, false),
        "network" => (NETWORK, false),
        "check" => (CHECK, true),
        "wait-for" => (WAIT_FOR, true),
        "evaluate" => (EVALUATE, false),
        "emulate" => (EMULATE, false),
        "storage" => (STORAGE, false),
        "media" => (MEDIA, false),
        "visual-diff" => (VISUAL_DIFF, false),
        "export-test" => (EXPORT, false),
        "fill" => (FILL, false),
        "serve" => (SERVE, false),
        "qr-handoff" => (QR_HANDOFF, false),
        _ => (NONE, false),
    }
}

fn find_opt(cmd: &str, key: &str) -> Option<&'static Opt> {
    let (spec, target) = opts(cmd);
    spec.iter().chain(if target { TARGET } else { NONE }.iter()).find(|o| o.flag == key)
}

#[derive(Default, Debug)]
pub struct Parsed {
    pub pos: Vec<String>,
    pub val: HashMap<String, String>,
    pub on: HashSet<String>,
}

pub fn parse(cmd: &str, args: &[String]) -> Result<Parsed> {
    let mut p = Parsed::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        // "-" is stdin and "-3" a number: both are values, not options
        if !(a.starts_with("--") && a.len() > 2) {
            p.pos.push(a.clone());
            continue;
        }
        let key = a.trim_start_matches('-');
        if matches!(key, "session" | "budget" | "remote") {
            let v = it.next().ok_or_else(|| anyhow!("--{key} needs a value"))?;
            p.val.insert(key.to_string(), v.clone());
            continue;
        }
        let Some(opt) = find_opt(cmd, key) else {
            let (spec, target) = opts(cmd);
            let mut known: Vec<&str> = spec.iter().map(|o| o.flag).collect();
            if target {
                known.extend(TARGET.iter().map(|o| o.flag));
            }
            known.extend(["session", "budget", "remote"]);
            bail!("{cmd}: unknown option --{key} (it takes: {})", known.iter().map(|k| format!("--{k}")).collect::<Vec<_>>().join(" "));
        };
        match opt.kind {
            On | Off => {
                p.on.insert(key.to_string());
            }
            _ => {
                let v = it.next().ok_or_else(|| anyhow!("--{key} needs a value"))?;
                p.val.insert(key.to_string(), v.clone());
            }
        }
    }
    Ok(p)
}

fn number(p: &Parsed, at: usize, what: &str, usage: &str) -> Result<u64> {
    let s = p.pos.get(at).ok_or_else(|| anyhow!("missing {what}. usage: {usage}"))?;
    s.parse().map_err(|_| anyhow!("{what} must be a number, got {s:?}. usage: {usage}"))
}

fn has_target(p: &Parsed) -> bool {
    TARGET.iter().any(|o| p.val.contains_key(o.flag))
}

/// The options given, as arguments.
fn apply(cmd: &str, p: &Parsed, args: &mut Value) -> Result<()> {
    let (spec, target) = opts(cmd);
    for opt in spec.iter().chain(if target { TARGET } else { NONE }.iter()) {
        if opt.arg.is_empty() {
            continue; // read by hand
        }
        let value = match opt.kind {
            On if p.on.contains(opt.flag) => json!(true),
            Off if p.on.contains(opt.flag) => json!(false),
            On | Off => continue,
            _ => {
                let Some(raw) = p.val.get(opt.flag) else { continue };
                match opt.kind {
                    Str => json!(raw),
                    Int => json!(raw.parse::<u64>().map_err(|_| anyhow!("--{} must be a whole number, got {raw:?}", opt.flag))?),
                    Num => json!(raw.parse::<f64>().map_err(|_| anyhow!("--{} must be a number, got {raw:?}", opt.flag))?),
                    _ => match raw.as_str() {
                        "true" => json!(true),
                        "false" => json!(false),
                        _ => bail!("--{} is true or false, got {raw:?}", opt.flag),
                    },
                }
            }
        };
        match opt.arg.strip_prefix("target.") {
            Some(k) => args["target"][k] = value,
            None => args[opt.arg] = value,
        }
    }
    Ok(())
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

fn stdin_text() -> Result<String> {
    let mut s = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
    Ok(s.strip_suffix('\n').map(|t| t.strip_suffix('\r').unwrap_or(t)).unwrap_or(&s).to_string())
}

/// A text argument: `-` means "read it from standard input".
fn text_arg(s: &str) -> Result<String> {
    if s == "-" { stdin_text() } else { Ok(s.to_string()) }
}

/// The element id a command starts with, unless an element is named by options instead; and the
/// positional arguments after it.
fn lead<'a>(p: &'a Parsed, usage: &str) -> Result<(Option<u64>, &'a [String])> {
    if has_target(p) {
        return Ok((None, &p.pos));
    }
    Ok((Some(number(p, 0, "id", usage)?), &p.pos[1..]))
}

/// The tool and arguments a command stands for.
pub fn build(cmd: &str, p: &Parsed) -> Result<(&'static str, Value)> {
    let mut args = json!({});
    let tool: &'static str = match cmd {
        "open" => {
            args["url"] = json!(p.pos.first().ok_or_else(|| anyhow!("missing url. usage: aib open <url>"))?);
            "open"
        }
        "read" => "read",
        "find" => {
            if p.pos.is_empty() {
                bail!("missing text. usage: aib find <text>");
            }
            args["query"] = json!(p.pos.join(" "));
            "find"
        }
        "outline" => "outline",
        "handoff" => "handoff",
        "resume" => "resume",
        "evidence" => {
            let mode = p.pos.first().map(String::as_str).unwrap_or("status");
            if !matches!(mode, "on" | "off" | "status") {
                bail!("evidence: {mode:?} is not on, off or status. usage: aib evidence [on|off|status|list [TASK_ID]|get IMAGE_ID]");
            }
            args["mode"] = json!(mode);
            "evidence"
        }
        "expand" => {
            args["region"] = json!(number(p, 0, "region", "aib expand <region>")?);
            "expand"
        }
        "extract" => {
            args["id"] = json!(number(p, 0, "id", "aib extract <id> [--page N]")?);
            "extract"
        }
        "remember" => {
            args["name"] = json!(p.pos.first().ok_or_else(|| anyhow!("missing name. usage: aib remember <name> [--id N] [--note TEXT]"))?);
            "remember"
        }
        "recall" => {
            if let Some(n) = p.pos.first() {
                args["name"] = json!(n);
            }
            "recall"
        }
        "forget" => {
            args["name"] = json!(p.pos.first().ok_or_else(|| anyhow!("missing name. usage: aib forget <name>"))?);
            "forget"
        }
        "forget-site" => "forget_site",
        "click" => {
            if let (Some(id), _) = lead(p, "aib click <id>  (or an element by --testid / --css / --text / --role)")? {
                args["id"] = json!(id);
            }
            "click"
        }
        "click-at" => {
            let num = |at: usize, what: &str| -> Result<f64> {
                let s = p.pos.get(at).ok_or_else(|| anyhow!("missing {what}. usage: aib click-at <x> <y> [--id N]"))?;
                s.parse().map_err(|_| anyhow!("{what} must be a number, got {s:?}"))
            };
            args["x"] = json!(num(0, "x")?);
            args["y"] = json!(num(1, "y")?);
            "click_at"
        }
        "type" => {
            let (id, rest) = lead(p, "aib type <id> <text> [--submit]")?;
            if let Some(id) = id {
                args["id"] = json!(id);
            }
            let text = rest.first().ok_or_else(|| anyhow!("missing text. usage: aib type <id> <text> [--submit]"))?;
            args["text"] = json!(text_arg(text)?);
            "type"
        }
        "select" => {
            let (id, rest) = lead(p, "aib select <id> <option>")?;
            if let Some(id) = id {
                args["id"] = json!(id);
            }
            args["value"] = json!(rest.first().ok_or_else(|| anyhow!("missing option. usage: aib select <id> <option>"))?);
            "select"
        }
        "fill" => {
            if let Some(raw) = p.val.get("fields") {
                args["fields"] = serde_json::from_str(raw).map_err(|e| anyhow!("--fields is not JSON ({e})"))?;
                if !args["fields"].is_array() {
                    bail!("--fields is a JSON list of {{id, value}} or {{target, value}}");
                }
            } else {
                if p.pos.is_empty() {
                    bail!("missing fields. usage: aib fill <id>=<text> ... (<id>:=<json> for true/false/lists), or --fields '<json list>'");
                }
                args["fields"] = Value::Array(p.pos.iter().map(|s| field(s)).collect::<Result<_>>()?);
            }
            "fill"
        }
        "upload" => {
            let (id, rest) = lead(p, "aib upload <id> <file> ...")?;
            if let Some(id) = id {
                args["id"] = json!(id);
            }
            if rest.is_empty() {
                bail!("missing file. usage: aib upload <id> <file> ...");
            }
            // the daemon runs elsewhere: paths must not depend on this folder
            let paths: Result<Vec<String>> = rest
                .iter()
                .map(|f| Ok(std::path::absolute(f).map_err(|e| anyhow!("{f}: {e}"))?.to_string_lossy().into_owned()))
                .collect();
            args["paths"] = json!(paths?);
            "upload"
        }
        "press" => {
            let key = p.pos.first().ok_or_else(|| anyhow!("missing key. usage: aib press <key> [--id N]  (Enter, Escape, Tab, ArrowDown, Control+a ...)"))?;
            args["key"] = json!(key);
            "press"
        }
        "scroll" => {
            let (mut dir, mut amount) = (None, None);
            for a in &p.pos {
                if matches!(a.as_str(), "down" | "up" | "top" | "bottom") {
                    dir = Some(a.clone());
                } else if let Ok(n) = a.parse::<f64>() {
                    amount = Some(n);
                } else {
                    bail!("scroll: {a:?} is not a direction (down, up, top or bottom; sideways scrolling is not supported) or a number of screens. usage: aib scroll [down|up|top|bottom] [screens] [--id N]");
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
            "screenshot"
        }
        // ---- development mode ----
        "console" => "console",
        "network" => {
            if let Some(id) = p.pos.first() {
                args["id"] = json!(id.parse::<u64>().map_err(|_| anyhow!("usage: aib network [<request number>] [options]"))?);
            }
            "network"
        }
        "check" => {
            if !has_target(p) {
                if let Some(id) = p.pos.first() {
                    args["id"] = json!(id.parse::<u64>().map_err(|_| anyhow!("usage: aib check [<id>] [options]"))?);
                }
            }
            "check"
        }
        "wait-for" => "wait_for",
        "inspect" => {
            if let (Some(id), _) = lead(p, "aib inspect <id>  (or an element by --testid / --css / --text / --role)")? {
                args["id"] = json!(id);
            }
            "inspect"
        }
        "evaluate" => {
            if p.pos.is_empty() {
                bail!("missing script. usage: aib evaluate <js> (or - to read it from stdin)");
            }
            args["expression"] = json!(text_arg(&p.pos.join(" "))?);
            "evaluate"
        }
        "steps" => {
            let raw = text_arg(p.pos.first().ok_or_else(|| anyhow!("missing steps. usage: aib steps '[{{\"tool\":\"click\",\"text\":\"Save\"}}]'"))?)?;
            let v: Value = serde_json::from_str(&raw).map_err(|e| anyhow!("the steps are not JSON ({e})"))?;
            args["steps"] = if v.is_array() { v } else { v.get("steps").cloned().ok_or_else(|| anyhow!("give a JSON list of steps"))? };
            "steps"
        }
        "emulate" => {
            if let Some(g) = p.val.get("geolocation") {
                args["geolocation"] = if g == "off" {
                    json!({"off": true})
                } else {
                    let n: Vec<f64> = g.split(',').map(|s| s.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| anyhow!("--geolocation is LAT,LON[,ACCURACY] or off, got {g:?}"))?;
                    if !(2..=3).contains(&n.len()) {
                        bail!("--geolocation is LAT,LON[,ACCURACY] or off, got {g:?}");
                    }
                    let mut v = json!({"latitude": n[0], "longitude": n[1]});
                    if let Some(a) = n.get(2) {
                        v["accuracy"] = json!(a);
                    }
                    v
                };
            }
            "emulate"
        }
        "storage" => "storage",
        "media" => "media",
        "perf" => "perf",
        "a11y" => "a11y",
        "visual-diff" => {
            args["name"] = json!(p.pos.first().ok_or_else(|| anyhow!("missing baseline name. usage: aib visual-diff <name> [--save]"))?);
            if p.on.contains("save") {
                args["action"] = json!("save");
            }
            "visual_diff"
        }
        "export-test" => "export_test",
        other => bail!("{other} is not a page command"),
    };
    apply(cmd, p, &mut args)?;
    if let Some(raw) = p.val.get("budget") {
        args["budget"] = json!(raw.parse::<u64>().map_err(|_| anyhow!("--budget must be a number, got {raw:?}"))?);
    }
    Ok((tool, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(cmd: &str, a: &[&str]) -> Parsed {
        parse(cmd, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
    }
    fn b(cmd: &str, a: &[&str]) -> (&'static str, Value) {
        build(cmd, &p(cmd, a)).unwrap()
    }

    #[test]
    fn commands_become_tool_calls() {
        assert_eq!(b("type", &["4", "abc", "--after-read"]), ("type", json!({"id": 4, "text": "abc", "after_read": true})));
        assert_eq!(b("read", &["--fresh"]), ("read", json!({"fresh": true})));
        assert!(parse("scroll", &["--after-read".into()]).is_err());
        assert_eq!(b("click", &["7"]), ("click", json!({"id": 7})));
        assert_eq!(b("open", &["https://x.test/", "--budget", "3000"]), ("open", json!({"url": "https://x.test/", "budget": 3000})));
        assert_eq!(b("type", &["4", "hello world", "--submit"]), ("type", json!({"id": 4, "text": "hello world", "submit": true})));
        assert_eq!(b("find", &["total", "price"]), ("find", json!({"query": "total price"})));
        assert_eq!(b("scroll", &["up", "0.5"]), ("scroll", json!({"direction": "up", "amount": 0.5})));
        assert_eq!(b("click-at", &["10", "-5", "--id", "3"]), ("click_at", json!({"x": 10.0, "y": -5.0, "id": 3})));
        assert_eq!(b("tab", &["switch", "2"]), ("tab", json!({"action": "switch", "index": 2})));
        assert_eq!(b("read", &["--page", "2", "--section", "3"]), ("read", json!({"page": 2, "section": 3})));
        assert_eq!(b("screenshot", &["5", "--grid", "--no-marks"]), ("screenshot", json!({"id": 5, "grid": true, "marks": false})));
    }

    #[test]
    fn fill_takes_text_and_json() {
        let (_, a) = b("fill", &["3=a=b", "5:=true", "6:=[\"x\",\"y\"]"]);
        assert_eq!(a, json!({"fields": [{"id": 3, "value": "a=b"}, {"id": 5, "value": true}, {"id": 6, "value": ["x", "y"]}]}));
        assert!(build("fill", &p("fill", &["x=1"])).is_err());
        assert!(build("fill", &p("fill", &["5:=nope"])).is_err());
        let (_, a) = b("fill", &["--fields", r#"[{"target":{"text":"Email"},"value":"me@x.test"}]"#]);
        assert_eq!(a["fields"][0]["target"]["text"], "Email");
        assert!(build("fill", &p("fill", &["--fields", "{}"])).is_err());
    }

    #[test]
    fn an_element_can_be_named_by_what_it_is() {
        assert_eq!(b("click", &["--text", "Save"]), ("click", json!({"target": {"text": "Save"}})));
        assert_eq!(
            b("type", &["me@x.test", "--role", "textbox", "--text", "Email", "--nth", "2", "--submit"]),
            ("type", json!({"text": "me@x.test", "submit": true, "target": {"role": "textbox", "text": "Email", "nth": 2}}))
        );
        assert_eq!(b("select", &["Japan", "--css", "#country"]), ("select", json!({"value": "Japan", "target": {"css": "#country"}})));
        assert_eq!(b("inspect", &["--testid", "buy"]), ("inspect", json!({"target": {"testid": "buy"}})));
        // a command without element options does not take them
        assert!(parse("find", &["x".to_string(), "--text".to_string(), "y".to_string()]).is_err());
        assert!(uses_target(&b("click", &["--css", "a"]).1));
        assert!(!uses_target(&b("click", &["3"]).1));
    }

    #[test]
    fn development_commands() {
        assert_eq!(b("console", &["--level", "error", "--new", "--limit", "5"]), ("console", json!({"level": "error", "new": true, "limit": 5})));
        assert_eq!(b("network", &["12"]), ("network", json!({"id": 12})));
        assert_eq!(b("network", &["--status", "failed", "--contains", "/api"]), ("network", json!({"status": "failed", "contains": "/api"})));
        assert_eq!(
            b("check", &["--testid", "total", "--shows", "$12", "--exact", "--visible", "true"]),
            ("check", json!({"target": {"testid": "total"}, "text": "$12", "exact": true, "visible": true}))
        );
        assert_eq!(b("check", &["--url", "/done", "--no-text", "error"]), ("check", json!({"url": "/done", "no_text": "error"})));
        assert_eq!(b("check", &["5", "--value", "abc"]), ("check", json!({"id": 5, "value": "abc"})));
        assert_eq!(
            b("wait-for", &["--text", "Saved", "--until", "visible", "--timeout", "5000"]),
            ("wait_for", json!({"target": {"text": "Saved"}, "until": "visible", "timeout": 5000}))
        );
        assert_eq!(b("wait-for", &["--network-idle", "--has-text", "Done"]), ("wait_for", json!({"network_idle": true, "has_text": "Done"})));
        assert_eq!(b("evaluate", &["document.title", "--timeout", "3000"]), ("evaluate", json!({"expression": "document.title", "timeout": 3000})));
        assert_eq!(
            b("steps", &[r#"[{"tool":"click","text":"Save"}]"#]),
            ("steps", json!({"steps": [{"tool": "click", "text": "Save"}]}))
        );
        assert_eq!(
            b("emulate", &["--viewport", "mobile", "--color-scheme", "dark", "--network", "slow-3g", "--reduced-motion", "true"]),
            ("emulate", json!({"viewport": "mobile", "color_scheme": "dark", "network": "slow-3g", "reduced_motion": true}))
        );
        assert_eq!(b("emulate", &["--geolocation", "35.6,139.7,20"]).1["geolocation"], json!({"latitude": 35.6, "longitude": 139.7, "accuracy": 20.0}));
        assert_eq!(b("emulate", &["--geolocation", "off"]).1["geolocation"], json!({"off": true}));
        assert!(build("emulate", &p("emulate", &["--geolocation", "x"])).is_err());
        assert_eq!(b("storage", &["--kind", "cookies", "--reveal"]), ("storage", json!({"kind": "cookies", "reveal": true})));
        assert_eq!(
            b("media", &["--kind", "image", "--save-to", "out/pics", "--pick", "1,3-5", "--max-mb", "2.5", "--limit", "10", "--size", "shown"]),
            ("media", json!({"kind": "image", "save_to": "out/pics", "pick": "1,3-5", "max_mb": 2.5, "limit": 10, "size": "shown"}))
        );
        assert_eq!(b("perf", &[]), ("perf", json!({})));
        assert_eq!(b("visual-diff", &["home", "--save", "--full-page", "--threshold", "10"]), ("visual_diff", json!({"name": "home", "action": "save", "full_page": true, "threshold": 10})));
        assert_eq!(
            b("export-test", &["--name", "login", "--save-to", "tests/login.spec.ts", "--overwrite", "--base-url", "http://localhost:3000"]),
            ("export_test", json!({"name": "login", "save_to": "tests/login.spec.ts", "overwrite": true, "base_url": "http://localhost:3000"}))
        );
        assert!(is_dev_command("wait-for") && is_dev_command("export-test") && !is_dev_command("click"));
    }

    #[test]
    fn bad_input_is_an_error_not_a_guess() {
        assert!(build("click", &p("click", &[])).is_err());
        assert!(build("click", &p("click", &["abc"])).is_err());
        assert!(build("tab", &p("tab", &["nope"])).is_err());
        assert!(parse("click", &["--nope".to_string()]).is_err());
        assert!(build("check", &p("check", &["--visible", "maybe"])).is_err());
        assert!(build("console", &p("console", &["--limit", "many"])).is_err());
        assert!(build("steps", &p("steps", &["nope"])).is_err());
    }

    #[test]
    fn every_command_has_its_own_help() {
        for c in COMMANDS.iter().filter(|c| !matches!(**c, "daemon" | "help")) {
            let h = command_help(c).unwrap_or_else(|| panic!("no help for {c}"));
            assert!(h.contains(&format!("aib {c}")) || *c == "resume", "{c}: {h}");
        }
        let e = command_help("emulate").unwrap();
        assert!(e.contains("--reset") && e.contains("--geolocation") && !e.contains("aib storage"), "{e}");
        let click = command_help("click").unwrap();
        assert!(click.contains("--text X") && !click.contains("aib console"), "{click}");
        assert!(command_help("stop").unwrap().contains("--all") && command_help("status").unwrap().contains("aib status"));
        assert!(command_help("resume").unwrap().contains("handoff"));
        assert!(command_help("nonsense").is_none());
    }

    #[test]
    fn every_command_builds_into_an_allowed_tool() {
        // a typo in either list would only show at run time
        for (cmd, a) in [("open", vec!["u"]), ("read", vec![]), ("find", vec!["x"]), ("outline", vec![]), ("expand", vec!["1"]), ("extract", vec!["1"]), ("click", vec!["1"]),
            ("click-at", vec!["1", "2"]), ("type", vec!["1", "t"]), ("select", vec!["1", "o"]), ("fill", vec!["1=a"]), ("upload", vec!["1", "f"]),
            ("scroll", vec![]), ("tab", vec!["list"]), ("handoff", vec![]), ("resume", vec![]), ("screenshot", vec![]),
            ("remember", vec!["name"]), ("recall", vec![]), ("forget", vec!["name"]), ("forget-site", vec![]),
            ("console", vec![]), ("network", vec![]), ("check", vec![]), ("wait-for", vec!["--network-idle"]), ("steps", vec!["[]"]),
            ("evaluate", vec!["1"]), ("emulate", vec![]), ("storage", vec![]), ("media", vec![]), ("perf", vec![]), ("a11y", vec![]),
            ("visual-diff", vec!["n"]), ("export-test", vec![]), ("inspect", vec!["1"]), ("evidence", vec!["off"])]
        {
            let (tool, _) = build(cmd, &p(cmd, &a)).unwrap();
            assert!(TOOLS.contains(&tool), "{cmd} builds {tool}, which the daemon would refuse");
            assert!(is_command(cmd));
            assert_eq!(is_dev_command(cmd), DEV_TOOLS.contains(&tool), "{cmd}");
        }
        // and every dev tool the server knows is reachable
        for t in DEV_TOOLS {
            assert!(TOOLS.contains(t), "{t}");
        }
    }
}
