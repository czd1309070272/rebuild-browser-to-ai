//! A persistent browsing session: one tab, element-id table, and actions on it.

use crate::cdp::{Browser, Cdp, Event, Mode, Profile, OFFSCREEN, WINDOW};
use crate::reform::{self, Element, Reformed};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tokio::{sync::broadcast::Receiver, time::timeout};

mod audit;
mod check;
mod emulate;
mod evaluate;
mod extract;
mod input;
mod js;
mod launch;
mod locator;
mod media;
mod memory;
mod nav;
pub mod record;
mod shot;
mod selection;
mod site;
mod tabs;
mod target;
mod visual;
mod wait;
mod waitfor;

pub use emulate::{Emu, Net, Viewport, net_preset, preset};
pub use launch::Checkpoint;
pub use site::{site_host, site_port};
use js::*;
use wait::*;

const BLOCKED: &[&str] = &[
    "*.woff", "*.woff2", "*.ttf", "*.otf", "*.mp4", "*.webm", "*.mp3",
    "*google-analytics.com*", "*googletagmanager.com*", "*doubleclick.net*",
    "*googlesyndication.com*", "*facebook.net*", "*hotjar.com*", "*clarity.ms*",
];

#[derive(Default, Debug, Clone, Copy)]
pub struct Timings {
    pub snapshot: Duration,
    pub reform: Duration,
}

struct Tab {
    target_id: String,
    sid: String,
}

pub struct Session {
    pub browser: std::sync::Arc<Browser>,
    connection: Cdp,
    named: bool,
    /// session id of the active tab (always `tabs[cur].sid`)
    sid: String,
    tabs: Vec<Tab>,
    cur: usize,
    /// every page target we have seen, so new ones (target=_blank, window.open) stand out
    known: HashSet<String>,
    elements: Vec<Element>,
    /// tab whose page `last` shows: ids carry over to the next snapshot only within that tab and
    /// that document (empty after a navigation by aib, which starts the numbering again)
    ids_sid: String,
    /// latest reformed page (the MCP layer paginates / expands regions from this)
    pub last: Option<Reformed>,
    mode: Mode,
    /// set when aib switched tabs on its own (a link opened a new tab, the tab closed); shown once
    pub tab_note: Option<String>,
    /// lines (ids stripped) shown by the previous scroll, so the next scroll only shows new ones
    pub last_view: std::collections::HashSet<String>,
    /// top of the previous scroll's viewport (content can lazy-load into an area already passed)
    pub last_view_top: Option<f64>,
    /// where the last `click_at` landed (viewport px), so the picture that follows can mark it
    pub last_click: Option<(f64, f64)>,
    /// dev mode: what the page did (console, network), and how far each reader has got
    pub log: Option<record::Shared>,
    pub receipt_at: u64,
    pub console_at: u64,
    pub net_at: u64,
    /// dev mode: what `emulate` set (screen, scheme, network, place), kept for new tabs and restarts
    emu: Emu,
    /// what the page looked like when `last` was taken (see `snapshot_if_changed`), and whether
    /// that kind of page can be judged by it (no frames, no shadow roots)
    snap_key: Option<String>,
    snap_cacheable: bool,
}

/// Per-tab setup: domains, DOM-quiet tracker, and (headless only) speed-ups.
async fn init_tab(cdp: &Cdp, sid: &str, mode: Mode) -> Result<()> {
    let s = Some(sid);
    let (r1, r2, r3, r4) = tokio::join!(
        cdp.send("Page.enable", json!({}), s),
        cdp.send("Network.enable", json!({}), s),
        cdp.send("DOM.enable", json!({}), s),
        cdp.send(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source": QUIET_JS, "runImmediately": true}),
            s
        ),
    );
    r1?;
    r2?;
    r3?;
    r4?;
    if crate::dev::enabled() {
        // what the page prints and throws, and what the browser itself complains about
        let _ = tokio::join!(cdp.send("Runtime.enable", json!({}), s), cdp.send("Log.enable", json!({}), s));
    }
    if mode == Mode::Headless {
        // speed-ups for the AI view only; a visible window (human steps) loads everything
        let _ = tokio::join!(
            cdp.send(
                "Emulation.setDeviceMetricsOverride",
                json!({"width": 1280, "height": 800, "deviceScaleFactor": 1, "mobile": false}),
                s
            ),
            cdp.send("Network.setBlockedURLs", json!({"urls": BLOCKED}), s),
        );
    }
    Ok(())
}

