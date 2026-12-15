//! The files aib leaves on disk: sessions and logs, the evidence trail; and the skills this
//! launcher can install.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where aib keeps sessions and evidence: `AIB_HOME`, or `.aib` in the user's folder (see aib's own
/// `home.rs`: a packaged app's writes under %LOCALAPPDATA% are redirected, so that is not used).
pub(crate) fn local_root() -> PathBuf {
    if let Some(h) = std::env::var_os("AIB_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(h);
    }
    home().join(".aib")
}

pub fn daemon_dir() -> PathBuf {
    local_root().join("daemon")
}

pub fn evidence_root() -> PathBuf {
    local_root().join("evidence")
}

pub fn memory_dir() -> PathBuf {
    local_root().join("memory")
}

/// Where earlier versions kept it.
fn old_evidence_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("aib").join("evidence")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| ".".into()))
}

// ---- evidence ----

pub struct EvDir {
    /// the run's folder name (`<start>-<pid>`)
    pub name: String,
    pub path: PathBuf,
    pub started: u64,
    pub steps: usize,
}

/// The recorded runs, newest first (folders are named `<start seconds>-<pid>`).
pub fn evidence_dirs() -> Vec<EvDir> {
    let mut out: Vec<EvDir> = [evidence_root(), old_evidence_root()]
        .iter()
        .filter_map(|r| std::fs::read_dir(r).ok())
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let started = name.split_once('-')?.0.parse::<u64>().ok()?;
            let steps = std::fs::read_to_string(e.path().join("log.jsonl")).map(|s| s.lines().count()).unwrap_or(0);
            Some(EvDir { name, path: e.path(), started, steps })
        })
        .filter(|d: &EvDir| d.steps > 0) // a run that did nothing has nothing to show
        .collect();
    out.sort_by(|a, b| b.started.cmp(&a.started));
    out.truncate(60);
    out
}

pub struct Step {
    pub n: u64,
    pub tool: String,
    pub ok: bool,
    pub ms: u64,
    pub url: String,
    pub args: String,
    pub shot: Option<PathBuf>,
}

pub fn steps(dir: &Path) -> Vec<Step> {
    steps_from_text(&std::fs::read_to_string(dir.join("log.jsonl")).unwrap_or_default(), dir)
}

/// The lines of a `log.jsonl`; the screenshots they name are in `shots`.
pub fn steps_from_text(text: &str, shots: &Path) -> Vec<Step> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|v| Step {
            n: v["n"].as_u64().unwrap_or(0),
            tool: v["tool"].as_str().unwrap_or("").to_string(),
            ok: v["ok"].as_bool().unwrap_or(false),
            ms: v["ms"].as_u64().unwrap_or(0),
            url: v["url"].as_str().unwrap_or("").to_string(),
            args: match &v["args"] {
                Value::Object(m) if m.keys().any(|k| k != "url") => m.iter().filter(|(k, _)| *k != "url").map(|(k, x)| format!("{k}={}", x.to_string().trim_matches('"'))).collect::<Vec<_>>().join(" "),
                _ => String::new(),
            },
            shot: v["shot"].as_str().map(|f| shots.join(f)),
        })
        .collect()
}

// ---- logs ----

pub fn logs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(daemon_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .collect();
    // the most recently written first: that is the session someone is looking for
    v.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
    v
}

