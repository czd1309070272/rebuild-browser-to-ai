//! Browser lifecycle for a session: headless <-> visible hand-off, window placement, relaunch, per-site data.

use super::*;

/// Fields changed from their starting value (not passwords, files, hidden), scroll, sessionStorage.
const CAPTURE_JS: &str = "(()=>{const f=[],cnt={};for(const e of document.querySelectorAll('input,textarea,select')){\
const t=(e.type||e.tagName).toLowerCase();if(['password','file','hidden','submit','button','image','reset'].includes(t))continue;\
const k=t+'|'+(e.name||e.id||e.getAttribute('aria-label')||e.placeholder||'');cnt[k]=(cnt[k]||0)+1;\
let v,changed;if(t==='checkbox'||t==='radio'){v=e.checked;changed=e.checked!==e.defaultChecked}\
else if(e.tagName==='SELECT'){v=e.multiple?[...e.selectedOptions].map(o=>o.value):e.value;changed=[...e.options].some(o=>o.selected!==o.defaultSelected)}\
else{v=e.value;changed=e.value!==e.defaultValue}\
if(changed)f.push({k,n:cnt[k],t,v,rv:t==='radio'?e.value:null})}\
let ss={};try{for(let i=0;i<sessionStorage.length;i++){const k=sessionStorage.key(i);ss[k]=sessionStorage.getItem(k)}}catch(e){}\
const ce=[...document.querySelectorAll('[contenteditable=\"\"],[contenteditable=true]')].map((e,i)=>({i,k:e.id||e.getAttribute('aria-label')||'',h:e.innerHTML.slice(0,200000)})).filter(x=>x.h&&x.h.replace(/<br\\/?>/g,'').trim());\
return {url:location.href,sx:scrollX,sy:scrollY,fields:f,ce,ss}})()";

/// Put the captured fields back (matched by type, name and position) and the scroll position.
const RESTORE_JS: &str = "function(st){const cnt={};const set=(e,v)=>{const p=e.tagName==='SELECT'?HTMLSelectElement.prototype:e.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;\
const d=Object.getOwnPropertyDescriptor(p,'value');d.set.call(e,v)};\
for(const e of document.querySelectorAll('input,textarea,select')){const t=(e.type||e.tagName).toLowerCase();\
const k=t+'|'+(e.name||e.id||e.getAttribute('aria-label')||e.placeholder||'');cnt[k]=(cnt[k]||0)+1;\
const r=st.fields.find(f=>f.k===k&&f.n===cnt[k]);if(!r)continue;\
if(t==='checkbox'||t==='radio'){if(t==='radio'&&r.rv!==e.value)continue;e.checked=r.v}\
else if(e.tagName==='SELECT'){if(Array.isArray(r.v)){for(const o of e.options)o.selected=r.v.includes(o.value)}else set(e,r.v)}\
else set(e,r.v);\
e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}))}\
const eds=[...document.querySelectorAll('[contenteditable=\"\"],[contenteditable=true]')];\
for(const r of st.ce||[]){const e=eds[r.i];if(!e||(r.k&&(e.id||e.getAttribute('aria-label')||'')!==r.k))continue;\
if(e.innerHTML.replace(/<br\\/?>/g,'').trim())continue;e.innerHTML=r.h;e.dispatchEvent(new InputEvent('input',{bubbles:true}))}\
scrollTo(st.sx||0,st.sy||0)}";

/// Where a browser was, in enough detail to put a new one there (see `Session::checkpoint`).
pub struct Checkpoint {
    url: String,
    cookies: Option<Value>,
    state: Option<Value>,
    emu: Emu,
}

