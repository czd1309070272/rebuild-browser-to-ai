//! Launching and closing the Chrome/Edge process (window mode, job object, leftover cleanup).

use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{
    path::PathBuf,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::{Instant, sleep},
};

use super::*;

pub struct Browser {
    pub cdp: Cdp,
    child: Child,
    profile: Profile,
}

/// How the browser runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// fast AI view, no window
    Headless,
    /// a real browser window kept off-screen (for sites that challenge headless browsers)
    Background,
    /// a window on screen, for a human step (login, verification)
    Visible,
}

/// Where a background window sits: off every screen.
pub const OFFSCREEN: (i64, i64) = (-10000, -10000);

pub const WINDOW: (i64, i64) = (1280, 860);

/// A browser left running on this profile by an aib that was killed or crashed (we hold the
/// profile lock, so nothing alive owns it). Chrome would hand our launch over to it and exit,
/// so close it first.
pub(super) async fn close_leftover(dir: &std::path::Path) {
    let Ok(s) = std::fs::read_to_string(dir.join("DevToolsActivePort")) else { return };
    let mut l = s.lines();
    let (Some(port), Some(path)) = (l.next(), l.next()) else { return };
    let url = format!("ws://127.0.0.1:{port}{path}");
    let Ok(Ok(cdp)) = tokio::time::timeout(Duration::from_secs(2), Cdp::connect(&url)).await else { return };
    eprintln!("aib: closing a browser an earlier aib left running on {}", dir.display());
    let _ = tokio::time::timeout(Duration::from_secs(2), cdp.send("Browser.close", json!({}), None)).await;
    drop(cdp);
    // gone once its debugging port stops answering
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await.is_err() {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    sleep(Duration::from_millis(300)).await; // let it release the profile files
}

/// Windows: put aib in a job object that kills everything in it when its last handle closes.
/// Only aib holds the handle and browsers inherit the job, so a browser never outlives aib,
/// however aib ends (killed, crashed). Other systems: the leftover check above.
pub(crate) fn tie_children_to_us() {
    #[cfg(windows)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe { win_job::join_kill_on_close() });
    }
}

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    type Handle = *mut c_void;

    #[repr(C)]
    struct BasicLimit {
        per_process_user_time: i64,
        per_job_user_time: i64,
        limit_flags: u32,
        min_working_set: usize,
        max_working_set: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    struct ExtendedLimit {
        basic: BasicLimit,
        io: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attrs: *mut c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(job: Handle, class: i32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn GetCurrentProcess() -> Handle;
    }
    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;

    /// The job handle is deliberately never closed: the system closes it when aib exits.
    pub unsafe fn join_kill_on_close() {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if job.is_null() {
                return;
            }
            let mut info: ExtendedLimit = std::mem::zeroed();
            info.basic.limit_flags = KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                EXTENDED_LIMIT_INFORMATION,
                &info as *const _ as *const c_void,
                std::mem::size_of::<ExtendedLimit>() as u32,
            );
            if ok == 0 || AssignProcessToJobObject(job, GetCurrentProcess()) == 0 {
                eprintln!("aib: could not tie the browser's lifetime to aib (it may outlive a killed aib)");
            }
        }
    }
}

/// Program names looked up on `PATH`, Chrome first, then the other Chromium browsers.
const PATH_NAMES: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chrome",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "microsoft-edge-stable",
    "msedge",
    "brave-browser",
    "brave",
];

/// The first of `names` that is a file in one of `dirs` (a `.exe` is tried too, for Windows).
fn which_in(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(|n| {
        dirs.iter().find_map(|d| {
            [d.join(n), d.join(format!("{n}.exe"))].into_iter().find(|p| p.is_file())
        })
    })
}