/// The last `n` lines of a text file.
pub fn tail(p: &Path, n: usize) -> String {
    let s = std::fs::read_to_string(p).unwrap_or_else(|e| format!("({e})"));
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

// ---- skills ----

pub struct Skill {
    pub name: &'static str,
    pub what: &'static str,
    text: &'static str,
}

pub const SKILLS: [Skill; 2] = [
    Skill { name: "aib-cli", what: "用命令行操作 aib（Bash 里的 aib 命令）", text: include_str!("../../skills/aib-cli/SKILL.md") },
    Skill { name: "aib-mcp", what: "用 MCP 工具操作 aib（mcp__aib__*）", text: include_str!("../../skills/aib-mcp/SKILL.md") },
];

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum SkillState {
    Missing,
    Current,
    Different,
}

impl Skill {
    pub fn target(&self) -> PathBuf {
        home().join(".claude").join("skills").join(self.name).join("SKILL.md")
    }

    /// The skill with the paths of this machine's aib in place of the author's.
    pub fn text_for(&self, exe: Option<&Path>) -> String {
        let Some(exe) = exe else { return self.text.to_string() };
        let win = exe.display().to_string().trim_start_matches(r"\\?\").to_string();
        let bash = match win.split_once(":\\") {
            Some((d, rest)) if d.len() == 1 => format!("/{}/{}", d.to_lowercase(), rest.replace('\\', "/")),
            _ => win.replace('\\', "/"),
        };
        self.text.replace(r"D:\newthings\aib\target\release\aib.exe", &win).replace("/d/newthings/aib/target/release/aib.exe", &bash)
    }

    pub fn state(&self, exe: Option<&Path>) -> SkillState {
        match std::fs::read_to_string(self.target()) {
            Err(_) => SkillState::Missing,
            Ok(t) if t.replace("\r\n", "\n") == self.text_for(exe).replace("\r\n", "\n") => SkillState::Current,
            Ok(_) => SkillState::Different,
        }
    }

    pub fn install(&self, exe: Option<&Path>) -> Result<PathBuf, String> {
        let t = self.target();
        std::fs::create_dir_all(t.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
        std::fs::write(&t, self.text_for(exe)).map_err(|e| e.to_string())?;
        Ok(t)
    }
}

/// "3 分钟前", "2 天前".
pub fn ago(secs: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let d = now.saturating_sub(secs);
    match d {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", d / 60),
        3600..=86399 => format!("{} 小时前", d / 3600),
        _ => format!("{} 天前", d / 86400),
    }
}

/// "hello  ·  3 分钟前" for a log file.
pub fn log_label(p: &Path) -> String {
    let name = p.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let when = std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| ago(d.as_secs()))
        .unwrap_or_default();
    format!("{name}  ·  {when}")
}

// ---- audit (commands this computer sent to others) ----

#[derive(Clone)]
pub struct AuditEntry {
    /// unix ms
    pub started: u64,
    /// unix ms
    pub ended: u64,
    pub remote: String,
    pub op: String,
    pub tool: Option<String>,
    /// the command's own arguments (already redacted of typed text), for the detail view
    pub args: Option<Value>,
    /// what the command returned (already capped in size), for the detail view
    pub response: Option<String>,
    pub ok: bool,
    pub error: Option<String>,
}

impl AuditEntry {
    pub fn ms(&self) -> u64 {
        self.ended.saturating_sub(self.started)
    }
}

pub fn audit_file() -> PathBuf {
    local_root().join("audit.jsonl")
}

/// This computer's own record of commands it sent to other computers (see `crate::audit` in the
/// main crate), newest first; `remote` narrows it to one machine. Independent of any evidence
/// trail: it says what *this* computer asked for, not what happened on the other side. The whole
/// file is read every time (it is capped at a few MB by the writer), so paging through it is done
/// here in memory rather than by re-reading a slice of the file.
pub fn audit_all(remote: Option<&str>) -> Vec<AuditEntry> {
    let text = std::fs::read_to_string(audit_file()).unwrap_or_default();
    let mut out: Vec<AuditEntry> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|v| AuditEntry {
            started: v["started"].as_u64().unwrap_or(0),
            ended: v["ended"].as_u64().unwrap_or(0),
            remote: v["remote"].as_str().unwrap_or("").to_string(),
            op: v["op"].as_str().unwrap_or("").to_string(),
            tool: v["tool"].as_str().map(str::to_string),
            args: v.get("args").filter(|a| !a.is_null()).cloned(),
            response: v["response"].as_str().map(str::to_string),
            ok: v["ok"].as_bool().unwrap_or(false),
            error: v["error"].as_str().map(str::to_string),
        })
        .filter(|e| remote.is_none_or(|r| e.remote == r))
        .collect();
    out.reverse();
    out
}

/// "2026-03-05 14:08:21 UTC" - no timezone conversion, so this needs no extra dependency; the
/// label says plainly that it is not local time.
pub fn when(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // civil_from_days (Howard Hinnant): proleptic Gregorian calendar from a day count since the epoch
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02} {h:02}:{m:02}:{s:02} UTC")
}

// ---- site memory (`remember`/`recall`) ----

pub struct MemEntry {
    pub name: String,
    pub locator: bool,
    pub note: Option<String>,
    pub saved_at: u64,
    pub misses: u64,
}

pub struct MemHost {
    pub host: String,
    pub entries: Vec<MemEntry>,
}

fn mem_entries(v: &Value) -> Vec<MemEntry> {
    let mut v: Vec<MemEntry> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| MemEntry {
            name: e["name"].as_str().unwrap_or("").to_string(),
            locator: e["locator"].as_bool().unwrap_or(false),
            note: e["note"].as_str().map(str::to_string),
            saved_at: e["saved_at"].as_u64().unwrap_or(0),
            misses: e["misses"].as_u64().unwrap_or(0),
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

/// This computer's own site memory, one entry per host (see aib's `session::memory`).
pub fn memory_hosts() -> Vec<MemHost> {
    let mut out: Vec<MemHost> = std::fs::read_dir(memory_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                return None;
            }
            let stem = path.file_stem()?.to_str()?.to_string();
            // the one colon a dev host:port can have becomes '_' in the file name (see
            // `session::memory::file`); a host is never written with a literal underscore
            let host = stem.replacen('_', ":", 1);
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            let entries: Vec<MemEntry> = v["entries"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(name, e)| MemEntry {
                    name: name.clone(),
                    locator: e["target"].is_object(),
                    note: e["note"].as_str().map(str::to_string),
                    saved_at: e["saved_at"].as_u64().unwrap_or(0),
                    misses: e["misses"].as_u64().unwrap_or(0),
                })
                .collect();
            (!entries.is_empty()).then(|| MemHost { host, entries })
        })
        .collect();
    out.sort_by(|a, b| a.host.cmp(&b.host));
    out
}

