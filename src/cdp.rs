//! Thin CDP client: one WebSocket, raw-value responses (no intermediate Value tree).

use anyhow::{Context, Result, anyhow, bail};
use std::fs::File;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    sync::{broadcast, mpsc, oneshot},
    time::{Instant, sleep},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

type Reply = Result<Box<RawValue>, String>;
/// How long one browser command may stay unanswered.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);

type Pending =Arc<Mutex<HashMap<u64, oneshot::Sender<Reply>>>>;

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct Event {
    pub method: String,
    pub session_id: Option<String>,
    pub params: Box<RawValue>,
}

#[derive(Deserialize)]
struct Incoming {
    id: Option<u64>,
    method: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    result: Option<Box<RawValue>>,
    error: Option<Value>,
    params: Option<Box<RawValue>>,
}

pub struct Cdp {
    tx: mpsc::UnboundedSender<Message>,
    next_id: AtomicU64,
    pending: Pending,
    events: broadcast::Sender<Event>,
    /// set once a command went unanswered: the page is frozen, so later commands fail at once
    stalled: std::sync::atomic::AtomicBool,
}

impl Cdp {
    pub fn stalled(&self) -> bool {
        self.stalled.load(Ordering::Relaxed)
    }

    pub async fn connect(ws_url: &str) -> Result<Self> {
        let (ws, _) = connect_async(ws_url).await.context("ws connect")?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let pending: Pending = Arc::default();
        let (events, _) = broadcast::channel(1024);

        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if sink.send(m).await.is_err() {
                    break;
                }
            }
        });

        let (p, ev) = (pending.clone(), events.clone());
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(t) = msg else { continue };
                let Ok(inc) = serde_json::from_str::<Incoming>(t.as_str()) else {
                    continue;
                };
                if let Some(id) = inc.id {
                    let reply = match (inc.result, inc.error) {
                        (_, Some(e)) => Err(e.to_string()),
                        (Some(r), None) => Ok(r),
                        (None, None) => Ok(RawValue::from_string("{}".into()).unwrap()),
                    };
                    if let Some(s) = p.lock().unwrap().remove(&id) {
                        let _ = s.send(reply);
                    }
                } else if let (Some(method), Some(params)) = (inc.method, inc.params) {
                    let _ = ev.send(Event { method, session_id: inc.session_id, params });
                }
            }
            // connection closed: fail everything still waiting
            for (_, s) in p.lock().unwrap().drain() {
                let _ = s.send(Err("connection closed".into()));
            }
        });

        Ok(Self { tx, next_id: AtomicU64::new(1), pending, events, stalled: Default::default() })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Send a command and return the raw `result` JSON.
    pub async fn send(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<Box<RawValue>> {
        if self.stalled() && method != "Browser.close" {
            bail!("{method}: the browser stopped answering earlier (the page is frozen or blocked by a dialog)");
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (otx, orx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, otx);
        self.tx
            .send(Message::text(msg.to_string()))
            .map_err(|_| anyhow!("ws writer closed"))?;
        // A frozen page, a blocking dialog or a stuck renderer never answers: fail instead of
        // leaving the caller waiting forever.
        match tokio::time::timeout(SEND_TIMEOUT, orx).await {
            Ok(Ok(Ok(r))) => Ok(r),
            Ok(Ok(Err(e))) => bail!("{method}: {e}"),
            Ok(Err(_)) => bail!("{method}: dropped"),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                self.stalled.store(true, Ordering::Relaxed);
                bail!(
                    "{method}: the browser did not answer within {} s (the page may be frozen or blocked by a dialog)",
                    SEND_TIMEOUT.as_secs()
                )
            }
        }
    }
}

/// Browser profile dir. Persistent by default so logins survive between runs; held under an
/// exclusive lock (Windows) so two aib processes never share one Chrome profile.
pub struct Profile {
    pub path: PathBuf,
    pub persistent: bool,
    _lock: Option<File>,
}

