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
/// A coordinate grid over the box `g` {x,y,w,h,step} (viewport px): a line and a number every `step`
/// px, numbers counted from the box's top-left corner and repeated on all four edges. These are the
/// numbers `click_at` takes, so the reader reads a position off the picture instead of guessing it.
const GRID_JS: &str = "(g)=>{const r=document.createElement('div');r.id='__aib_grid';r.style.cssText='position:fixed;left:'+g.x+'px;top:'+g.y+'px;width:'+g.w+'px;height:'+g.h+'px;pointer-events:none;z-index:2147483646;overflow:hidden';const a=(css,t)=>{const d=document.createElement('div');d.style.cssText='position:absolute;'+css;if(t!==undefined){d.textContent=t;d.style.cssText+=';font:bold 11px/12px Arial,sans-serif;color:#fff;background:rgba(0,0,0,.7);padding:0 2px;white-space:nowrap'}r.appendChild(d)};for(let v=0;v<=g.w;v+=g.step){a('left:'+v+'px;top:0;width:1px;height:100%;background:rgba(255,0,255,.5)');a('left:'+(v+1)+'px;top:0',v);a('left:'+(v+1)+'px;bottom:0',v)}for(let v=g.step;v<=g.h;v+=g.step){a('top:'+v+'px;left:0;height:1px;width:100%;background:rgba(255,0,255,.5)');a('top:'+(v+1)+'px;left:0',v);a('top:'+(v+1)+'px;right:0',v)}document.documentElement.appendChild(r)}";
/// A red cross with its coordinates where a click landed (viewport px).
const CROSS_JS: &str = "(p)=>{const r=document.createElement('div');r.id='__aib_cross';r.style.cssText='position:fixed;left:0;top:0;width:100vw;height:100vh;pointer-events:none;z-index:2147483647';const a=(css)=>{const d=document.createElement('div');d.style.cssText='position:absolute;background:#e00;box-shadow:0 0 0 1px #fff;'+css;r.appendChild(d)};a('left:'+(p.x-14)+'px;top:'+(p.y-1)+'px;width:29px;height:3px');a('left:'+(p.x-1)+'px;top:'+(p.y-14)+'px;width:3px;height:29px');const t=document.createElement('div');t.textContent=Math.round(p.x)+','+Math.round(p.y);t.style.cssText='position:absolute;left:'+(p.x+8)+'px;top:'+(p.y+8)+'px;font:bold 12px/14px Arial,sans-serif;color:#fff;background:#e00;padding:0 3px';r.appendChild(t);document.documentElement.appendChild(r)}";
const OVERLAYS_OFF_JS: &str = "(()=>{for(const i of ['__aib_marks','__aib_grid','__aib_cross']){const r=document.getElementById(i);if(r)r.remove()}})()";