/// Another computer's site memory, fetched through its aib server.
pub fn remote_memory(r: &RemoteRow) -> Result<Vec<MemHost>, String> {
    let v = remote_call(r, serde_json::json!({"op": "memory_list"}))?;
    Ok(v["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| Some(MemHost { host: h["host"].as_str()?.to_string(), entries: mem_entries(&h["entries"]) }))
        .collect())
}

// ---- other computers ----

#[derive(Clone)]
pub struct RemoteRow {
    pub device_id: Option<String>,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub token: String,
}

/// The computers this one may control (what `aib remote add` saved).
pub fn trusted_pairing_ids() -> std::collections::HashSet<String> {
    let data = std::fs::read(local_root().join("trusted-ssh.json")).unwrap_or_default();
    serde_json::from_slice::<std::collections::HashMap<String, Value>>(&data)
        .unwrap_or_default()
        .into_keys()
        .map(|k| k.to_ascii_lowercase()) // discovered ids are always lowercase; match regardless of how the file was typed
        .collect()
}

pub fn remotes() -> Vec<RemoteRow> {
    let v: Value = std::fs::read_to_string(local_root().join("remotes.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let mut out: Vec<RemoteRow> = v
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(n, r)| Some(RemoteRow { device_id: r["device_id"].as_str().map(str::to_owned), name: n.clone(), host: r["host"].as_str()?.to_string(), port: u16::try_from(r["port"].as_u64()?).ok()?, token: r["token"].as_str()?.to_string() }))
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub struct ServerInfo {
    pub token: String,
    pub listen: String,
    pub allow: String,
}

/// What `aib serve` is set to (None before it ever ran).
pub fn server_info() -> Option<ServerInfo> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(local_root().join("server.json")).ok()?).ok()?;
    Some(ServerInfo { token: v["token"].as_str()?.to_string(), listen: v["listen"].as_str()?.to_string(), allow: v["allow"].as_str().unwrap_or("private").to_string() })
}

/// The address other computers reach this one at.
pub fn lan_address() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // nothing is sent: it asks the system which address it would use
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

/// Is something listening on this computer at `listen` ("0.0.0.0:7799")?
pub fn server_up(listen: &str) -> bool {
    let port = listen.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()).unwrap_or(7799);
    std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), std::time::Duration::from_millis(300)).is_ok()
}

// ---- another computer's evidence, fetched through its aib server ----

/// One request to a computer's server (see aib's `cli/remote.rs`): a line of JSON out, one back.
pub fn remote_call(r: &RemoteRow, mut req: Value) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::ToSocketAddrs;
    req["token"] = Value::String(r.token.clone());
    req["session"] = Value::String("default".into());
    let addr = (r.host.as_str(), r.port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)).map_err(|e| format!("{}: {e}", r.name))?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(20))).ok();
    s.write_all(format!("{req}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| format!("{}: {e}", r.name))?;
    let v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    if v["ok"].as_bool() == Some(true) { Ok(v) } else { Err(v["text"].as_str().unwrap_or("refused").to_string()) }
}

fn cache_root() -> PathBuf {
    local_root().join("remote-cache")
}

/// The runs of a computer's evidence trail, newest first.
pub fn remote_runs(r: &RemoteRow) -> Result<Vec<EvDir>, String> {
    let v = remote_call(r, serde_json::json!({"op": "evidence_runs"}))?;
    Ok(v["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let name = x["run"].as_str()?.to_string();
            Some(EvDir { path: cache_root().join(&r.name).join(&name), name, started: x["started"].as_u64()?, steps: x["steps"].as_u64()? as usize })
        })
        .collect())
}

/// The steps of one run on a computer; their screenshots are fetched when one is looked at.
pub fn remote_steps(r: &RemoteRow, run: &str) -> Result<Vec<Step>, String> {
    let v = remote_call(r, serde_json::json!({"op": "evidence_steps", "run": run}))?;
    Ok(steps_from_text(v["text"].as_str().unwrap_or(""), &cache_root().join(&r.name).join(run)))
}

/// A screenshot that lives on another computer: fetch it into the cache if it is not there yet.
pub fn ensure_remote_shot(path: &Path, remotes: &[RemoteRow]) {
    use base64::Engine;
    if path.exists() {
        return;
    }
    let Ok(rel) = path.strip_prefix(cache_root()) else { return };
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    let [remote, run, file] = parts.as_slice() else { return };
    let Some(r) = remotes.iter().find(|r| &r.name == remote) else { return };
    let Ok(v) = remote_call(r, serde_json::json!({"op": "evidence_shot", "run": run, "file": file})) else { return };
    if let Some(bytes) = v["data"].as_str().and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok()) {
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
        let _ = std::fs::write(path, bytes);
    }
}
