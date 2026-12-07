//! Pictures of the page: the viewport (with element ids drawn on it), one element, and the
//! geometry the reader needs to understand them.

use super::*;

/// Biggest area of an element picture (CSS px per side), and the edge its image is scaled down to.
const CLIP_MAX: f64 = 2400.0;
const SHOT_EDGE: f64 = 1024.0;
/// Most elements numbered on one viewport picture, and smallest box worth a number.
const MARKS_MAX: usize = 60;
const MARK_MIN: f64 = 6.0;

/// Draws a numbered, coloured box for every element in `m` over the page, on a layer that takes no
/// clicks. Colours: blue link, red button / click, orange picture or canvas, green anything else.
const MARKS_JS: &str = "(m)=>{const r=document.createElement('div');r.id='__aib_marks';r.style.cssText='position:fixed;left:0;top:0;width:100vw;height:100vh;pointer-events:none;z-index:2147483647';const col={link:'#1a73e8',button:'#d93025',click:'#d93025',image:'#e8710a',canvas:'#e8710a',iframe:'#e8710a',embed:'#e8710a'};for(const e of m){const c=col[e.kind]||'#188038';const b=document.createElement('div');b.style.cssText='position:absolute;box-sizing:border-box;border:2px solid '+c+';left:'+e.x+'px;top:'+e.y+'px;width:'+e.w+'px;height:'+e.h+'px';const t=document.createElement('div');t.textContent=e.id;t.style.cssText='position:absolute;left:-2px;top:'+(e.y<18?'0':'-18px')+';font:bold 13px/16px Arial,sans-serif;color:#fff;background:'+c+';padding:0 3px;white-space:nowrap';b.appendChild(t);r.appendChild(b)}document.documentElement.appendChild(r)}";
const MARKS_OFF_JS: &str = "(()=>{const r=document.getElementById('__aib_marks');if(r)r.remove()})()";

/// A viewport picture and the ids drawn on it, in page order.
pub struct Shot {
    pub img: Vec<u8>,
    pub marked: Vec<u32>,
}

impl Session {
    pub fn element(&self, id: u32) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    /// A picture of one element, long edge capped so it stays cheap. The page is scrolled to it for
    /// the picture (so lazy content loads) and put back where it was.
    pub async fn screenshot_of(&self, id: u32) -> Option<(Vec<u8>, f64)> {
        let at = self.eval("[pageXOffset,pageYOffset]").await.ok();
        let shot = self.shoot_element(id).await;
        if let Some(a) = at {
            let _ = self.eval(&format!("scrollTo({},{})", a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0))).await;
        }
        shot
    }

    async fn shoot_element(&self, id: u32) -> Option<(Vec<u8>, f64)> {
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

    /// Where an element is on screen right now (viewport coordinates), without scrolling to it.
    async fn live_box(&self, bid: i64) -> Option<[f64; 4]> {
        let r = self.cdp().send("DOM.getBoxModel", json!({"backendNodeId": bid}), self.s()).await.ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        let q: Vec<f64> = v["model"]["border"].as_array()?.iter().filter_map(|n| n.as_f64()).collect();
        if q.len() < 8 {
            return None;
        }
        let (xs, ys) = ([q[0], q[2], q[4], q[6]], [q[1], q[3], q[5], q[7]]);
        let (x0, x1) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
        let (y0, y1) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
        Some([x0, y0, x1 - x0, y1 - y0])
    }

    /// The viewport with every element on it numbered by its id, so what the reader sees lines up
    /// with the ids it can click. Boxes are measured live (the page may have moved since the last
    /// read); the numbers are drawn on a temporary layer that is removed right after the capture.
    pub async fn marked_screenshot(&self) -> Option<Shot> {
        let v = self.eval("[innerWidth,innerHeight,pageXOffset,pageYOffset]").await.ok()?;
        let n = |k: usize| v[k].as_f64().unwrap_or(0.0);
        let (vw, vh, sx, sy) = (n(0), n(1), n(2), n(3));
        // elements whose last known box touches the viewport; a box covering most of it is a
        // container, not a thing to point at
        let cands: Vec<&Element> = self
            .elements
            .iter()
            .filter(|e| {
                let [x, y, w, h] = e.rect;
                w >= MARK_MIN && h >= MARK_MIN && w * h <= 0.5 * vw * vh && x + w > sx && x < sx + vw && y + h > sy && y < sy + vh
            })
            .take(MARKS_MAX * 2)
            .collect();
        let boxes = futures_util::future::join_all(cands.iter().map(|e| self.live_box(e.backend_node_id))).await;
        let mut marks = Vec::new();
        let mut marked = Vec::new();
        for (e, b) in cands.iter().zip(boxes) {
            let Some([x, y, w, h]) = b else { continue };
            if w < MARK_MIN || h < MARK_MIN || x + w <= 0.0 || y + h <= 0.0 || x >= vw || y >= vh || marked.len() >= MARKS_MAX {
                continue;
            }
            marks.push(json!({"id": e.id, "kind": e.kind, "x": x, "y": y, "w": w, "h": h}));
            marked.push(e.id);
        }
        let expr = format!("({MARKS_JS})({})", Value::Array(marks));
        let _ = self.eval(&expr).await;
        let shot = self.screenshot().await;
        let _ = self.eval(MARKS_OFF_JS).await;
        Some(Shot { img: shot?.0, marked })
    }
}
