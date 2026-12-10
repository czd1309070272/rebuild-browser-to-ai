//! Knowing when a page is done: DOM-quiet tracking, loaders, navigation events after an action.

use super::*;

pub(super) const SETTLE_CAP: Duration = Duration::from_millis(2000);

pub(super) fn quiet_ms() -> f64 {
    // DOM must be unchanged this long before we snapshot; override with AIB_QUIET_MS
    std::env::var("AIB_QUIET_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(150.0)
}

#[derive(Default)]
pub(super) struct Nav {
    started: bool,
    loaded: bool,
    /// fetch / XHR / document requests started by the action and not finished yet
    pending: HashSet<String>,
    /// history.pushState / hash change (client-side route change)
    soft_nav: bool,
    /// registrable-ish site of the page ("github.com"), to ignore third-party requests
    site: String,
}

/// "api.github.com" -> "github.com", "www.bilibili.com" -> "bilibili.com" (last two labels; good
/// enough to tell first-party from third-party without a public-suffix list).
pub(super) fn site_of(host: &str) -> String {
    let parts: Vec<&str> = host.trim_end_matches('.').split('.').collect();
    if parts.len() <= 2 {
        return host.to_string();
    }
    parts[parts.len() - 2..].join(".")
}

pub(super) async fn wait_loaded(events: &mut Receiver<Event>, sid: &str, cap: Duration) {
    let hard = Instant::now() + cap;
    loop {
        let left = hard.saturating_duration_since(Instant::now());
        let Ok(Ok(ev)) = timeout(left, events.recv()).await else { return };
        if ev.session_id.as_deref() == Some(sid) && ev.method == "Page.loadEventFired" {
            return;
        }
    }
}

/// fetch / XHR requests that have been sent and not answered yet, per tab and request id
fn inflight() -> &'static std::sync::Mutex<std::collections::HashMap<(String, String), Instant>> {
    static M: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<(String, String), Instant>>> = std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

/// How long a request may be on its way and still hold up the reading of a page. A page whose data
/// is still coming (a list fetched after load) is not worth reading yet; a long poll that never
/// answers must not hold it up for ever.
const YOUNG_REQUEST: Duration = Duration::from_millis(1500);

/// Follow the page's own data requests on every tab, so `settle` knows when they are still out.
pub(super) fn track_requests(cdp: &Cdp) {
    inflight().lock().unwrap().clear();
    let mut rx = cdp.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(e) => {
                    let sid = e.session_id.clone().unwrap_or_default();
                    match e.method.as_str() {
                        "Network.requestWillBeSent" => {
                            let Ok(v) = serde_json::from_str::<Value>(e.params.get()) else { continue };
                            if matches!(v["type"].as_str(), Some("Fetch" | "XHR")) {
                                if let Some(id) = v["requestId"].as_str() {
                                    inflight().lock().unwrap().insert((sid, id.to_string()), Instant::now());
                                }
                            }
                        }
                        "Network.loadingFinished" | "Network.loadingFailed" => {
                            if let Ok(v) = serde_json::from_str::<Value>(e.params.get()) {
                                if let Some(id) = v["requestId"].as_str() {
                                    inflight().lock().unwrap().remove(&(sid, id.to_string()));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
}

fn data_on_its_way(s: Option<&str>) -> bool {
    let Some(s) = s else { return false };
    inflight().lock().unwrap().iter().any(|((sid, _), t)| sid == s && t.elapsed() < YOUNG_REQUEST)
}

/// [ms since the DOM last changed, ms until the page's own finite animations and transitions end]:
/// a menu that slides in or a dialog that fades in is not at rest yet, and a picture taken or a
/// click made halfway lands on something that is still moving. Endless animations (spinners) are
/// not waited for.
const REST_JS: &str = "(()=>{let a=0;try{for(const n of document.getAnimations()){if(n.playState!=='running')continue;\
const t=n.effect&&n.effect.getComputedTiming();if(!t||!isFinite(t.endTime))continue;\
const left=(t.endTime-(n.currentTime||0))/Math.abs(n.playbackRate||1);if(left>a)a=left}}catch(e){}\
return [performance.now()-(window.__aibLast||0),a]})()";

/// The longest a still-running animation holds a page up (a long one is not worth the wait).
const ANIMATION_CAP_MS: f64 = 700.0;

pub(super) async fn settle(cdp: &Cdp, s: Option<&str>) {
    let quiet_ms = quiet_ms();
    let end = Instant::now() + SETTLE_CAP;
    let anim_end = Instant::now() + Duration::from_millis(ANIMATION_CAP_MS as u64);
    while Instant::now() < end {
        let r = cdp.send("Runtime.evaluate", json!({"expression": REST_JS, "returnByValue": true}), s).await;
        let v = r.ok().and_then(|r| serde_json::from_str::<Value>(r.get()).ok()).map(|v| v["result"]["value"].clone());
        let quiet = v.as_ref().and_then(|v| v[0].as_f64()).unwrap_or(quiet_ms);
        let moving = v.as_ref().and_then(|v| v[1].as_f64()).unwrap_or(0.0);
        let out = data_on_its_way(s);
        let animating = moving > 16.0 && Instant::now() < anim_end;
        if quiet >= quiet_ms && !out && !animating {
            return;
        }
        // when only a request is out, look again soon: its answer will change the page
        let mut pause = if quiet >= quiet_ms { 40.0 } else { (quiet_ms - quiet).max(10.0) };
        if animating && quiet >= quiet_ms {
            pause = moving.min(ANIMATION_CAP_MS).clamp(20.0, 250.0);
        }
        tokio::time::sleep(Duration::from_millis(pause as u64)).await;
    }
}

impl Session {
    /// New tabs start at about:blank: wait until they have really loaded something.
    pub(super) async fn wait_ready(&self) {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            let r = self
                .cdp()
                .send(
                    "Runtime.evaluate",
                    json!({"expression": "document.readyState+'|'+location.href", "returnByValue": true}),
                    self.s(),
                )
                .await;
            let v = r
                .ok()
                .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
                .and_then(|v| v["result"]["value"].as_str().map(str::to_owned))
                .unwrap_or_default();
            if v.starts_with("complete|") && !v.ends_with("|about:blank") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        settle(self.cdp(), self.s()).await;
    }

    /// Wait for the DOM to go quiet (used before re-reading a page a human may have just changed).
    pub async fn wait_idle(&mut self) {
        settle(self.cdp(), self.s()).await;
        self.sync_tabs().await; // the user may have opened or closed tabs in the visible window
    }

    /// A visible loading indicator (busy region, progress bar, skeleton, spinner, "loading" image)
    /// near the top of a freshly loaded page means content is still on its way: wait for it to go
    /// away (capped, so a page with a permanent spinner costs at most LOADER_CAP once).
    pub(super) async fn wait_loaders(&self) {
        const LOADER_CAP: Duration = Duration::from_millis(4000);
        let end = Instant::now() + LOADER_CAP;
        let mut waited = false;
        while Instant::now() < end {
            let busy = self.eval(LOADER_JS).await.ok().and_then(|v| v.as_bool()).unwrap_or(false);
            if !busy {
                break;
            }
            // a placeholder that stays while nothing happens (skeleton cards waiting for a scroll,
            // images the fast view never loads) is not going away: stop waiting for it
            let idle_ms = self.eval(ACTIVITY_JS).await.ok().and_then(|v| v.as_f64()).unwrap_or(f64::MAX);
            if idle_ms > 1000.0 {
                break;
            }
            waited = true;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if waited {
            settle(self.cdp(), self.s()).await;
        }
    }

    /// Visible text of the page, trimmed and capped (empty while it is navigating).
    pub(super) async fn page_text(&self) -> String {
        self.eval("(document.body&&document.body.innerText||'').trim().slice(0,200)")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// A page with almost no text right after loading is usually a loader: a JS interstitial that
    /// redirects by itself, or an app shell still fetching. Give it a few seconds to fill in.
    pub(super) async fn wait_content(&self) {
        const ENOUGH: usize = 80;
        const LOADER_WORDS: &[&str] = &[
            "loading", "please wait", "redirect", "just a moment", "载入", "加载", "请稍候", "跳转", "正在",
        ];
        // a small page is only a loader if it is practically empty or says it is loading;
        // a genuinely short page (a confirmation, a tiny result) is left alone
        let looks_like_loader = |t: &str| {
            let n = t.chars().count();
            n < ENOUGH && (n < 5 || LOADER_WORDS.iter().any(|w| t.to_lowercase().contains(w)))
        };
        if !looks_like_loader(&self.page_text().await) {
            return;
        }
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if !looks_like_loader(&self.page_text().await) {
                break;
            }
        }
        // whatever arrived (possibly after a redirect): let it finish rendering
        let r_end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < r_end {
            let st = self.eval("document.readyState").await.ok();
            if st.as_ref().and_then(|v| v.as_str()) == Some("complete") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        settle(self.cdp(), self.s()).await;
    }

    /// After an action: give a navigation a short grace period to show up, let the DOM go
    /// quiet, and if a navigation started wait for it to load and settle too.
    pub(super) async fn after_action(&mut self, ev: &mut Receiver<Event>) {
        self.after_action_grace(ev, 100).await;
    }

    /// `grace_ms`: how long to wait for the action to start a navigation or a request. Actions that
    /// cannot navigate (typing without Enter, a checkbox) need only a moment; a click on a link or
    /// a button, or Enter in a field, may submit a form a few ms later.
    pub(super) async fn after_action_grace(&mut self, ev: &mut Receiver<Event>, grace_ms: u64) {
        let mut nav = Nav::default();
        // only the page's own site counts as "content still loading" (not analytics, ads, beacons)
        nav.site = self
            .eval("location.hostname")
            .await
            .ok()
            .and_then(|v| v.as_str().map(site_of))
            .unwrap_or_default();
        // grace: form submits / handlers can take a few ms to request navigation
        let grace_end = Instant::now() + Duration::from_millis(grace_ms);
        loop {
            let left = grace_end.saturating_duration_since(Instant::now());
            match timeout(left, ev.recv()).await {
                Ok(Ok(e)) => nav.note(&self.sid, &e),
                _ => break,
            }
        }
        if !nav.started {
            settle(self.cdp(), self.s()).await;
            while let Ok(e) = ev.try_recv() {
                nav.note(&self.sid, &e);
            }
        }
        // a click may have opened a new tab (target=_blank / window.open): follow it like a user would
        if self.sync_tabs().await {
            return;
        }
        if nav.started {
            let hard = Instant::now() + Duration::from_secs(10);
            while !nav.loaded {
                let left = hard.saturating_duration_since(Instant::now());
                match timeout(left, ev.recv()).await {
                    Ok(Ok(e)) => nav.note(&self.sid, &e),
                    _ => break,
                }
            }
            settle(self.cdp(), self.s()).await;
            self.wait_content().await;
            self.wait_loaders().await;
        }
        // Client-side navigation and live updates: the click started fetch/XHR requests and the DOM
        // stays quiet until they return. Wait for them (capped: long-polling never finishes).
        if !nav.pending.is_empty() || nav.soft_nav {
            let hard = Instant::now() + Duration::from_secs(3);
            while !nav.pending.is_empty() && Instant::now() < hard {
                match timeout(Duration::from_millis(250), ev.recv()).await {
                    Ok(Ok(e)) => nav.note(&self.sid, &e),
                    Ok(Err(_)) => break,
                    Err(_) => {}
                }
            }
            settle(self.cdp(), self.s()).await;
        }
    }

}

impl Nav {
    pub(super) fn note(&mut self, sid: &str, e: &Event) {
        if e.session_id.as_deref() != Some(sid) {
            return;
        }
        match e.method.as_str() {
            "Page.frameRequestedNavigation" | "Page.frameStartedLoading" => {
                self.started = true;
                self.loaded = false;
            }
            "Page.loadEventFired" => self.loaded = true,
            // a route change of a single-page app (history.pushState) starts loading, then reports
            // a same-document navigation, and never fires a load event: that report is its end
            "Page.navigatedWithinDocument" => {
                self.soft_nav = true;
                self.loaded = true;
            }
            "Network.requestWillBeSent" => {
                if let Ok(v) = serde_json::from_str::<Value>(e.params.get()) {
                    let host = v["request"]["url"].as_str().and_then(|u| u.split("//").nth(1)).and_then(|r| r.split(['/', ':', '?']).next()).unwrap_or("");
                    let first_party = self.site.is_empty() || site_of(host) == self.site;
                    if first_party && matches!(v["type"].as_str(), Some("Fetch" | "XHR" | "Document")) {
                        if let Some(id) = v["requestId"].as_str() {
                            self.pending.insert(id.to_string());
                        }
                    }
                }
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                if !self.pending.is_empty() {
                    if let Ok(v) = serde_json::from_str::<Value>(e.params.get()) {
                        if let Some(id) = v["requestId"].as_str() {
                            self.pending.remove(id);
                        }
                    }
                }
            }
            _ => {}
        }
    }

}