/// Grid spacing for a picture `extent` px across: about a dozen lines, on round numbers.
fn grid_step(extent: f64) -> f64 {
    [5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0]
        .into_iter()
        .min_by(|a, b| (a - extent / 12.0).abs().total_cmp(&(b - extent / 12.0).abs()))
        .unwrap_or(100.0)
}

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
    pub async fn screenshot_of(&self, id: u32, grid: bool) -> Option<(Vec<u8>, f64)> {
        self.check_domain().await.ok()?;
        let at = self.eval("[pageXOffset,pageYOffset]").await.ok();
        let shot = self.shoot_element(id, grid).await;
        if let Some(a) = at {
            let _ = self.eval(&format!("scrollTo({},{})", a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0))).await;
        }
        shot
    }

    /// Crop a fully visible element from the viewport frame without moving the page.
    pub async fn screenshot_visible_element(&self, id: u32) -> Option<(Vec<u8>, f64)> {
        self.check_domain().await.ok()?;
        const VIEW: &str = "[innerWidth,innerHeight,scrollX,scrollY,location.href,performance.timeOrigin]";
        let view = self.eval(VIEW).await.ok()?;
        let (vw, vh) = (view[0].as_f64()?, view[1].as_f64()?);
        let bid = self.backend(id).ok()?;
        let area @ [x, y, w, h] = self.live_box(bid).await?;
        if !area.iter().all(|v| v.is_finite())
            || x < 0.0 || y < 0.0 || w < 1.0 || h < 1.0 || x + w > vw || y + h > vh
        {
            return None;
        }
        let (jpeg, _) = self.screenshot().await?;
        if self.eval(VIEW).await.ok()? != view || self.live_box(bid).await? != area {
            return None;
        }
        let frame = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).ok()?;
        let (sx, sy) = (f64::from(frame.width()) / vw, f64::from(frame.height()) / vh);
        let left = (x * sx).floor() as u32;
        let top = (y * sy).floor() as u32;
        let right = (((x + w) * sx).ceil() as u32).min(frame.width());
        let bottom = (((y + h) * sy).ceil() as u32).min(frame.height());
        let cropped = frame.crop_imm(left, top, right.checked_sub(left)?, bottom.checked_sub(top)?);
        let mut result = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut result, 88)
            .encode_image(&cropped).ok()?;
        Some((result, w))
    }

    async fn shoot_element(&self, id: u32, grid: bool) -> Option<(Vec<u8>, f64)> {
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
        if grid {
            let g = json!({"x": x, "y": y, "w": w, "h": h, "step": grid_step(w.max(h))});
            let _ = self.eval(&format!("({GRID_JS})({g})")).await;
        }
        let r = self
            .cdp()
            .send(
                "Page.captureScreenshot",
                json!({"format": "jpeg", "quality": 70, "captureBeyondViewport": true,
                       "clip": {"x": x + ox, "y": y + oy, "width": w, "height": h, "scale": scale}}),
                self.s(),
            )
            .await;
        if grid {
            let _ = self.eval(OVERLAYS_OFF_JS).await;
        }
        let r = r.ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str()?).ok()?;
        Some((bytes, w))
    }

    #[cfg(all(windows, target_env = "msvc"))]
    async fn window_shot(&self) -> Option<(Vec<u8>, f64)> {
        const VIEW: &str = "[innerWidth,innerHeight,devicePixelRatio,document.visibilityState,location.href,scrollX,scrollY,performance.timeOrigin]";
        let view = self.eval(VIEW).await.ok()?;
        if view[3] != "visible" { return None; }
        let (w, h, scale) = (view[0].as_f64()?, view[1].as_f64()?, view[2].as_f64()?);
        let pid = self.browser.process_id()?;
        let jpeg = wgc::capture(pid, (w * scale).round() as i32, (h * scale).round() as i32).await?;
        if self.eval(VIEW).await.ok()? != view { return None; }
        Some((jpeg, w))
    }

    /// JPEG of the current viewport and the CSS viewport width it was taken at.
    pub async fn screenshot(&self) -> Option<(Vec<u8>, f64)> {
        self.check_domain().await.ok()?;
        use base64::Engine;
        let started = Instant::now();
        let trace = |backend: &str| {
            if std::env::var_os("AIB_CAPTURE_TRACE").is_some() {
                eprintln!("viewport backend={backend} elapsed_us={}", started.elapsed().as_micros());
            }
        };
        #[cfg(all(windows, target_env = "msvc"))]
        if self.mode != Mode::Headless && self.emu.viewport.is_none() && wgc::available() {
            if let Some(shot) = self.window_shot().await {
                trace("wgc");
                return Some(shot);
            }
        }
        let vw = self.eval("innerWidth").await.ok().and_then(|v| v.as_f64()).unwrap_or(1280.0);
        let r = self
            .cdp()
            .send("Page.captureScreenshot", json!({"format": "jpeg", "quality": 60}), self.s())
            .await
            .ok()?;
        let v: Value = serde_json::from_str(r.get()).ok()?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str()?).ok()?;
        trace("cdp");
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
    pub async fn marked_screenshot(&self, grid: bool, cross: Option<(f64, f64)>, marks: bool) -> Option<Shot> {
        self.check_domain().await.ok()?;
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
                marks && w >= MARK_MIN && h >= MARK_MIN && w * h <= 0.5 * vw * vh && x + w > sx && x < sx + vw && y + h > sy && y < sy + vh
            })
            .take(MARKS_MAX * 2)
            .collect();
        let boxes = futures_util::future::join_all(cands.iter().map(|e| self.live_box(e.backend_node_id))).await;
        let mut layer = Vec::new();
        let mut marked = Vec::new();
        for (e, b) in cands.iter().zip(boxes) {
            let Some([x, y, w, h]) = b else { continue };
            if w < MARK_MIN || h < MARK_MIN || x + w <= 0.0 || y + h <= 0.0 || x >= vw || y >= vh || marked.len() >= MARKS_MAX {
                continue;
            }
            layer.push(json!({"id": e.id, "kind": e.kind, "x": x, "y": y, "w": w, "h": h}));
            marked.push(e.id);
        }
        let expr = format!("({MARKS_JS})({})", Value::Array(layer));
        let _ = self.eval(&expr).await;
        if grid {
            let g = json!({"x": 0, "y": 0, "w": vw, "h": vh, "step": grid_step(vw.max(vh))});
            let _ = self.eval(&format!("({GRID_JS})({g})")).await;
        }
        if let Some((x, y)) = cross {
            let _ = self.eval(&format!("({CROSS_JS})({})", json!({"x": x, "y": y}))).await;
        }
        let shot = self.screenshot().await;
        let _ = self.eval(OVERLAYS_OFF_JS).await;
        Some(Shot { img: shot?.0, marked })
    }
}