/// Where Chrome, Edge and friends live when installed the usual way, in the order to try.
fn known_paths() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    let env_dir = |k: &str| std::env::var(k).ok().filter(|s| !s.is_empty()).map(PathBuf::from);
    // Windows: machine-wide installs (the variables follow a moved or localised Program Files),
    // then the per-user install Chrome uses when it was set up without admin rights
    let mut roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter().filter_map(|k| env_dir(k)).collect();
    roots.extend([r"C:\Program Files", r"C:\Program Files (x86)"].map(PathBuf::from));
    let local = env_dir("LOCALAPPDATA");
    for rel in [r"Google\Chrome\Application\chrome.exe", r"Microsoft\Edge\Application\msedge.exe", r"BraveSoftware\Brave-Browser\Application\brave.exe"] {
        v.extend(roots.iter().map(|r| r.join(rel)));
        v.extend(local.iter().map(|l| l.join(rel)));
    }
    // Linux (including snap and the vendors' own /opt installs)
    for p in [
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/opt/google/chrome/chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/snap/bin/chromium",
        "/usr/bin/microsoft-edge",
        "/usr/bin/microsoft-edge-stable",
        "/opt/microsoft/msedge/msedge",
        "/usr/bin/brave-browser",
    ] {
        v.push(p.into());
    }
    // macOS, system-wide and per-user
    let mut apps: Vec<PathBuf> = vec!["/Applications".into()];
    apps.extend(env_dir("HOME").map(|h| h.join("Applications")));
    for rel in [
        "Google Chrome.app/Contents/MacOS/Google Chrome",
        "Chromium.app/Contents/MacOS/Chromium",
        "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "Brave Browser.app/Contents/MacOS/Brave Browser",
    ] {
        v.extend(apps.iter().map(|a| a.join(rel)));
    }
    v
}

