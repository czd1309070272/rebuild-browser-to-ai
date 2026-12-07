//! A persistent browsing session: one tab, element-id table, and actions on it.

use crate::cdp::{Browser, Cdp, Event, Mode, Profile, OFFSCREEN, WINDOW};
use crate::reform::{self, Element, Reformed};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tokio::{sync::broadcast::Receiver, time::timeout};

const BLOCKED: &[&str] = &[
    "*.woff", "*.woff2", "*.ttf", "*.otf", "*.mp4", "*.webm", "*.mp3",
    "*google-analytics.com*", "*googletagmanager.com*", "*doubleclick.net*",
    "*googlesyndication.com*", "*facebook.net*", "*hotjar.com*", "*clarity.ms*",
];

const QUIET_JS: &str = "window.__aibLast=performance.now();\
new MutationObserver(()=>{window.__aibLast=performance.now()})\
.observe(document,{subtree:true,childList:true,characterData:true});";

/// How a field takes a value: "text" (typed), "picker" (date/time/colour/range: set the value),
/// "file", or why it can't ("disabled", "readonly").
const PREPARE_JS: &str = "function(){const t=(this.type||'').toLowerCase();\
if(this.disabled||this.getAttribute('aria-disabled')==='true')return 'disabled';\
if(this.getAttribute('role')==='combobox'&&(this.readOnly||!/^(INPUT|TEXTAREA)$/.test(this.tagName)&&!this.isContentEditable))return 'pick';if(this.readOnly||this.getAttribute('aria-readonly')==='true')return 'readonly';\
if(this.tagName==='INPUT'&&t==='file')return 'file';\
if(this.tagName==='INPUT'&&['date','time','datetime-local','month','week','color','range'].includes(t))return 'picker';\
if(this.tagName==='INPUT')return ['checkbox','radio','button','submit','reset','image','hidden'].includes(t)?'notext':'text';\
if(this.tagName==='TEXTAREA'||this.isContentEditable||['textbox','searchbox','combobox'].includes(this.getAttribute('role')))return 'text';\
if(this.querySelector('[contenteditable=\"\"],[contenteditable=true],textarea,input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=hidden])'))return 'text';\
return 'notext'}";

/// Select a field's whole content so typing replaces it (inputs, textareas, editable regions).
const SELECT_ALL_JS: &str = "function(){if(this.select){try{this.select();return}catch(e){}}\
const ed=this.isContentEditable?this:this.querySelector('[contenteditable=\"\"],[contenteditable=true]');\
if(ed){ed.focus();const r=document.createRange();r.selectNodeContents(ed);\
const s=getSelection();s.removeAllRanges();s.addRange(r)}}";

/// Set a value through the native setter (frameworks see it) and fire input + change.
const SET_VALUE_JS: &str = "function(v){const d=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');\
d.set.call(this,v);this.dispatchEvent(new Event('input',{bubbles:true}));\
this.dispatchEvent(new Event('change',{bubbles:true}));return this.value}";

fn picker_format(ty: &str) -> &'static str {
    match ty {
        "date" => "YYYY-MM-DD",
        "time" => "HH:MM (24-hour)",
        "datetime-local" => "YYYY-MM-DDTHH:MM",
        "month" => "YYYY-MM",
        "week" => "YYYY-Www",
        "color" => "#rrggbb",
        "range" => "a number within its range (and step)",
        _ => "its own format",
    }
}

/// Milliseconds since the page last did something: a DOM change or a finished resource.
const ACTIVITY_JS: &str = "(()=>{const now=performance.now();let last=window.__aibLast||0;\
for(const e of performance.getEntriesByType('resource'))if(e.responseEnd>last)last=e.responseEnd;\
return now-last})()";

/// Is a loading indicator showing on the first screen?
const LOADER_JS: &str = "(()=>{const q='[aria-busy=\"true\"],[role=progressbar]:not([aria-valuenow]),img[alt*=\"loading\" i],[aria-label*=\"loading\" i],[aria-label*=\"加载\"],[class*=\"skeleton\" i],[class*=\"spinner\" i],[class*=\"loading\" i]';\
for(const e of document.querySelectorAll(q)){const r=e.getBoundingClientRect();\
if(r.width<4||r.height<4||r.bottom<0||r.top>innerHeight)continue;\
const st=getComputedStyle(e);if(st.visibility==='hidden'||st.display==='none'||+st.opacity===0)continue;\
return true}return false})()";

/// Separators of a cascader path ("Zhejiang / Hangzhou / West Lake").
const PATH_SEPS: &[char] = &['/', '>', '›', '／'];

