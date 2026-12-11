//! Lets `aib status` and the launcher see — and stop — an MCP-driven session too, the same way
//! they already see a CLI `aib daemon`'s: a `<name>.json` {port, token, pid} in the daemon state
//! folder, and a loopback listener that answers the same `ping`/`stop` request the daemon answers.
//! The MCP traffic itself still goes over stdio; this is only a side door for introspection.
//!
//! Best effort: if anything here fails (no permission to write, the name is already taken by
//! something that will not let go), MCP keeps working exactly as before — it just stays invisible
//! to `aib status` and the launcher, as it always has been.

use crate::cli::{ALL_TOOLS, DAEMON_TOOLS, call_uses_target, lock, state_dir, token, valid_name};
use crate::mcp::Runner;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub struct Registration {
    listener: TcpListener,
    token: String,
    file: PathBuf,
    _lock: std::fs::File, // held for as long as this process claims the name
}

/// `AIB_SESSION`, when it names a session no one else already holds; otherwise `mcp-<pid>`, which
/// only this process can ever claim, so it never collides with another `aib mcp` or a CLI daemon.
fn fallback_name() -> String {
    format!("mcp-{}", std::process::id())
}

pub async fn start() -> Option<Registration> {
    let requested = std::env::var("AIB_SESSION").ok().filter(|n| valid_name(n.trim())).map(|n| n.trim().to_string());
    let dir = state_dir();
    std::fs::create_dir_all(&dir).ok()?;

    let (name, held) = match requested.and_then(|n| lock(&dir.join(format!("{n}.lock"))).map(|f| (n, f))) {
        Some(pair) => pair,
        None => {
            let n = fallback_name();
            let f = lock(&dir.join(format!("{n}.lock")))?;
            (n, f)
        }
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let tok = token();
    let file = dir.join(format!("{name}.json"));
    std::fs::write(&file, json!({"port": port, "token": tok, "pid": std::process::id()}).to_string()).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
    }
    eprintln!("aib mcp: also visible as session {name:?} to `aib status` and the launcher");
    Some(Registration { listener, token: tok, file, _lock: held })
}

impl Registration {
    pub async fn accept(&self) -> std::io::Result<TcpStream> {
        Ok(self.listener.accept().await?.0)
    }

    /// One `ping` or `stop` from `aib status` / the launcher, answered against the live runner.
    /// A tool call arriving over stdio at the same moment simply waits its turn: this is a single
    /// request, answered and forgotten in well under the 5 s `aib status` waits for a reply.
    pub async fn handle(&self, sock: TcpStream, runner: &mut Option<Runner>) {
        let (rd, mut wr) = sock.into_split();
        let mut lines = BufReader::new(rd).lines();
        let Ok(Ok(Some(line))) = tokio::time::timeout(Duration::from_secs(10), lines.next_line()).await else { return };
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            let _ = wr.write_all(b"{\"ok\":false,\"text\":\"not a request\"}\n").await;
            return;
        };
        if req["token"].as_str() != Some(self.token.as_str()) {
            let _ = wr.write_all(b"{\"ok\":false,\"text\":\"wrong token\"}\n").await;
            return;
        }
        let res = match req["op"].as_str().unwrap_or("") {
            "ping" => {
                let suffix = if crate::dev::enabled() { ", development mode" } else { "" };
                let status = runner.as_ref().map(Runner::status_text).unwrap_or_default();
                json!({"ok": true, "text": format!("pid {}{suffix}{status}, via mcp", std::process::id())})
            }
            "stop" => {
                if let Some(r) = runner {
                    r.close().await;
                }
                json!({"ok": true, "text": "the browser is closed (this is an MCP connection, not a background process, so it keeps running; the next tool call opens a new browser)"})
            }
            // the same tool call a CLI daemon answers (`aib evidence off --session mcp-123`, and
            // so on): the launcher's evidence switch on a session uses exactly this.
            "call" => {
                let tool = req["name"].as_str().unwrap_or("").to_string();
                if !ALL_TOOLS.contains(&tool.as_str()) {
                    json!({"ok": false, "text": format!("{tool:?} is not a command of the command line")})
                } else if (DAEMON_TOOLS.contains(&tool.as_str()) || call_uses_target(&req["args"])) && !crate::dev::enabled() {
                    json!({"ok": false, "text": format!(
                        "development mode is off in this MCP connection, so {} is not available.",
                        if DAEMON_TOOLS.contains(&tool.as_str()) { format!("`{}`", tool.replace('_', "-")) } else { "naming an element by what it is (--testid, --css, --text, --role)".into() }
                    )})
                } else {
                    match runner {
                        Some(r) => {
                            let o = r.run(&tool, &req["args"]).await;
                            let res = json!({"ok": o.ok, "text": o.text});
                            r.after(&o).await;
                            res
                        }
                        None => json!({"ok": false, "text": "no browser"}),
                    }
                }
            }
            other => json!({"ok": false, "text": format!("unknown request {other:?}")}),
        };
        let _ = wr.write_all(format!("{res}\n").as_bytes()).await;
        let _ = wr.flush().await;
    }

    pub fn forget(&self) {
        let _ = std::fs::remove_file(&self.file);
    }
}