/// Windows records where a browser was installed, wherever that was: `App Paths` in the registry.
#[cfg(windows)]
fn registered_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for exe in ["chrome.exe", "msedge.exe", "brave.exe"] {
        for hive in ["HKLM", "HKCU"] {
            let key = format!(r"{hive}\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
            let r = std::process::Command::new("reg").args(["query", &key, "/ve"]).output();
            let Ok(r) = r else { continue };
            // "    (Default)    REG_SZ    C:\...\chrome.exe"
            let text = String::from_utf8_lossy(&r.stdout);
            if let Some(path) = text.lines().find_map(|l| l.split("REG_SZ").nth(1)).map(|s| s.trim().trim_matches('"')) {
                if !path.is_empty() {
                    out.push(PathBuf::from(path));
                }
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn registered_paths() -> Vec<PathBuf> {
    Vec::new()
}

/// The browser to drive: `AIB_CHROME` if set, else Chrome, Edge, Chromium or Brave found in the
/// usual install places, on `PATH`, or (Windows) in the registry.
pub(super) fn find_chrome() -> Result<PathBuf> {
    if let Some(p) = std::env::var("AIB_CHROME").ok().filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(p.trim().trim_matches('"'));
        if p.is_file() {
            return Ok(p);
        }
        bail!("AIB_CHROME is set to {} but that file does not exist", p.display());
    }
    if let Some(p) = known_paths().into_iter().find(|p| p.is_file()) {
        return Ok(p);
    }
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(p) = which_in(&dirs, PATH_NAMES) {
        return Ok(p);
    }
    if let Some(p) = registered_paths().into_iter().find(|p| p.is_file()) {
        return Ok(p);
    }
    bail!("no Chrome, Edge, Chromium or Brave found (looked in the usual install places, on PATH and, on Windows, in the registry); install one or set AIB_CHROME to its executable")
}

#[cfg(test)]
mod find_tests {
    use super::*;

    #[test]
    fn finds_a_browser_on_a_path_list_and_prefers_chrome() {
        let d = std::env::temp_dir().join(format!("aib-which-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("msedge.exe"), b"").unwrap();
        assert_eq!(which_in(&[d.clone()], PATH_NAMES), Some(d.join("msedge.exe")));
        std::fs::write(d.join("chromium"), b"").unwrap();
        assert_eq!(which_in(&[d.clone()], PATH_NAMES), Some(d.join("chromium")));
        assert_eq!(which_in(&[d.join("nope")], PATH_NAMES), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_known_places_cover_every_system() {
        let v = known_paths();
        let has = |s: &str| v.iter().any(|p| p.to_string_lossy().contains(s));
        assert!(has("Chrome") && has("Edge") && has("snap") && has("Microsoft Edge.app"));
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LaunchArgs {
    common: Vec<String>,
    visible_features: String,
    automated_view_features: String,
    headless: Vec<String>,
    embedded_frames: Vec<String>,
    without_images: String,
    windowed: Vec<String>,
}

impl LaunchArgs {
    fn values(&self) -> impl Iterator<Item = &String> {
        self.common.iter()
            .chain([&self.visible_features, &self.automated_view_features, &self.without_images])
            .chain(&self.headless)
            .chain(&self.embedded_frames)
            .chain(&self.windowed)
    }

    fn load() -> Result<Self> {
        let defaults: Self = serde_json::from_str(include_str!("../../config/chrome-launch.json"))?;
        let exe = std::env::current_exe()?;
        let dir = exe.parent().context("locate AIB executable directory")?;
        let mut root = dir;
        if matches!(dir.file_name().and_then(|s| s.to_str()), Some("release" | "debug")) {
            if let Some(target) = dir.parent().filter(|p| p.ends_with("target")) {
                if let Some(repo) = target.parent().filter(|p| p.join("Cargo.toml").is_file()) {
                    root = repo;
                }
            }
        }
        let path = root.join("config").join("chrome-launch.json");
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(defaults),
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        };
        let config: Self = serde_json::from_slice(&data)
            .with_context(|| format!("parse {}", path.display()))?;
        for value in config.values() {
            if !defaults.values().any(|known| known == value) {
                bail!("unsupported Chrome argument {value:?} in {}", path.display());
            }
        }
        if !config.common.iter().any(|v| v == "--remote-debugging-port=0") {
            bail!("{} requires --remote-debugging-port=0 in common", path.display());
        }
        Ok(config)
    }
}

impl Browser {
    /// `profile`: reuse the one from a previous browser (hand-off); `None` acquires the default
    /// persistent profile.
    pub async fn launch(mode: Mode, profile: Option<Profile>) -> Result<Self> {
        super::access::policy()?;
        let args = LaunchArgs::load()?;
        let exe = find_chrome()?;
        let profile = profile.unwrap_or_else(Profile::acquire);
        std::fs::create_dir_all(&profile.path)?;
        tie_children_to_us();
        if profile.persistent {
            close_leftover(&profile.path).await;
        }
        // a reused profile still has the previous run's port file; reading it would connect to a dead port
        let _ = std::fs::remove_file(profile.path.join("DevToolsActivePort"));

        let mut cmd = Command::new(exe);
        cmd.args(&args.common);
        cmd.arg(if mode == Mode::Visible { &args.visible_features } else { &args.automated_view_features });
        match mode {
            Mode::Headless => {
                cmd.args(&args.headless);
                cmd.args(&args.embedded_frames);
                if !crate::vision::enabled() {
                    cmd.arg(&args.without_images);
                }
            }
            Mode::Background | Mode::Visible => {
                cmd.args(&args.windowed);
                cmd.arg(format!("--window-size={},{}", WINDOW.0, WINDOW.1));
                if mode == Mode::Background {
                    cmd.arg(format!("--window-position={},{}", OFFSCREEN.0, OFFSCREEN.1));
                    cmd.args(&args.embedded_frames);
                }
            }
        }
        let child = cmd
            .arg(format!("--user-data-dir={}", profile.path.display()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("spawn chrome")?;

        // Chrome writes the chosen port + browser ws path here once ready.
        let port_file = profile.path.join("DevToolsActivePort");
        let deadline = Instant::now() + Duration::from_secs(15);
        let ws_url = loop {
            if let Ok(s) = std::fs::read_to_string(&port_file) {
                let mut l = s.lines();
                if let (Some(port), Some(path)) = (l.next(), l.next()) {
                    break format!("ws://127.0.0.1:{port}{path}");
                }
            }
            if Instant::now() > deadline {
                bail!("timed out waiting for DevToolsActivePort");
            }
            sleep(Duration::from_millis(10)).await;
        };

        let cdp = Cdp::connect(&ws_url).await?;
        // Keep the hook live so changing the launcher switch also covers existing sessions.
        cdp.send("Fetch.enable", serde_json::json!({"patterns":[{"resourceType":"Document","requestStage":"Request"}]}), None).await?;
        Ok(Self { cdp, child, profile })
    }

    pub(super) async fn shutdown(&mut self, wait: Duration) {
        let _ = self.cdp.send("Browser.close", json!({}), None).await;
        let _ = tokio::time::timeout(wait, self.child.wait()).await;
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }

    #[cfg(all(windows, target_env = "msvc"))]
    pub(crate) fn process_id(&self) -> Option<u32> {
        self.child.id()
    }

    pub fn persistent(&self) -> bool {
        self.profile.persistent
    }

    pub fn profile_dir(&self) -> &std::path::Path {
        &self.profile.path
    }

    /// Wait until the user closes the browser (its process exits).
    pub async fn wait_exit(&mut self) {
        let _ = self.child.wait().await;
    }

    /// Close the browser but hand back the profile (still locked) for a re-launch.
    pub async fn close_keep(mut self) -> Profile {
        self.shutdown(Duration::from_secs(5)).await;
        self.profile
    }

    pub async fn close(mut self) {
        self.shutdown(Duration::from_secs(3)).await;
        if !self.profile.persistent {
            // profile files can stay locked briefly on Windows
            for _ in 0..10 {
                if std::fs::remove_dir_all(&self.profile.path).is_ok() {
                    break;
                }
                sleep(Duration::from_millis(100)).await;
            }
        }
    }

}