/// Called on a dropdown's field: find a visible option whose text matches (exact, then
/// case-insensitive). The field itself and what sits inside its box (chosen tags, the current
/// value) are not options. Prefer items of list/menu/popup containers, then the last match
/// (popups render late in the page). Returns its on-screen centre, scrolled into view.
/// Remember what is on screen before a field is picked from, so PICK_JS only takes options that
/// the field brought up.
const SEEN_JS: &str = "function(){if(window.__aibSeen)return;const s=new WeakSet();\
window.__aibOpen=[this,this.parentElement,this.parentElement&&this.parentElement.parentElement,this.querySelector('[role=combobox]')].some(a=>a&&a.getAttribute&&a.getAttribute('aria-expanded')==='true');\
for(const e of document.querySelectorAll('[role],[aria-selected],li,div,span,a,button,label,td,p')){const r=e.getBoundingClientRect();\
if(r.width>=2&&r.height>=2&&(!e.checkVisibility||e.checkVisibility({opacityProperty:true,visibilityProperty:true})))s.add(e)}window.__aibSeen=s}";
const PICK_JS: &str = "function(v){const norm=s=>(s||'').replace(/\\s+/g,' ').trim();const want=norm(v),lw=want.toLowerCase();\
const open=window.__aibOpen;\
let field=this;for(let k=0;k<3&&field.parentElement;k++){const b=field.parentElement.getBoundingClientRect();if(b.height>120)break;field=field.parentElement}\
const fb=field.getBoundingClientRect();\
const inField=r=>{const x=r.left+r.width/2,y=r.top+r.height/2;return x>=fb.left&&x<=fb.right&&y>=fb.top&&y<=fb.bottom};\
const vis=e=>{const r=e.getBoundingClientRect();if(r.width<2||r.height<2||inField(r))return false;const st=getComputedStyle(e);return st.visibility!=='hidden'&&+st.opacity!==0};\
const all=[...document.querySelectorAll('[role=option],[role=menuitem],[role=treeitem],[aria-selected],li,div,span,a,button,label,td,p')]\
.filter(e=>{const t=e.textContent;return t&&t.length<=want.length*3+40&&t.toLowerCase().includes(lw)})\
.filter(e=>{const seen=window.__aibSeen;if(!seen||!seen.has(e))return true;\
if(open&&e.closest('[role=option],[role=listbox],[role=menu],[role=menuitem],[role=tree],[role=treeitem],[role=grid]'))return true;\
for(let a=this,k=0;a&&k<4;a=a.parentElement,k++)for(const id of ((a.getAttribute('aria-controls')||'')+' '+(a.getAttribute('aria-owns')||'')).split(' '))\
if(id&&e.closest('#'+CSS.escape(id)))return true;return false});\
let m=all.filter(e=>norm(e.innerText)===want&&vis(e));\
if(!m.length)m=all.filter(e=>norm(e.innerText).toLowerCase()===lw&&vis(e));\
let loose=false;if(!m.length){loose=true;m=all.filter(e=>norm(e.innerText).toLowerCase().includes(lw)&&vis(e))}\
if(!m.length)return null;\
const leaf=m.filter(e=>!m.some(o=>o!==e&&e.contains(o)));\
if(loose&&leaf.length!==1)return null;\
const pref=leaf.filter(e=>e.closest('[role=option],[role=menuitem],[role=treeitem],[aria-selected],[role=listbox],[role=menu],[role=tree],[class*=option i],[class*=menu i],[class*=dropdown i],[class*=popper i],[class*=popup i],[class*=cascader i]'));\
const el=(pref.length?pref:leaf).at(-1);\
if(document.getAnimations().some(a=>a.playState==='running'&&a.effect&&a.effect.target&&a.effect.target.contains&&a.effect.target.contains(el)&&a.effect.getComputedTiming().endTime!==Infinity))return null;\
el.scrollIntoView({block:'nearest'});\
const r=el.getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2}}";

/// Called on a dropdown's field: focus the text box that filters it (the field itself or an
/// input inside it) with its text selected, so typing replaces it. False if it takes no typing.
const TYPE_TARGET_JS: &str = "function(focus){const ok=e=>e&&/^(INPUT|TEXTAREA)$/.test(e.tagName)&&!e.readOnly&&!e.disabled&&e.type!=='hidden';\
const t=ok(this)?this:[...this.querySelectorAll('input,textarea')].find(ok)||(this.parentElement&&[...this.parentElement.querySelectorAll('input,textarea')].find(ok));\
if(!t)return false;if(focus){t.focus();if(t.select)t.select()}return true}";

/// Called on an upload element: the file input it stands for (itself, or one inside), or null.
const FILE_INPUT_JS: &str = "function(){if(this.tagName==='INPUT'&&this.type==='file')return this;\
return this.querySelector('input[type=file]')||(this.control&&this.control.type==='file'?this.control:null)}";

const SETTLE_CAP: Duration = Duration::from_millis(2000);

