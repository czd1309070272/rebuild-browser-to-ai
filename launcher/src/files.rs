//! The files aib leaves on disk: sessions and logs, the evidence trail; and the skills this
//! launcher can install.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where aib keeps sessions and evidence: `AIB_HOME`, or `.aib` in the user's folder (see aib's own
/// `home.rs`: a packaged app's writes under %LOCALAPPDATA% are redirected, so that is not used).
fn local_root() -> PathBuf {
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

/// Where earlier versions kept it.
fn old_evidence_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("aib").join("evidence")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| ".".into()))
}

// ---- evidence ----

pub struct EvDir {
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
            Some(EvDir { path: e.path(), started, steps })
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
    std::fs::read_to_string(dir.join("log.jsonl"))
        .unwrap_or_default()
        .lines()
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
            shot: v["shot"].as_str().map(|f| dir.join(f)),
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

// ---- other computers ----

pub struct RemoteRow {
    pub name: String,
    pub host: String,
    pub port: u16,
}

/// The computers this one may control (what `aib remote add` saved).
pub fn remotes() -> Vec<RemoteRow> {
    let v: Value = std::fs::read_to_string(local_root().join("remotes.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let mut out: Vec<RemoteRow> = v
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(n, r)| Some(RemoteRow { name: n.clone(), host: r["host"].as_str()?.to_string(), port: u16::try_from(r["port"].as_u64()?).ok()? }))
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