impl Profile {
    /// `AIB_PROFILE=<dir>` overrides the location, `AIB_PROFILE=temp` forces a throwaway profile.
    pub fn acquire() -> Self {
        let custom = std::env::var("AIB_PROFILE").ok();
        if custom.as_deref() == Some("temp") {
            return Self::temp();
        }
        let path = custom.map(PathBuf::from).unwrap_or_else(default_profile_dir);
        if std::fs::create_dir_all(&path).is_ok() {
            if let Some(lock) = try_lock(&path) {
                return Self { path, persistent: true, _lock: Some(lock) };
            }
            eprintln!("aib: profile {} is in use by another aib; using a temporary profile", path.display());
        }
        Self::temp()
    }

    /// The saved profile or an error saying who holds it (for `aib login`: a temporary profile
    /// would throw the login away).
    pub fn acquire_persistent() -> Result<Self> {
        let path = std::env::var("AIB_PROFILE").ok().filter(|p| p != "temp").map(PathBuf::from).unwrap_or_else(default_profile_dir);
        std::fs::create_dir_all(&path)?;
        match try_lock(&path) {
            Some(lock) => Ok(Self { path, persistent: true, _lock: Some(lock) }),
            None => anyhow::bail!(
                "the aib profile {} is in use by another aib (usually the MCP server of an AI session). \
Close that session, or ask the AI to open the site and hand it to you (handoff) to sign in there.",
                path.display()
            ),
        }
    }

    fn temp() -> Self {
        let path = std::env::temp_dir().join(format!("aib-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Self { path, persistent: false, _lock: None }
    }
}

fn default_profile_dir() -> PathBuf {
    if let Ok(d) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(d).join("aib").join("profile");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local").join("share").join("aib").join("profile")
}

fn try_lock(dir: &std::path::Path) -> Option<File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0); // exclusive: a second open fails while we hold it
    }
    o.open(dir.join("aib.lock")).ok()
}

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

impl Browser {
    /// `profile`: reuse the one from a previous browser (hand-off); `None` acquires the default
    /// persistent profile.
    pub async fn launch(mode: Mode, profile: Option<Profile>) -> Result<Self> {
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
        cmd.args([
            "--remote-debugging-port=0",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-sync",
            "--disable-default-apps",
            "--disable-component-update",
            "--disable-renderer-backgrounding",
            "--disable-features=Translate,MediaRouter",
            "--mute-audio",
            "--hide-scrollbars",
            "about:blank",
        ]);
        match mode {
            Mode::Headless => {
                cmd.args(["--headless=new", "--blink-settings=imagesEnabled=false"]);
            }
            Mode::Background | Mode::Visible => {
                // a window nobody looks at must not be throttled (it is the AI's view)
                cmd.args(["--disable-backgrounding-occluded-windows", "--disable-background-timer-throttling"]);
                cmd.arg(format!("--window-size={},{}", WINDOW.0, WINDOW.1));
                if mode == Mode::Background {
                    cmd.arg(format!("--window-position={},{}", OFFSCREEN.0, OFFSCREEN.1));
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
        Ok(Self { cdp, child, profile })
    }

    async fn shutdown(&mut self, wait: Duration) {
        let _ = self.cdp.send("Browser.close", json!({}), None).await;
        let _ = tokio::time::timeout(wait, self.child.wait()).await;
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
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

/// A browser left running on this profile by an aib that was killed or crashed (we hold the
/// profile lock, so nothing alive owns it). Chrome would hand our launch over to it and exit,
/// so close it first.
async fn close_leftover(dir: &std::path::Path) {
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
fn tie_children_to_us() {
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

fn find_chrome() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("AIB_CHROME") {
        return Ok(p.into());
    }
    let candidates = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ];
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
        .ok_or_else(|| anyhow!("no Chrome/Edge found; set AIB_CHROME"))
}