async fn attach(cdp: &Cdp, target_id: &str) -> Result<String> {
    let a = cdp
        .send("Target.attachToTarget", json!({"targetId": target_id, "flatten": true}), None)
        .await?;
    field(a.get(), "sessionId")
}

impl Session {
    pub async fn start(mode: Mode, profile: Option<Profile>) -> Result<Self> {
        let browser = std::sync::Arc::new(Browser::launch(mode, profile).await?);
        let cdp = &browser.cdp;
        let log = crate::dev::enabled().then(|| record::spawn(cdp));
        wait::track_requests(cdp);
        Self::attach_page(browser, mode, log, false).await
    }

    pub(crate) fn is_lane(&self) -> bool { self.named }

    pub(crate) fn shared(&self) -> bool {
        self.named || std::sync::Arc::strong_count(&self.browser) > 1
    }

    pub(crate) async fn fork(&self) -> Result<Self> {
        Self::attach_page(self.browser.clone(), self.mode, self.log.clone(), true).await
    }

    async fn attach_page(browser: std::sync::Arc<Browser>, mode: Mode, log: Option<record::Shared>, named: bool) -> Result<Self> {
        let connection = if named { browser.cdp.for_lane() } else { browser.cdp.clone() };
        let cdp = &connection;
        let t = cdp.send("Target.createTarget", json!({"url": "about:blank", "background":named}), None).await?;
        let target_id = field(t.get(), "targetId")?;
        let sid = match async {
            let sid = attach(cdp, &target_id).await?;
            init_tab(cdp, &sid, mode).await?;
            Ok::<_, anyhow::Error>(sid)
        }.await {
            Ok(sid) => sid,
            Err(e) => {
                let _ = cdp.send("Target.closeTarget", json!({"targetId":target_id}), None).await;
                if let Ok(owner) = std::sync::Arc::try_unwrap(browser) { owner.close().await; }
                return Err(e);
            }
        };

        let mut known = HashSet::new();
        if let Ok(r) = cdp.send("Target.getTargets", json!({}), None).await {
            if let Ok(v) = serde_json::from_str::<Value>(r.get()) {
                for t in v["targetInfos"].as_array().into_iter().flatten() {
                    if let Some(id) = t["targetId"].as_str() {
                        known.insert(id.to_string());
                    }
                }
            }
        }
        known.insert(target_id.clone());
        let tabs = vec![Tab { target_id, sid: sid.clone() }];
        Ok(Self { browser, connection, named, sid, tabs, cur: 0, known, elements: Vec::new(), ids_sid: String::new(), last: None, mode, tab_note: None, last_view: Default::default(), last_view_top: None, last_click: None, log, receipt_at: 0, console_at: 0, net_at: 0, emu: Emu::default(), snap_key: None, snap_cacheable: false })
    }

    // ---------- tabs ----------

    async fn eval(&self, expr: &str) -> Result<Value> {
        let r = self
            .cdp()
            .send("Runtime.evaluate", json!({"expression": expr, "returnByValue": true}), self.s())
            .await?;
        let v: Value = serde_json::from_str(r.get())?;
        Ok(v["result"]["value"].clone())
    }

    pub fn cdp(&self) -> &Cdp {
        &self.connection
    }

    fn s(&self) -> Option<&str> {
        Some(self.sid.as_str())
    }

    pub async fn close(self) {
        if self.named {
            for tab in self.tabs {
                let _ = self.browser.cdp.for_lane().send("Target.closeTarget", json!({"targetId":tab.target_id}), None).await;
            }
        }
        if let Ok(owner) = std::sync::Arc::try_unwrap(self.browser) {
            owner.close().await;
        }
    }

    /// A browser command went unanswered: the page is frozen, this session is not usable.
    pub fn stalled(&self) -> bool {
        self.cdp().stalled()
    }

    // ---------- navigation / reading ----------

}

fn field(raw: &str, key: &str) -> Result<String> {
    let v: Value = serde_json::from_str(raw)?;
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::to_owned)
        .with_context(|| format!("missing {key}"))
}
