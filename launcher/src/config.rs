//! What the launcher remembers between runs.

use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    /// development mode (AIB_DEV): console, network, check, evaluate and the like
    pub dev: bool,
    /// the picture view (AIB_VISION): screenshots and click-at
    pub vision: bool,
    /// a visible browser window instead of the headless one (AIB_HEADED)
    pub headed: bool,
    /// a throw-away browser profile (AIB_PROFILE=temp) instead of the saved one with its logins
    pub temp_profile: bool,
    /// the evidence trail (AIB_EVIDENCE=off when false)
    pub evidence: bool,
    /// a session closes after this many idle minutes (AIB_DAEMON_IDLE)
    pub idle_min: u32,
    pub name: String,
    pub url: String,
    /// path of aib.exe when it is not next to the launcher
    pub exe: String,
}

impl Default for Config {
    fn default() -> Self {
        Self { dev: false, vision: false, headed: false, temp_profile: false, evidence: true, idle_min: 30, name: "default".into(), url: "about:blank".into(), exe: String::new() }
    }
}

fn file() -> PathBuf {
    let root = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".config"));
    root.join("aib-launcher").join("config.json")
}

impl Config {
    pub fn load() -> Self {
        let mut c = Self::default();
        let Some(v) = std::fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { return c };
        let b = |k: &str, d: bool| v[k].as_bool().unwrap_or(d);
        c.dev = b("dev", c.dev);
        c.vision = b("vision", c.vision);
        c.headed = b("headed", c.headed);
        c.temp_profile = b("temp_profile", c.temp_profile);
        c.evidence = b("evidence", c.evidence);
        c.idle_min = v["idle_min"].as_u64().map_or(c.idle_min, |n| n.clamp(1, 1440) as u32);
        for (slot, key) in [(&mut c.name, "name"), (&mut c.url, "url"), (&mut c.exe, "exe")] {
            if let Some(s) = v[key].as_str() {
                *slot = s.to_string();
            }
        }
        c
    }

    pub fn save(&self) {
        let v = json!({"dev": self.dev, "vision": self.vision, "headed": self.headed, "temp_profile": self.temp_profile,
            "evidence": self.evidence, "idle_min": self.idle_min, "name": self.name, "url": self.url, "exe": self.exe});
        let f = file();
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, serde_json::to_string_pretty(&v).unwrap_or_default());
    }

    /// The environment a new session is started with.
    pub fn env(&self) -> Vec<(String, String)> {
        let mut e = Vec::new();
        let mut on = |cond: bool, k: &str, v: &str| {
            if cond {
                e.push((k.to_string(), v.to_string()));
            }
        };
        on(self.dev, "AIB_DEV", "1");
        on(self.vision, "AIB_VISION", "1");
        on(self.headed, "AIB_HEADED", "1");
        on(self.temp_profile, "AIB_PROFILE", "temp");
        on(!self.evidence, "AIB_EVIDENCE", "off");
        e.push(("AIB_DAEMON_IDLE".into(), (self.idle_min * 60).to_string()));
        e
    }

    /// The same, for an MCP client's configuration (the idle time is for command-line sessions only).
    pub fn mcp_env(&self) -> Vec<(String, String)> {
        self.env().into_iter().filter(|(k, _)| k != "AIB_DAEMON_IDLE").collect()
    }
}
