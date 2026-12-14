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

fn file() -> std::path::PathBuf {
    crate::home::root().join("audit.jsonl")
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// One call to another computer and its outcome. Never fails the caller: a logging problem must
/// not break the command it is auditing.
pub fn log(remote: &str, op: &str, tool: Option<&str>, args: Option<&Value>, result: &Result<Value>, elapsed: std::time::Duration) {
    let (ok, error) = match result {
        Ok(v) if v["ok"].as_bool() == Some(true) => (true, Value::Null),
        Ok(v) => (false, json!(v["text"].as_str().unwrap_or("failed"))),
        Err(e) => (false, json!(e.to_string())),
    };
    let line = json!({
        "ts": now(), "remote": remote, "op": op, "tool": tool,
        "args": args.map(|a| crate::evidence::redact(a, "")),
        "ok": ok, "error": error, "ms": elapsed.as_millis() as u64,
    });
    append(&line);
}

fn append(line: &Value) {
    let f = file();
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&f).is_ok_and(|m| m.len() > MAX_BYTES) {
        trim(&f);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = writeln!(file, "{line}");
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
