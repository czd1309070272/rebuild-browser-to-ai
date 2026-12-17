//! Moving around a page: load a URL, take the snapshot, scroll, screenshots, element geometry.

use super::*;

/// Above this many elements the DOM rectangles are left out of the snapshot (about 6 000 elements
/// is a long article).
const BIG_PAGE_ELEMENTS: usize = 6_000;
/// Above this many elements the page is not taken apart at all (its text is shown instead): the
/// snapshot would take seconds and tens of MB, and no one reads a page of this kind element by element.
const MAX_ELEMENTS: usize = 150_000;

impl Session {
    pub(crate) async fn check_domain(&self) -> Result<()> {
        let policy = crate::cdp::access::policy()?;
        if !policy.enabled { return Ok(()); }
        let raw = self.cdp().send("Page.getFrameTree", json!({}), self.s()).await?;
        let tree: Value = serde_json::from_str(raw.get())?;
        let url = tree["frameTree"]["frame"]["url"].as_str().unwrap_or_default();
        anyhow::ensure!(policy.allows(url), "当前页面不在域名白名单内，请打开允许的域名");
        Ok(())
    }

    /// Scroll like a user would (real wheel events, so lazy loading / infinite scroll trigger).
    pub async fn scroll(&mut self, dir: &str, pages: f64) -> Result<()> {
        let lease = crate::pace::acquire().await?;
        let before_top = self.viewport().await.0;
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
        drop(lease);
        // let scroll handlers fire and any lazy content start loading (observers, debounced
        // handlers, a slow answer), then wait for it to land. A scroll that moved nothing (already
        // at the end) triggers nothing: no waiting.
        let after = self.viewport().await.0;
        // (a wheel over a box with its own scrollbar moves that box, not the page)
        let in_box = self
            .eval("(()=>{let e=document.elementFromPoint(innerWidth/2,innerHeight/2);while(e&&e!==document.documentElement&&e!==document.body){const s=getComputedStyle(e);if(/(auto|scroll|overlay)/.test(s.overflowY)&&e.scrollHeight>e.clientHeight+1)return true;e=e.parentElement}return false})()")
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if (after - before_top).abs() >= 1.0 || in_box {
            tokio::time::sleep(Duration::from_millis(300)).await;
        } else {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        settle(self.cdp(), self.s()).await;
        self.sync_tabs().await;
        Ok(())
    }

    /// Scroll the scrollable box that element `id` sits in (a terms text, a list, a grid), not the
    /// page; the box's own scroll handlers run. Says where the box ended up.
    pub async fn scroll_in(&mut self, id: u32, dir: &str, pages: f64) -> Result<String> {
        if !matches!(dir, "down" | "up" | "top" | "bottom") {
            bail!("direction must be down, up, top or bottom");
        }
        let bid = self.backend(id)?;
        const JS: &str = "function(dir,pages){const sc=e=>/(auto|scroll|overlay)/.test(getComputedStyle(e).overflowY)&&e.scrollHeight>e.clientHeight+1;\
let n=this;while(n&&n.nodeType===1&&!sc(n)){n=n.parentElement||(n.getRootNode&&n.getRootNode().host)||null}\
if(!n||n.nodeType!==1||n===document.body||n===document.documentElement)return {found:false};\
const h=n.clientHeight;if(dir==='top')n.scrollTop=0;else if(dir==='bottom')n.scrollTop=n.scrollHeight;else n.scrollTop+=(dir==='up'?-1:1)*h*0.9*pages;\
const d=(n.tagName.toLowerCase()+(n.id?'#'+n.id:'')+(n.getAttribute('aria-label')?' \"'+n.getAttribute('aria-label')+'\"':''));\
return {found:true,top:Math.round(n.scrollTop),max:Math.round(n.scrollHeight-n.clientHeight),what:d}}";
        let r = self.call_on(bid, JS, json!([{"value": dir}, {"value": pages}])).await?;
        if r["found"].as_bool() != Some(true) {
            return Ok(format!("scroll: element {id} is not inside a scrollable box; use scroll without id for the page"));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        settle(self.cdp(), self.s()).await;
        self.sync_tabs().await;
        let (top, max) = (r["top"].as_i64().unwrap_or(0), r["max"].as_i64().unwrap_or(0));
        let at = if top >= max { "the end" } else if top == 0 { "the top" } else { "part way" };
        Ok(format!("scrolled {} to {at} ({top} of {max} px)", r["what"].as_str().unwrap_or("the box")))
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

    pub async fn goto(&mut self, url: &str) -> Result<()> {
        crate::cdp::access::check(url)?;
        self.ids_sid.clear(); // a page opened on purpose is numbered from 1 again
        let mut ev = self.cdp().subscribe();
        let r = self.cdp().send("Page.navigate", json!({"url": url}), self.s()).await?;
        let v: Value = serde_json::from_str(r.get())?;
        if let Some(e) = v.get("errorText").and_then(|e| e.as_str()) {
            let why = match e {
                "net::ERR_BLOCKED_BY_CLIENT" => "页面请求被拦截，请检查域名白名单及跳转目标",
                "net::ERR_CONNECTION_REFUSED" => "nothing is listening at that address (is the server running, is the port right?)",
                "net::ERR_NAME_NOT_RESOLVED" => "the host name was not found (typo, or no network)",
                "net::ERR_UNSAFE_PORT" => "the browser refuses to connect to that port; use another one",
                "net::ERR_CONNECTION_TIMED_OUT" | "net::ERR_TIMED_OUT" => "the server did not answer in time",
                "net::ERR_CERT_AUTHORITY_INVALID" | "net::ERR_CERT_COMMON_NAME_INVALID" | "net::ERR_CERT_DATE_INVALID" => {
                    "the site's certificate is not valid; aib does not click through that"
                }
                _ => "",
            };
            let why = if why.is_empty() { String::new() } else { format!(": {why}") };
            bail!("navigation failed: {e}{why}. The tab now shows the browser's error page, not the previous page; open another address");
        }
        // a change of the #fragment (or a pushState-style route) stays in the same document: the
        // browser answers without a loader id and no load event ever comes, so do not wait for one
        if v.get("loaderId").is_some() {
            wait_loaded(&mut ev, &self.sid, Duration::from_secs(20)).await;
        }
        settle(self.cdp(), self.s()).await;
        self.wait_content().await;
        self.wait_loaders().await;
        Ok(())
    }

    /// The page's "has it changed" string right now (None while loading, or when it cannot say).
    async fn change_key(&self) -> Option<String> {
        let v = self.eval(PROBE_JS).await.ok()?;
        v.as_str().map(|s| format!("{}|{s}", self.sid))
    }

    /// `snapshot`, but when nothing has changed since the last one (same address, no mutation,
    /// same scroll, window and form values; no frames or shadow roots; not a window a person is
    /// using) the last one stands: a big page costs 100 to 200 ms to take again. Only for calls
    /// that look and do not act.
    pub async fn snapshot_if_changed(&mut self) -> Result<bool> {
        if self.snap_cacheable && self.last.is_some() && self.mode != Mode::Visible {
            if let (Some(k), Some(now)) = (self.snap_key.as_ref(), self.change_key().await) {
                if *k == now {
                    return Ok(true);
                }
            }
        }
        self.snapshot().await?;
        Ok(false)
    }

    /// After an action on a big page (tens of thousands of nodes: a second or more to take apart
    /// again): if nothing on the page changed but the values of its form controls (same address,
    /// same mutation count, same scroll and window), keep the last look and say so. A small page, a
    /// page that did change, frames, shadow roots and a window a person uses all get the full
    /// snapshot. Returns the node count when the snapshot was skipped.
    pub async fn snapshot_after_action(&mut self) -> Result<Option<usize>> {
        const BIG_NODES: usize = 20_000;
        if self.snap_cacheable && self.mode != Mode::Visible {
            if let (Some(k), Some(p)) = (self.snap_key.as_ref(), self.last.as_ref()) {
                if p.node_count > BIG_NODES {
                    if let Some(now) = self.change_key().await {
                        // everything but the trailing hash of the form values
                        if k.rsplit_once('|').map(|x| x.0) == now.rsplit_once('|').map(|x| x.0) {
                            return Ok(Some(p.node_count));
                        }
                    }
                }
            }
        }
        self.snapshot().await?;
        Ok(None)
    }

    /// A page with more elements than anything useful has: take its text and nothing else.
    async fn snapshot_text_only(&mut self, n_elements: usize) -> Result<Timings> {
        let t = Instant::now();
        let v = self
            .eval("({url:location.href,title:document.title,text:document.body?document.body.innerText.slice(0,400000):''})")
            .await?;
        let next = self.last.as_ref().map_or(1, |p| p.next_id);
        let page = reform::Reformed::text_only(
            v["title"].as_str().unwrap_or("").to_string(),
            v["url"].as_str().unwrap_or("").to_string(),
            v["text"].as_str().unwrap_or(""),
            n_elements,
            next,
        );
        self.elements = Vec::new();
        self.ids_sid = self.sid.clone();
        self.last = Some(page);
        self.snap_key = None;
        self.snap_cacheable = false;
        Ok(Timings { snapshot: t.elapsed(), reform: Duration::ZERO })
    }

    pub async fn snapshot(&mut self) -> Result<Timings> {
        self.check_domain().await?;
        let key = self.change_key().await; // before the capture: a change during it shows up next time
        // How big is the page? The browser's cost and the size of what it sends grow with the number
        // of nodes: 2 ms for a form, 150 ms at 2 000 elements... about a second at 80 000.
        let n_elements = self.eval("document.getElementsByTagName('*').length").await.ok().and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if n_elements > MAX_ELEMENTS {
            return self.snapshot_text_only(n_elements).await;
        }
        let t = Instant::now();
        // The element rectangles (offset / client / scroll sizes) cost about 40% of the capture and
        // only serve to mark boxes that scroll inside the page: big pages go without them.
        let rects = n_elements <= BIG_PAGE_ELEMENTS;
        let (raw, scale) = tokio::join!(
            self.cdp().send(
                "DOMSnapshot.captureSnapshot",
                json!({"computedStyles": reform::STYLES, "includeDOMRects": rects}),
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
        let plain = snap.plain();
        snap.flatten_frames();
        let snapshot = t.elapsed();
        let t = Instant::now();
        // an element that is still on the page keeps its id (what a reply said stays true); only
        // what is new gets a new number
        let prior = self.last.as_ref().filter(|_| self.ids_sid == self.sid).map(reform::IdMemory::of);
        let page = reform::reform(&snap, crate::vision::enabled(), prior).context("empty snapshot")?;
        let reform = t.elapsed();
        self.elements = page.elements.clone();
        self.ids_sid = self.sid.clone();
        self.last = Some(page);
        self.snap_key = key;
        self.snap_cacheable = plain;
        Ok(Timings { snapshot, reform })
    }

    // ---------- actions ----------

    /// Border box of element `id` in viewport CSS px (x, y, w, h).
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
}