fn quiet_ms() -> f64 {
    // DOM must be unchanged this long before we snapshot; override with AIB_QUIET_MS
    std::env::var("AIB_QUIET_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(150.0)
}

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
    pub browser: Browser,
    /// session id of the active tab (always `tabs[cur].sid`)
    sid: String,
    tabs: Vec<Tab>,
    cur: usize,
    /// every page target we have seen, so new ones (target=_blank, window.open) stand out
    known: HashSet<String>,
    elements: Vec<Element>,
    /// latest reformed page (the MCP layer paginates / expands regions from this)
    pub last: Option<Reformed>,
    mode: Mode,
    /// set when aib switched tabs on its own (a link opened a new tab, the tab closed); shown once
    pub tab_note: Option<String>,
    /// lines (ids stripped) shown by the previous scroll, so the next scroll only shows new ones
    pub last_view: std::collections::HashSet<String>,
    /// top of the previous scroll's viewport (content can lazy-load into an area already passed)
    pub last_view_top: Option<f64>,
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
        let browser = Browser::launch(mode, profile).await?;
        let cdp = &browser.cdp;
        let t = cdp.send("Target.createTarget", json!({"url": "about:blank"}), None).await?;
        let target_id = field(t.get(), "targetId")?;
        let sid = attach(cdp, &target_id).await?;
        init_tab(cdp, &sid, mode).await?;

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
        Ok(Self { browser, sid, tabs, cur: 0, known, elements: Vec::new(), last: None, mode, tab_note: None, last_view: Default::default(), last_view_top: None })
    }

    // ---------- tabs ----------

    async fn target_infos(&self) -> Vec<Value> {
        let Ok(r) = self.cdp().send("Target.getTargets", json!({}), None).await else {
            return Vec::new();
        };
        let v: Value = serde_json::from_str(r.get()).unwrap_or_default();
        v["targetInfos"].as_array().cloned().unwrap_or_default()
    }

    /// Follow what a human would see: drop tabs that closed, adopt tabs that opened
    /// (target=_blank, window.open, popups). Returns true if the active tab changed.
    async fn sync_tabs(&mut self) -> bool {
        let infos = self.target_infos().await;
        if infos.is_empty() {
            return false;
        }
        let live: HashSet<String> = infos
            .iter()
            .filter(|t| t["type"] == "page")
            .filter_map(|t| t["targetId"].as_str().map(str::to_owned))
            .collect();
        let cur_id = self.tabs.get(self.cur).map(|t| t.target_id.clone());
        self.tabs.retain(|t| live.contains(&t.target_id));
        let mut changed = match &cur_id {
            Some(id) => match self.tabs.iter().position(|t| &t.target_id == id) {
                Some(p) => {
                    self.cur = p;
                    false
                }
                None => {
                    self.cur = self.tabs.len().saturating_sub(1);
                    self.tab_note = Some("the previous tab closed; now on the last open tab".into());
                    true
                }
            },
            None => true,
        };
        for id in infos
            .iter()
            .filter(|t| t["type"] == "page")
            .filter_map(|t| t["targetId"].as_str())
        {
            if self.known.insert(id.to_string()) {
                if let Ok(sid) = attach(self.cdp(), id).await {
                    if init_tab(self.cdp(), &sid, self.mode).await.is_ok() {
                        self.tabs.push(Tab { target_id: id.to_string(), sid });
                        self.cur = self.tabs.len() - 1;
                        self.tab_note = Some(format!(
                            "opened in a new tab: now on tab {} of {}; the previous tab is still open (tab action=switch to go back)",
                            self.cur + 1,
                            self.tabs.len()
                        ));
                        changed = true;
                    }
                }
            }
        }
        if self.tabs.is_empty() {
            // everything closed: keep the session usable
            if let Ok(t) = self.cdp().send("Target.createTarget", json!({"url": "about:blank"}), None).await {
                if let Ok(id) = field(t.get(), "targetId") {
                    self.known.insert(id.clone());
                    if let Ok(sid) = attach(self.cdp(), &id).await {
                        let _ = init_tab(self.cdp(), &sid, self.mode).await;
                        self.tabs.push(Tab { target_id: id, sid });
                        self.cur = 0;
                        changed = true;
                    }
                }
            }
        }
        if let Some(t) = self.tabs.get(self.cur) {
            self.sid = t.sid.clone();
        }
        if changed {
            let _ = self.cdp().send("Page.bringToFront", json!({}), self.s()).await;
            self.wait_ready().await;
        }
        changed
    }

    /// New tabs start at about:blank: wait until they have really loaded something.
    async fn wait_ready(&self) {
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

    pub async fn tab_list(&mut self) -> String {
        self.sync_tabs().await;
        let infos = self.target_infos().await;
        let mut out = String::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let info = infos.iter().find(|x| x["targetId"].as_str() == Some(t.target_id.as_str()));
            let title = info.and_then(|x| x["title"].as_str()).unwrap_or("");
            let url = info.and_then(|x| x["url"].as_str()).unwrap_or("");
            out.push_str(&format!(
                "{} {}. {} - {}\n",
                if i == self.cur { "*" } else { " " },
                i + 1,
                title.chars().take(60).collect::<String>(),
                url.chars().take(100).collect::<String>()
            ));
        }
        out
    }

    pub async fn tab_switch(&mut self, index: usize) -> Result<()> {
        self.sync_tabs().await;
        if index == 0 || index > self.tabs.len() {
            bail!("no tab {index}; there are {} (use tab list)", self.tabs.len());
        }
        self.cur = index - 1;
        self.sid = self.tabs[self.cur].sid.clone();
        let _ = self.cdp().send("Page.bringToFront", json!({}), self.s()).await;
        Ok(())
    }

    pub async fn tab_close(&mut self, index: usize) -> Result<()> {
        self.sync_tabs().await;
        if index == 0 || index > self.tabs.len() {
            bail!("no tab {index}; there are {} (use tab list)", self.tabs.len());
        }
        if self.tabs.len() == 1 {
            bail!("cannot close the only tab");
        }
        let t = self.tabs.remove(index - 1);
        let _ = self.cdp().send("Target.closeTarget", json!({"targetId": t.target_id}), None).await;
        if index - 1 < self.cur || self.cur >= self.tabs.len() {
            self.cur = self.cur.saturating_sub(1).min(self.tabs.len() - 1);
        }
        self.sid = self.tabs[self.cur].sid.clone();
        let _ = self.cdp().send("Page.bringToFront", json!({}), self.s()).await;
        Ok(())
    }

    // ---------- scrolling ----------

    /// Scroll like a user would (real wheel events, so lazy loading / infinite scroll trigger).
    pub async fn scroll(&mut self, dir: &str, pages: f64) -> Result<()> {
        match dir {
            "top" => {
                self.eval("window.scrollTo(0,0)").await?;
            }
            "bottom" => {
                self.eval("window.scrollTo(0,document.documentElement.scrollHeight)").await?;
            }
            "down" | "up" => {
                let dim = self.eval("[innerWidth/2,innerHeight/2,innerHeight]").await?;
                let (x, y, h) = (
                    dim[0].as_f64().unwrap_or(640.0),
                    dim[1].as_f64().unwrap_or(400.0),
                    dim[2].as_f64().unwrap_or(800.0),
                );
                let dy = (h * 0.9 * pages) * if dir == "up" { -1.0 } else { 1.0 };
                self.cdp()
                    .send(
                        "Input.dispatchMouseEvent",
                        json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": 0, "deltaY": dy}),
                        self.s(),
                    )
                    .await?;
            }
            _ => bail!("direction must be down, up, top or bottom"),
        }
        // let scroll handlers fire and any lazy content start loading, then wait for it to land
        tokio::time::sleep(Duration::from_millis(300)).await;
        settle(self.cdp(), self.s()).await;
        self.sync_tabs().await;
        Ok(())
    }

    /// (scrollTop, viewport height, document height) in CSS px.
    pub async fn viewport(&self) -> (f64, f64, f64) {
        let v = self
            .eval("(()=>{const e=document.scrollingElement||document.documentElement;return [e.scrollTop,innerHeight,e.scrollHeight]})()")
            .await
            .unwrap_or_default();
        (
            v[0].as_f64().unwrap_or(0.0),
            v[1].as_f64().unwrap_or(800.0),
            v[2].as_f64().unwrap_or(0.0),
        )
    }

    async fn eval(&self, expr: &str) -> Result<Value> {
        let r = self
            .cdp()
            .send("Runtime.evaluate", json!({"expression": expr, "returnByValue": true}), self.s())
            .await?;
        let v: Value = serde_json::from_str(r.get())?;
        Ok(v["result"]["value"].clone())
    }

    /// A window is on screen for a human step.
    pub fn is_headed(&self) -> bool {
        self.mode == Mode::Visible
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Re-open the current page in a visible window so a human can complete a verification.
    /// Cookies are carried over; the AI never touches the challenge itself. A background window
    /// is simply brought on screen.
    pub async fn handoff(mut self) -> Result<Session> {
        if self.mode == Mode::Background {
            self.place_window(true).await;
            self.mode = Mode::Visible;
            return Ok(self);
        }
        self.relaunch(Mode::Visible, None).await
    }

    /// The human step is done: go back to the fast headless browser on the page the user ended
    /// on, or put the window back in the background if this site needs a real window.
    pub async fn resume_headless(mut self) -> Result<Session> {
        let url = self.current_url().await.unwrap_or_default();
        if self.mode == Mode::Visible && crate::sites::needs_window(&url) {
            self.place_window(false).await;
            self.mode = Mode::Background;
            return Ok(self);
        }
        self.relaunch(Mode::Headless, None).await
    }

    /// Switch how the browser runs; `url` (default: where the tab is now) is opened afterwards.
    pub async fn switch_mode(self, mode: Mode, url: Option<&str>) -> Result<Session> {
        if self.mode == mode {
            return Ok(self);
        }
        self.relaunch(mode, url).await
    }

    /// Move the window on screen (and to the front) or back off-screen.
    async fn place_window(&self, show: bool) {
        let target = self.tabs[self.cur].target_id.clone();
        let Ok(r) = self.cdp().send("Browser.getWindowForTarget", json!({"targetId": target}), None).await else {
            return;
        };
        let Some(id) = serde_json::from_str::<Value>(r.get()).ok().and_then(|v| v["windowId"].as_i64()) else {
            return;
        };
        let (left, top) = if show { (80, 40) } else { OFFSCREEN };
        let _ = self
            .cdp()
            .send("Browser.setWindowBounds", json!({"windowId": id, "bounds": {"windowState": "normal"}}), None)
            .await;
        let _ = self
            .cdp()
            .send(
                "Browser.setWindowBounds",
                json!({"windowId": id, "bounds": {"left": left, "top": top, "width": WINDOW.0, "height": WINDOW.1}}),
                None,
            )
            .await;
        if show {
            let _ = self.cdp().send("Page.bringToFront", json!({}), self.s()).await;
        }
    }

    /// Where the tab actually is right now (the user may have navigated in the visible window).
    async fn current_url(&self) -> Option<String> {
        let r = self
            .cdp()
            .send("Runtime.evaluate", json!({"expression": "location.href", "returnByValue": true}), self.s())
            .await
            .ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        v["result"]["value"].as_str().map(str::to_owned)
    }

    async fn relaunch(self, mode: Mode, to: Option<&str>) -> Result<Session> {
        if self.mode == mode {
            return Ok(self);
        }
        let url = match (to, self.current_url().await) {
            (Some(u), _) => u.to_string(),
            (None, Some(u)) => u,
            (None, None) => self.last.as_ref().map(|p| p.url.clone()).unwrap_or_default(),
        };
        let cookies = self
            .cdp()
            .send("Network.getAllCookies", json!({}), self.s())
            .await
            .ok()
            .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
            .and_then(|v| v.get("cookies").cloned());
        let profile = self.browser.close_keep().await;
        let mut s = Session::start(mode, Some(profile)).await?;
        if let Some(Value::Array(mut cs)) = cookies {
            for c in cs.iter_mut() {
                if let Some(o) = c.as_object_mut() {
                    if o.get("expires").and_then(|e| e.as_f64()).is_some_and(|e| e <= 0.0) {
                        o.remove("expires");
                    }
                    o.remove("size");
                    o.remove("session");
                }
            }
            let _ = s.cdp().send("Network.setCookies", json!({"cookies": cs}), s.s()).await;
        }
        if !url.is_empty() && url != "about:blank" {
            s.goto(&url).await?;
        }
        Ok(s)
    }

    /// Forget one site: its cookies (the site and its subdomains) and what it stored in the
    /// browser (local storage, IndexedDB, caches, service workers). Returns (cookies, origins).
    pub async fn clear_site(&self, site: &str) -> Result<(usize, usize)> {
        let host = site_host(site).ok_or_else(|| anyhow!("not a site: {site:?} (give a host like example.com)"))?;
        let ours = |d: &str| {
            let d = d.trim_start_matches('.').to_ascii_lowercase();
            d == host || d.ends_with(&format!(".{host}"))
        };
        let r = self.cdp().send("Network.getAllCookies", json!({}), self.s()).await?;
        let v: Value = serde_json::from_str(r.get())?;
        let ip = host == "localhost" || host.chars().all(|c| c.is_ascii_digit() || c == '.');
        let mut hosts: Vec<String> = if ip { vec![host.clone()] } else { vec![host.clone(), format!("www.{host}")] };
        let mut n = 0;
        for c in v["cookies"].as_array().into_iter().flatten() {
            let d = c["domain"].as_str().unwrap_or("");
            if !ours(d) {
                continue;
            }
            let h = d.trim_start_matches('.').to_ascii_lowercase();
            if !hosts.contains(&h) {
                hosts.push(h);
            }
            let del = json!({"name": c["name"], "domain": c["domain"], "path": c["path"]});
            if self.cdp().send("Network.deleteCookies", del, self.s()).await.is_ok() {
                n += 1;
            }
        }
        // storage is kept per origin (scheme + host + port): the usual ports, a port the caller
        // named, and the exact origins of tabs open on the site
        let port = site_port(site);
        let mut origins: Vec<String> = Vec::new();
        for h in &hosts {
            for scheme in ["https", "http"] {
                origins.push(format!("{scheme}://{h}"));
                if let Some(p) = port {
                    origins.push(format!("{scheme}://{h}:{p}"));
                }
            }
        }
        if let Ok(r) = self.cdp().send("Target.getTargets", json!({}), None).await {
            let v: Value = serde_json::from_str(r.get()).unwrap_or_default();
            for t in v["targetInfos"].as_array().into_iter().flatten() {
                let url = t["url"].as_str().unwrap_or("");
                if let (Some(h), Some((scheme, rest))) = (site_host(url), url.split_once("://")) {
                    if ours(&h) && matches!(scheme, "http" | "https") {
                        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
                        origins.push(format!("{scheme}://{authority}"));
                    }
                }
            }
        }
        origins.sort();
        origins.dedup();
        let mut cleared = std::collections::HashSet::new();
        for o in &origins {
            let req = json!({"origin": o, "storageTypes": "local_storage,indexeddb,cache_storage,service_workers,websql,file_systems"});
            // a browser-level call fails ("Internal error"); the page's session works
            if self.cdp().send("Storage.clearDataForOrigin", req, self.s()).await.is_ok() {
                cleared.insert(o.split("://").nth(1).unwrap_or("").split(':').next().unwrap_or("").to_string());
            }
        }
        Ok((n, cleared.len()))
    }

    /// Wait for the DOM to go quiet (used before re-reading a page a human may have just changed).
    pub async fn wait_idle(&mut self) {
        settle(self.cdp(), self.s()).await;
        self.sync_tabs().await; // the user may have opened or closed tabs in the visible window
    }

    pub fn cdp(&self) -> &Cdp {
        &self.browser.cdp
    }

    fn s(&self) -> Option<&str> {
        Some(self.sid.as_str())
    }

    pub async fn close(self) {
        self.browser.close().await;
    }

    /// A browser command went unanswered: the page is frozen, this session is not usable.
    pub fn stalled(&self) -> bool {
        self.cdp().stalled()
    }

    // ---------- navigation / reading ----------

    pub async fn goto(&mut self, url: &str) -> Result<()> {
        let mut ev = self.cdp().subscribe();
        let r = self.cdp().send("Page.navigate", json!({"url": url}), self.s()).await?;
        let v: Value = serde_json::from_str(r.get())?;
        if let Some(e) = v.get("errorText").and_then(|e| e.as_str()) {
            bail!("navigation failed: {e}");
        }
        wait_loaded(&mut ev, &self.sid, Duration::from_secs(20)).await;
        settle(self.cdp(), self.s()).await;
        self.wait_content().await;
        self.wait_loaders().await;
        Ok(())
    }

    /// A visible loading indicator (busy region, progress bar, skeleton, spinner, "loading" image)
    /// near the top of a freshly loaded page means content is still on its way: wait for it to go
    /// away (capped, so a page with a permanent spinner costs at most LOADER_CAP once).
    async fn wait_loaders(&self) {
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
    async fn page_text(&self) -> String {
        self.eval("(document.body&&document.body.innerText||'').trim().slice(0,200)")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// A page with almost no text right after loading is usually a loader: a JS interstitial that
    /// redirects by itself, or an app shell still fetching. Give it a few seconds to fill in.
    async fn wait_content(&self) {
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

    pub async fn snapshot(&mut self) -> Result<Timings> {
        let t = Instant::now();
        let (raw, scale) = tokio::join!(
            self.cdp().send(
                "DOMSnapshot.captureSnapshot",
                json!({"computedStyles": reform::STYLES, "includeDOMRects": true}),
                self.s(),
            ),
            self.eval("window.devicePixelRatio"),
        );
        let mut snap: reform::Snapshot = serde_json::from_str(raw?.get()).context("parse snapshot")?;
        // DOMSnapshot bounds use Chrome's device scale. The viewport and scroll offsets are CSS px.
        if let Some(scale) = scale.ok().and_then(|v| v.as_f64()).filter(|s| *s > 0.0 && *s != 1.0) {
            for coordinate in snap.documents.iter_mut().flat_map(|doc| doc.layout.bounds.iter_mut().flatten()) {
                *coordinate /= scale;
            }
        }
        let snapshot = t.elapsed();
        let t = Instant::now();
        let page = reform::reform(&snap).context("empty snapshot")?;
        let reform = t.elapsed();
        self.elements = page.elements.clone();
        self.last = Some(page);
        Ok(Timings { snapshot, reform })
    }

    // ---------- actions ----------

    /// Border box of element `id` in viewport CSS px (x, y, w, h), for the watch page.
    pub async fn element_box(&self, id: u32) -> Option<[f64; 4]> {
        let bid = self.backend(id).ok()?;
        let _ = self.cdp().send("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": bid}), self.s()).await;
        let r = self.cdp().send("DOM.getBoxModel", json!({"backendNodeId": bid}), self.s()).await.ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        let q: Vec<f64> = v["model"]["border"].as_array()?.iter().filter_map(|n| n.as_f64()).collect();
        if q.len() < 8 {
            return None;
        }
        let xs = [q[0], q[2], q[4], q[6]];
        let ys = [q[1], q[3], q[5], q[7]];
        let (x0, x1) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
        let (y0, y1) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
        Some([x0, y0, x1 - x0, y1 - y0])
    }

    /// JPEG of the current viewport and the CSS viewport width it was taken at.
    pub async fn screenshot(&self) -> Option<(Vec<u8>, f64)> {
        use base64::Engine;
        let vw = self.eval("innerWidth").await.ok().and_then(|v| v.as_f64()).unwrap_or(1280.0);
        let r = self
            .cdp()
            .send("Page.captureScreenshot", json!({"format": "jpeg", "quality": 60}), self.s())
            .await
            .ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str()?).ok()?;
        Some((bytes, vw))
    }

    fn backend(&self, id: u32) -> Result<i64> {
        self.elements
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.backend_node_id)
            .ok_or_else(|| anyhow!("unknown element id {id}; call read to refresh ids"))
    }

    async fn object_id(&self, backend: i64) -> Result<String> {
        let r = self
            .cdp()
            .send("DOM.resolveNode", json!({"backendNodeId": backend}), self.s())
            .await
            .map_err(|_| anyhow!("element no longer exists; call read to refresh ids"))?;
        let v: Value = serde_json::from_str(r.get())?;
        v["object"]["objectId"]
            .as_str()
            .map(str::to_owned)
            .context("no objectId")
    }

    async fn call_on(&self, backend: i64, func: &str, args: Value) -> Result<Value> {
        let oid = self.object_id(backend).await?;
        let r = self
            .cdp()
            .send(
                "Runtime.callFunctionOn",
                json!({"objectId": oid, "functionDeclaration": func, "arguments": args,
                       "returnByValue": true}),
                self.s(),
            )
            .await?;
        let v: Value = serde_json::from_str(r.get())?;
        if let Some(ex) = v.get("exceptionDetails") {
            bail!("script error: {}", ex["text"].as_str().unwrap_or("exception"));
        }
        Ok(v["result"]["value"].clone())
    }

    pub async fn click(&mut self, id: u32) -> Result<()> {
        let bid = self.backend(id)?;
        let mut ev = self.cdp().subscribe();
        self.do_click(bid).await?;
        self.after_action(&mut ev).await;
        Ok(())
    }

    async fn do_click(&self, bid: i64) -> Result<()> {
        let _ = self
            .cdp()
            .send("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": bid}), self.s())
            .await;
        let center = self.center(bid).await;
        match center {
            Some((x, y)) => {
                for (ty, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
                    self.cdp()
                        .send(
                            "Input.dispatchMouseEvent",
                            json!({"type": ty, "x": x, "y": y, "button": "left",
                                   "buttons": buttons, "clickCount": 1}),
                            self.s(),
                        )
                        .await?;
                }
            }
            // no box (e.g. covered/zero-size): fall back to a synthetic click
            None => {
                self.call_on(bid, "function(){this.click()}", json!([])).await?;
            }
        }
        Ok(())
    }

    async fn center(&self, bid: i64) -> Option<(f64, f64)> {
        let r = self
            .cdp()
            .send("DOM.getBoxModel", json!({"backendNodeId": bid}), self.s())
            .await
            .ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        let q: Vec<f64> = v["model"]["content"].as_array()?.iter().filter_map(|n| n.as_f64()).collect();
        if q.len() < 8 {
            return None;
        }
        let (w, h) = (q[2] - q[0], q[5] - q[1]);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        Some(((q[0] + q[2] + q[4] + q[6]) / 4.0, (q[1] + q[3] + q[5] + q[7]) / 4.0))
    }

    pub async fn type_text(&mut self, id: u32, text: &str, submit: bool) -> Result<()> {
        let bid = self.backend(id)?;
        let mut ev = self.cdp().subscribe();
        self.do_type(id, bid, text).await?;
        if submit {
            for ty in ["keyDown", "keyUp"] {
                self.cdp()
                    .send(
                        "Input.dispatchKeyEvent",
                        json!({"type": ty, "key": "Enter", "code": "Enter",
                               "windowsVirtualKeyCode": 13, "text": "\r"}),
                        self.s(),
                    )
                    .await?;
            }
        }
        self.after_action(&mut ev).await;
        Ok(())
    }

    /// Put text into a field: text inputs, textareas and rich editors get real text input (so
    /// page scripts see typing); date / time / colour / range pickers get their value set the way
    /// a picker would, since they take no typed text.
    async fn do_type(&self, id: u32, bid: i64, text: &str) -> Result<()> {
        let how = self.call_on(bid, PREPARE_JS, json!([])).await?;
        match how.as_str().unwrap_or("text") {
            "file" => bail!("element {id} is a file input: use upload with a file path"),
            "disabled" => bail!("element {id} is disabled"),
            "readonly" => bail!("element {id} is read-only"),
            "pick" => bail!("element {id} is a dropdown that takes no typing: click it, then click the option"),
            "notext" => bail!(
                "element {id} is not a text field, nothing was typed (ids change after each action: use the ids from the latest page)"
            ),
            "picker" => {
                let got = self.call_on(bid, SET_VALUE_JS, json!([{"value": text}])).await?;
                if !got.as_str().is_some_and(|g| g.eq_ignore_ascii_case(text)) {
                    let fmt = self
                        .call_on(bid, "function(){return this.type}", json!([]))
                        .await
                        .ok()
                        .and_then(|t| t.as_str().map(picker_format))
                        .unwrap_or("its own format");
                    bail!("element {id} rejected {text:?}; it takes {fmt}");
                }
                return Ok(());
            }
            _ => {}
        }
        self.cdp()
            .send("DOM.focus", json!({"backendNodeId": bid}), self.s())
            .await
            .map_err(|e| anyhow!("cannot focus element {id}: {e}"))?;
        // select existing content (inputs, textareas, editable regions) so the text replaces it
        self.call_on(bid, SELECT_ALL_JS, json!([])).await?;
        if text.is_empty() {
            for ty in ["keyDown", "keyUp"] {
                self.cdp()
                    .send(
                        "Input.dispatchKeyEvent",
                        json!({"type": ty, "key": "Delete", "code": "Delete", "windowsVirtualKeyCode": 46}),
                        self.s(),
                    )
                    .await?;
            }
        } else {
            self.cdp().send("Input.insertText", json!({"text": text}), self.s()).await?;
        }
        Ok(())
    }

    pub async fn select(&mut self, id: u32, value: &str) -> Result<()> {
        let bid = self.backend(id)?;
        let mut ev = self.cdp().subscribe();
        self.do_select(id, bid, value).await?;
        self.after_action(&mut ev).await;
        Ok(())
    }

    async fn do_select(&self, id: u32, bid: i64, value: &str) -> Result<()> {
        // a multiple select takes several values separated by "|"
        let ok = self
            .call_on(
                bid,
                "function(v){const opts=[...(this.options||[])];if(!this.options)return 'nosel';\
                 const want=this.multiple?v.split('|').map(s=>s.trim()):[v.trim()];\
                 const hit=w=>opts.find(o=>o.text.trim()===w||o.value===w)||opts.find(o=>o.text.trim().toLowerCase()===w.toLowerCase());\
                 const found=want.map(hit);if(found.some(o=>!o))return 'missing';\
                 if(this.multiple){opts.forEach(o=>o.selected=found.includes(o))}else{this.value=found[0].value}\
                 this.dispatchEvent(new Event('input',{bubbles:true}));\
                 this.dispatchEvent(new Event('change',{bubbles:true}));return 'ok'}",
                json!([{"value": value}]),
            )
            .await?;
        match ok.as_str() {
            Some("ok") => Ok(()),
            Some("nosel") => bail!("element {id} is not a select; for a custom dropdown click it, then click the option"),
            _ => bail!("no option matching {value:?} in element {id}"),
        }
    }

    /// Choose files for a file input (paths on this computer).
    pub async fn upload(&mut self, id: u32, paths: &[String]) -> Result<()> {
        let bid = self.backend(id)?;
        let mut ev = self.cdp().subscribe();
        self.do_upload(id, bid, paths).await?;
        self.after_action(&mut ev).await;
        Ok(())
    }

    /// Give files to an upload control: a file input (directly, or the one inside an upload area)
    /// gets them set; an area that only takes dropped files gets them dropped on it, the way a
    /// user drags them in.
    async fn do_upload(&self, id: u32, bid: i64, paths: &[String]) -> Result<()> {
        let mut abs = Vec::new();
        for p in paths {
            let pb = std::path::Path::new(p);
            if !pb.is_file() {
                bail!("no such file: {p}");
            }
            let full = std::fs::canonicalize(pb)?.to_string_lossy().to_string();
            abs.push(full.strip_prefix(r"\\?\").unwrap_or(&full).to_string());
        }
        let oid = self.object_id(bid).await?;
        let r = self
            .cdp()
            .send(
                "Runtime.callFunctionOn",
                json!({"objectId": oid, "functionDeclaration": FILE_INPUT_JS, "returnByValue": false}),
                self.s(),
            )
            .await?;
        let v: Value = serde_json::from_str(r.get())?;
        if let Some(input) = v["result"]["objectId"].as_str() {
            self.cdp()
                .send("DOM.setFileInputFiles", json!({"files": abs, "objectId": input}), self.s())
                .await?;
            return Ok(());
        }
        // no file input: drop the files on the element
        let _ = self.cdp().send("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": bid}), self.s()).await;
        let Some((x, y)) = self.center(bid).await else {
            bail!("element {id} is not an upload control (no file input, and nothing visible to drop files on)");
        };
        let data = json!({"items": [], "files": abs, "dragOperationsMask": 1});
        for ty in ["dragEnter", "dragOver", "drop"] {
            self.cdp()
                .send("Input.dispatchDragEvent", json!({"type": ty, "x": x, "y": y, "data": data}), self.s())
                .await
                .map_err(|e| anyhow!("dropping files on element {id} failed: {e}"))?;
        }
        Ok(())
    }

    /// Set a checkbox / radio / switch on or off (clicks only if it is not already there).
    async fn do_toggle(&self, bid: i64, on: bool) -> Result<()> {
        let state = self
            .call_on(
                bid,
                "function(){const c=this.control||(this.tagName==='INPUT'?this:null)||\
                 (this.getAttribute('aria-checked')===null?this.querySelector('input[type=checkbox],input[type=radio]'):null);\
                 if(c&&(c.type==='checkbox'||c.type==='radio'))return c.checked;\
                 return this.getAttribute('aria-checked')==='true'}",
                json!([]),
            )
            .await?;
        if state.as_bool() != Some(on) {
            self.do_click(bid).await?;
        }
        Ok(())
    }

    /// Fill several fields in one go. Each value goes the way its control takes it (typed text,
    /// a select option, on/off for a toggle, a file path for a file input). Nothing is submitted.
    /// Returns the fields that failed, with the reason.
    pub async fn fill(&mut self, fields: &[(u32, Value)]) -> Result<Vec<String>> {
        let mut ev = self.cdp().subscribe();
        let mut errors = Vec::new();
        for (id, v) in fields {
            if let Err(e) = self.fill_one(*id, v).await {
                errors.push(format!("{id}: {e}"));
            }
        }
        self.after_action(&mut ev).await;
        Ok(errors)
    }

    /// Choose from a custom dropdown the way a user does. `v` is one option, an array of options
    /// (multi-select: each is picked), or a path "A / B / C" (cascader: one level after another).
    /// Options are looked for where they pop up; if the wanted one is not offered and the field
    /// takes typing (searchable dropdown, autocomplete), its text is typed to filter the list.
    async fn do_pick(&self, id: u32, bid: i64, v: &Value) -> Result<()> {
        let values: Vec<String> = match v {
            Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_owned).unwrap_or_else(|| x.to_string())).collect(),
            Value::String(s) => vec![s.clone()],
            other => vec![other.to_string()],
        };
        // what is on screen now is page content (another demo, an always-open panel), not this
        // field's choices; only what it brings up, or the list it says it controls, counts
        let disabled = self
            .call_on(
                bid,
                "function(){const off=e=>!!e&&(e.disabled===true||e.getAttribute('aria-disabled')==='true');\
const c=this.matches('[role=combobox]')?this:this.querySelector('[role=combobox]');return off(this)||off(c)}",
                json!([]),
            )
            .await?;
        if disabled == Value::Bool(true) {
            bail!("element {id} is disabled");
        }
        self.call_on(bid, "function(){window.__aibSeen=undefined}", json!([])).await?;
        self.call_on(bid, SEEN_JS, json!([])).await?;
        let r = self.pick_values(id, bid, &values).await;
        let _ = self.call_on(bid, "function(){window.__aibSeen=undefined}", json!([])).await;
        r
    }

    async fn pick_values(&self, id: u32, bid: i64, values: &[String]) -> Result<()> {
        for value in values {
            let path: Vec<&str> = value.split(PATH_SEPS).map(str::trim).filter(|s| !s.is_empty()).collect();
            if path.len() > 1 {
                // a cascader: open once, then each level's option appears after the previous click
                let mut ok = true;
                for (k, part) in path.iter().enumerate() {
                    if let Err(e) = self.pick_value(id, bid, part, k == 0).await {
                        if k == 0 {
                            ok = false; // maybe the whole text is a single option after all
                            break;
                        }
                        return Err(e);
                    }
                }
                if ok {
                    continue;
                }
            }
            self.pick_value(id, bid, value, true).await?;
        }
        Ok(())
    }

    async fn pick_value(&self, id: u32, bid: i64, value: &str, may_open: bool) -> Result<()> {
        let mut at = self.find_option(bid, value, if may_open { Duration::ZERO } else { Duration::from_millis(1500) }).await;
        let mut typeable = false;
        if at.is_none() && may_open {
            // already open (multi-select after a pick) or closed: only click to open when nothing matches
            self.do_click(bid).await?;
            settle(self.cdp(), self.s()).await;
            // a searchable field filters by typing: no point waiting long for an unfiltered list
            typeable = self.call_on(bid, TYPE_TARGET_JS, json!([{"value": false}])).await? == Value::Bool(true);
            let wait = if typeable { 300 } else { 1200 };
            at = self.find_option(bid, value, Duration::from_millis(wait)).await;
        }
        if at.is_none() && may_open && typeable {
            if self.call_on(bid, TYPE_TARGET_JS, json!([{"value": true}])).await? == Value::Bool(true) {
                self.cdp().send("Input.insertText", json!({"text": value}), self.s()).await?;
                settle(self.cdp(), self.s()).await;
                at = self.find_option(bid, value, Duration::from_millis(2500)).await;
            }
        }
        let Some((x, y)) = at else {
            for ty in ["keyDown", "keyUp"] {
                let _ = self
                    .cdp()
                    .send("Input.dispatchKeyEvent", json!({"type": ty, "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27}), self.s())
                    .await;
            }
            bail!("element {id}: no option {value:?} was offered");
        };
        for (ty, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            self.cdp()
                .send(
                    "Input.dispatchMouseEvent",
                    json!({"type": ty, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1}),
                    self.s(),
                )
                .await?;
        }
        settle(self.cdp(), self.s()).await;
        Ok(())
    }

    /// Where a matching option is on screen, polling up to `wait` for it to show up.
    async fn find_option(&self, bid: i64, value: &str, wait: Duration) -> Option<(f64, f64)> {
        let end = Instant::now() + wait;
        loop {
            let at = self.call_on(bid, PICK_JS, json!([{"value": value}])).await.ok()?;
            if let (Some(x), Some(y)) = (at["x"].as_f64(), at["y"].as_f64()) {
                return Some((x, y));
            }
            if Instant::now() >= end {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    async fn fill_one(&self, id: u32, v: &Value) -> Result<()> {
        let bid = self.backend(id)?;
        let kind = self.elements.iter().find(|e| e.id == id).map(|e| e.kind).unwrap_or("");
        let text = match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        match kind {
            "select" => self.do_select(id, bid, &text).await,
            "combobox" => self.do_pick(id, bid, v).await,
            "upload" | "dropzone" => {
                let paths: Vec<String> = match v {
                    Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
                    _ => vec![text.clone()],
                };
                self.do_upload(id, bid, &paths).await
            }
            "toggle" => {
                let on = match v {
                    Value::Bool(b) => *b,
                    _ => matches!(text.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1" | "checked" | "x"),
                };
                self.do_toggle(bid, on).await
            }
            "link" | "button" | "click" | "option" => {
                bail!("element {id} is a {kind}, not a field: use click")
            }
            _ => {
                let is_file = self.call_on(bid, "function(){return this.type==='file'}", json!([])).await?;
                // a read-only text box that opens a picker (cascader, date panel of a UI kit)
                let picker = self.call_on(
                    bid,
                    "function(){return this.tagName==='INPUT'&&this.readOnly&&!this.disabled&&/^(text|search|)$/.test(this.getAttribute('type')||'')}",
                    json!([]),
                )
                .await?;
                if picker == Value::Bool(true) {
                    self.do_pick(id, bid, v).await
                } else if is_file == Value::Bool(true) {
                    let paths: Vec<String> = match v {
                        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
                        _ => vec![text.clone()],
                    };
                    self.do_upload(id, bid, &paths).await
                } else {
                    self.do_type(id, bid, &text).await
                }
            }
        }
    }

    /// After an action: give a navigation a short grace period to show up, let the DOM go
    /// quiet, and if a navigation started wait for it to load and settle too.
    async fn after_action(&mut self, ev: &mut Receiver<Event>) {
        let mut nav = Nav::default();
        // only the page's own site counts as "content still loading" (not analytics, ads, beacons)
        nav.site = self
            .eval("location.hostname")
            .await
            .ok()
            .and_then(|v| v.as_str().map(site_of))
            .unwrap_or_default();
        // grace: form submits / handlers can take a few ms to request navigation
        let grace_end = Instant::now() + Duration::from_millis(100);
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

#[derive(Default)]
struct Nav {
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
fn site_of(host: &str) -> String {
    let parts: Vec<&str> = host.trim_end_matches('.').split('.').collect();
    if parts.len() <= 2 {
        return host.to_string();
    }
    parts[parts.len() - 2..].join(".")
}

impl Nav {
    fn note(&mut self, sid: &str, e: &Event) {
        if e.session_id.as_deref() != Some(sid) {
            return;
        }
        match e.method.as_str() {
            "Page.frameRequestedNavigation" | "Page.frameStartedLoading" => {
                self.started = true;
                self.loaded = false;
            }
            "Page.loadEventFired" => self.loaded = true,
            "Page.navigatedWithinDocument" => self.soft_nav = true,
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

async fn wait_loaded(events: &mut Receiver<Event>, sid: &str, cap: Duration) {
    let hard = Instant::now() + cap;
    loop {
        let left = hard.saturating_duration_since(Instant::now());
        let Ok(Ok(ev)) = timeout(left, events.recv()).await else { return };
        if ev.session_id.as_deref() == Some(sid) && ev.method == "Page.loadEventFired" {
            return;
        }
    }
}

async fn settle(cdp: &Cdp, s: Option<&str>) {
    let quiet_ms = quiet_ms();
    let end = Instant::now() + SETTLE_CAP;
    while Instant::now() < end {
        let r = cdp
            .send(
                "Runtime.evaluate",
                json!({"expression": "performance.now()-(window.__aibLast||0)", "returnByValue": true}),
                s,
            )
            .await;
        let quiet = r
            .ok()
            .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
            .and_then(|v| v["result"]["value"].as_f64())
            .unwrap_or(quiet_ms);
        if quiet >= quiet_ms {
            return;
        }
        tokio::time::sleep(Duration::from_millis((quiet_ms - quiet).max(10.0) as u64)).await;
    }
}

fn field(raw: &str, key: &str) -> Result<String> {
    let v: Value = serde_json::from_str(raw)?;
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::to_owned)
        .with_context(|| format!("missing {key}"))
}

/// The port written in a site ("127.0.0.1:8765", "http://host:8080/x"), if any.
pub fn site_port(site: &str) -> Option<u16> {
    let s = site.trim();
    let s = s.split("://").last().unwrap_or("");
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    s.rsplit_once(':').and_then(|(_, p)| p.parse().ok())
}

/// "https://www.Example.com/a" / "example.com" -> "example.com"; None for wildcards and empties.
pub fn site_host(site: &str) -> Option<String> {
    let s = site.trim().to_ascii_lowercase();
    let s = s.split("://").last().unwrap_or("");
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s.rsplit('@').next().unwrap_or("");
    let s = s.split(':').next().unwrap_or("");
    let s = s.trim_start_matches("www.").trim_matches('.');
    let ok = s.contains('.') || s == "localhost";
    (ok && !s.contains('*') && s.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-')).then(|| s.to_string())
}
