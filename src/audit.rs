//! The control side's own record of commands sent to another computer (see `cli::remote::call`):
//! which computer, what was asked, whether it was done, how long it took. Independent of that
//! computer's own evidence trail (which stays there, per its own policy): this is what *this*
//! computer asked for, kept on *this* computer, for auditing a fleet of controlled machines.
//!
//! `<AIB_HOME>/audit.jsonl`, one JSON object per call, oldest first. Typed text is never recorded
//! (only its length), the same rule the evidence trail uses.

use anyhow::Result;
use serde_json::{Value, json};
use std::io::Write;

/// The file is trimmed back to this many lines once it grows past `MAX_BYTES`, so a long-lived
/// controller does not grow this file without bound.
const KEEP_LINES: usize = 20_000;
const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// A command's response is kept for the audit record (it already crossed back to this computer
/// over the wire; nothing new is exposed by keeping it), but capped so one large page read does
/// not blow up the log.
const MAX_RESPONSE_CHARS: usize = 4000;

fn file() -> std::path::PathBuf {
    crate::home::root().join("audit.jsonl")
}

/// unix milliseconds: fine enough to tell two calls apart and to time short ones.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn capped(s: &str) -> String {
    if s.chars().count() <= MAX_RESPONSE_CHARS {
        return s.to_string();
    }
    let head: String = s.chars().take(MAX_RESPONSE_CHARS).collect();
    format!("{head}… ({} chars in all, truncated for the audit log)", s.chars().count())
}

/// One call to another computer and its outcome, with when it started and ended. Never fails the
/// caller: a logging problem must not break the command it is auditing.
pub fn log(remote: &str, op: &str, tool: Option<&str>, args: Option<&Value>, result: &Result<Value>, started: u64, ended: u64) {
    let (ok, response, error) = match result {
        Ok(v) => {
            let ok = v["ok"].as_bool() == Some(true);
            let text = v["text"].as_str().map(capped);
            (ok, text, if ok { Value::Null } else { json!(v["text"].as_str().unwrap_or("failed")) })
        }
        Err(e) => (false, None, json!(e.to_string())),
    };
    let line = json!({
        "started": started, "ended": ended, "remote": remote, "op": op, "tool": tool,
        "args": args.map(|a| crate::evidence::redact(a, "")),
        "response": response, "ok": ok, "error": error,
    });
    append(&line);
}

fn append(line: &Value) {
    let f = file();
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Coordinate append and rotation across independent CLI and MCP processes.
    let Ok(guard) = std::fs::File::options().read(true).write(true).create(true).truncate(false).open(f.with_extension("lock")) else { return };
    if guard.lock().is_err() { return; }
    if std::fs::metadata(&f).is_ok_and(|m| m.len() > MAX_BYTES) {
        trim(&f);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

/// Keeps the most recent `KEEP_LINES`: read fully and rewritten only when the file has actually
/// grown large, not on every call.
fn trim(f: &std::path::Path) {
    let Ok(s) = std::fs::read_to_string(f) else { return };
    let lines: Vec<&str> = s.lines().collect();
    let start = lines.len().saturating_sub(KEEP_LINES);
    let _ = std::fs::write(f, lines[start..].join("\n") + "\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_is_not_logged() {
        let args = json!({"id": 5, "text": "hunter2", "fields": [{"id": 1, "value": "secret"}]});
        let line = json!({"args": crate::evidence::redact(&args, "")});
        let s = line.to_string();
        assert!(!s.contains("hunter2") && !s.contains("secret"), "{s}");
        assert!(s.contains("\"id\":5"), "{s}");
    }
}
