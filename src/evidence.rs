//! Evidence trail: after every state-changing tool call, a screenshot and one log line are written
//! to disk. The AI never receives them; they exist so the user can check later what happened.
//!
//! Default folder: `<AIB_HOME or ~/.aib>/evidence/<start-unix-secs>-<pid>/`
//!   0001-open.jpg, 0002-click.jpg, ... and `log.jsonl` (one JSON object per call).
//! `AIB_EVIDENCE=off` disables it, `AIB_EVIDENCE=<dir>` picks another folder.
//! Typed text is never logged (only its length): screenshots show what the page displays.
//! Session folders older than 14 days are deleted when a new one starts.

use serde_json::{Value, json};
use std::{
    io::Write,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const KEEP: Duration = Duration::from_secs(14 * 24 * 3600);
/// Tools that do not change the page: nothing new to record.
const SKIP: &[&str] = &["evidence", "read", "expand", "screenshot", "console", "network", "check", "inspect", "wait_for", "export_test", "storage", "perf", "a11y", "visual_diff"];

pub struct Evidence {
    dir: PathBuf,
    n: u32,
}

fn base() -> Option<PathBuf> {
    base_folder(false)
}

/// `ignore_off`: the trail is being turned on by hand, so `AIB_EVIDENCE=off` does not apply.
fn base_folder(ignore_off: bool) -> Option<PathBuf> {
    match std::env::var("AIB_EVIDENCE").ok().as_deref() {
        Some("off") | Some("0") if !ignore_off => None,
        Some("off") | Some("0") => Some(default_folder()),
        Some(p) if !p.is_empty() => Some(PathBuf::from(p)),
        _ => Some(default_folder()),
    }
}

/// Where the trail of this computer is, for reading it (the server hands it to a window on another
/// computer): the folder the environment names, else the default.
pub fn folder_for_reading() -> PathBuf {
    base_folder(true).unwrap_or_else(default_folder)
}

fn default_folder() -> PathBuf {
    crate::home::root().join("evidence")
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Drop string values the AI typed; keep everything else (ids, flags, urls) as is.
pub(crate) fn redact(v: &Value, key: &str) -> Value {
    match v {
        Value::String(s) if matches!(key, "text" | "value") => json!(format!("<{} chars>", s.chars().count())),
        Value::Array(a) => Value::Array(a.iter().map(|x| redact(x, key)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), redact(x, k))).collect()),
        other => other.clone(),
    }
}

impl Evidence {
    /// The trail as the environment asks for it (on unless `AIB_EVIDENCE=off`).
    pub fn start() -> Option<Evidence> {
        Self::in_folder(base()?)
    }

    /// The trail turned on while running: `AIB_EVIDENCE=off` only sets how it starts, so it is
    /// ignored here; a folder named there is still used.
    pub fn start_now() -> Option<Evidence> {
        Self::in_folder(base_folder(true)?)
    }

    fn in_folder(base: PathBuf) -> Option<Evidence> {
        std::fs::create_dir_all(&base).ok()?;
        let prefix = format!("{}-{}", now_ms() / 1000, std::process::id());
        let mut dir = base.join(&prefix);
        let mut seq = 0;
        loop {
            match std::fs::create_dir(&dir) {
                Ok(()) => break,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    seq += 1;
                    dir = base.join(format!("{prefix}{seq:04}"));
                }
                Err(_) => return None,
            }
        }
        prune(&base);
        Some(Evidence { dir, n: 0 })
    }

    /// Steps recorded so far.
    pub fn count(&self) -> u32 {
        self.n
    }

    pub fn wants(tool: &str) -> bool {
        !SKIP.contains(&tool)
    }

    /// Save the screenshot (if any) and append the log line. Failures are ignored on purpose:
    /// evidence must never break a tool call.
    pub fn record(&mut self, tool: &str, args: &Value, ok: bool, ms: u128, url: &str, shot: Option<&[u8]>) {
        self.n += 1;
        let file = shot.and_then(|img| {
            let name = format!("{:04}-{tool}.jpg", self.n);
            std::fs::write(self.dir.join(&name), img).ok().map(|_| name)
        });
        let line = json!({
            "n": self.n, "t": now_ms() as u64, "tool": tool, "args": redact(args, ""),
            "ok": ok, "ms": ms as u64, "url": url, "shot": file,
        });
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("log.jsonl")) {
            let _ = writeln!(f, "{line}");
        }
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }
}

fn prune(base: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(base) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        // only folders this module made: "<secs>-<pid>"
        let mine = name.split_once('-').is_some_and(|(a, b)| {
            !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit())
        });
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > KEEP);
        if mine && old && e.path().is_dir() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_is_not_logged() {
        let a = json!({"id": 5, "text": "secret", "fields": [{"id": 1, "value": "hunter2"}, {"id": 2, "value": true}]});
        let r = redact(&a, "").to_string();
        assert!(!r.contains("secret") && !r.contains("hunter2"), "{r}");
        assert!(r.contains("<6 chars>") && r.contains("<7 chars>") && r.contains("true"), "{r}");
    }
}
