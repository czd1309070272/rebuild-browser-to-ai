//! Launching and closing the Chrome/Edge process (window mode, job object, leftover cleanup).

use anyhow::{Context, Result, anyhow, bail};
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
pub(super) fn tie_children_to_us() {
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

pub(super) fn find_chrome() -> Result<PathBuf> {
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
                cmd.arg("--headless=new");
                // pictures only cost time, unless the reader can look at them
                if !crate::vision::enabled() {
                    cmd.arg("--blink-settings=imagesEnabled=false");
                }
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

    pub(super) async fn shutdown(&mut self, wait: Duration) {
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
