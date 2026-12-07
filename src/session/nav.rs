//! Moving around a page: load a URL, take the snapshot, scroll, screenshots, element geometry.

use super::*;

/// Biggest area of an element picture (CSS px per side), and the edge its image is scaled down to.
const CLIP_MAX: f64 = 2400.0;
const SHOT_EDGE: f64 = 1024.0;

impl Session {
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
        let page = reform::reform(&snap, crate::vision::enabled()).context("empty snapshot")?;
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
    /// A picture of one element, scrolled into view, long edge capped so it stays cheap.
    pub async fn screenshot_of(&self, id: u32) -> Option<(Vec<u8>, f64)> {
        use base64::Engine;
        let [x, y, w, h] = self.element_box(id).await?;
        if w < 1.0 || h < 1.0 {
            return None;
        }
        // a lazy picture starts loading once it is scrolled into view: give it a moment
        if let Ok(bid) = self.backend(id) {
            for _ in 0..10 {
                let done = self
                    .call_on(bid, "function(){return this.tagName!=='IMG'||(this.complete&&this.naturalWidth>0)}", json!([]))
                    .await
                    .ok()
                    .and_then(|v| v["result"]["value"].as_bool())
                    .unwrap_or(true);
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        let [x, y, w, h] = self.element_box(id).await.unwrap_or([x, y, w, h]);
        // the box is relative to the viewport; the capture clip is relative to the page
        let off = self.eval("[pageXOffset,pageYOffset]").await.ok()?;
        let (ox, oy) = (off[0].as_f64().unwrap_or(0.0), off[1].as_f64().unwrap_or(0.0));
        let (w, h) = (w.min(CLIP_MAX), h.min(CLIP_MAX));
        let scale = (SHOT_EDGE / w.max(h)).min(1.0);
        let r = self
            .cdp()
            .send(
                "Page.captureScreenshot",
                json!({"format": "jpeg", "quality": 70, "captureBeyondViewport": true,
                       "clip": {"x": x + ox, "y": y + oy, "width": w, "height": h, "scale": scale}}),
                self.s(),
            )
            .await
            .ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str()?).ok()?;
        Some((bytes, w))
    }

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

}