impl Session {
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
        // The window the person worked in goes off screen and stays the AI's view: a new browser
        // would load the page again and lose what they typed and the check they passed. The next
        // `open` of an ordinary site goes back to the fast headless view by itself.
        if self.mode == Mode::Visible {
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
    pub(super) async fn place_window(&self, show: bool) {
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
    pub(super) async fn current_url(&self) -> Option<String> {
        let r = self
            .cdp()
            .send("Runtime.evaluate", json!({"expression": "location.href", "returnByValue": true}), self.s())
            .await
            .ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        v["result"]["value"].as_str().map(str::to_owned)
    }

    pub(super) async fn relaunch(self, mode: Mode, to: Option<&str>) -> Result<Session> {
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
        let emu = self.emu.clone();
        // what the person or the AI entered on this page, so the new browser can put it back
        let state = self.capture_state().await;
        let profile = std::sync::Arc::try_unwrap(self.browser).map_err(|_| anyhow!("stop named lanes before switching browser mode"))?.close_keep().await;
        let mut s = Session::start(mode, Some(profile)).await?;
        s.put_back(mode, url, cookies, state, emu).await?;
        Ok(s)
    }

    /// What a new browser needs to carry on where this one is: the page, the cookies, what was
    /// typed, the emulation. Taken while the page still answers; used if it freezes or crashes.
    pub async fn checkpoint(&self) -> Option<Checkpoint> {
        if self.mode == Mode::Visible || self.stalled() {
            return None;
        }
        let url = self.last.as_ref().map(|p| p.url.clone()).filter(|u| u.starts_with("http") || u.starts_with("file:"))?;
        let cookies = self
            .cdp()
            .send("Network.getAllCookies", json!({}), self.s())
            .await
            .ok()
            .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
            .and_then(|v| v.get("cookies").cloned());
        let state = self.capture_state().await;
        Some(Checkpoint { url, cookies, state, emu: self.emu.clone() })
    }

    /// A new browser on the page of `cp`, with its cookies and typed values put back. Says what
    /// came back.
    pub async fn recover(cp: Checkpoint) -> Result<(Session, String)> {
        let mut s = Session::start(Mode::Headless, None).await?;
        let typed = cp.state.as_ref().and_then(|st| st["fields"].as_array().map(|f| f.len())).unwrap_or(0);
        s.put_back(Mode::Headless, cp.url.clone(), cp.cookies, cp.state, cp.emu).await?;
        let what = if typed > 0 { format!("; {typed} typed or chosen values put back") } else { String::new() };
        Ok((s, format!("the browser was restarted after the page stopped answering and reopened {} with its cookies{what}; element ids start from 1 again", cp.url)))
    }

    /// Open `url` in this fresh browser and put back cookies, emulation, sessionStorage, typed
    /// values and the scroll position of the page it replaces.
    async fn put_back(&mut self, mode: Mode, url: String, cookies: Option<Value>, state: Option<Value>, emu: Emu) -> Result<()> {
        let s = self;
        if let Some(st) = state.as_ref().filter(|st| st["url"].as_str() == Some(url.as_str())) {
            // sessionStorage belongs to the tab: set it again before the page's own scripts run
            if st["ss"].as_object().is_some_and(|o| !o.is_empty()) {
                let origin = url.split_once("://").map(|(sc, r)| format!("{sc}://{}", r.split(['/', '?', '#']).next().unwrap_or(""))).unwrap_or_default();
                let src = format!(
                    "if(location.origin==={}){{const d={};for(const k in d)if(sessionStorage.getItem(k)===null)sessionStorage.setItem(k,d[k])}}",
                    json!(origin),
                    st["ss"]
                );
                let _ = s.cdp().send("Page.addScriptToEvaluateOnNewDocument", json!({"source": src}), s.s()).await;
            }
        }
        // what `emulate` set follows the page into the new browser (not into a window a human uses)
        if !emu.is_default() && mode != Mode::Visible {
            s.emu = emu;
            let origin = url.split_once("://").filter(|_| super::evaluate::own_page(&url)).map(|(sc, r)| format!("{sc}://{}", r.split(['/', '?', '#']).next().unwrap_or("")));
            let sid = s.sid.clone();
            let _ = s.emu_apply(&sid, origin.as_deref(), false).await;
        } else if !emu.is_default() {
            s.emu = emu; // kept, applied again when the headless browser comes back
        }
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
            if let Some(st) = state.filter(|st| st["url"].as_str() == Some(url.as_str())) {
                let _ = s.eval(&format!("({RESTORE_JS})({st})")).await;
                settle(s.cdp(), s.s()).await;
            }
        }
        Ok(())
    }

    /// The fields the page shows with something other than their starting value, the scroll
    /// position and sessionStorage: what a reload would lose. Passwords and files are left out.
    pub(super) async fn capture_state(&self) -> Option<Value> {
        let v = self.eval(CAPTURE_JS).await.ok()?;
        v.is_object().then_some(v)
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

}
