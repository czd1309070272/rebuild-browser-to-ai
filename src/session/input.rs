//! Acting on elements: click, type, select, upload, fill (including custom dropdowns and pickers).

use super::*;

pub(super) fn picker_format(ty: &str) -> &'static str {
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

/// Separators of a cascader path ("Zhejiang / Hangzhou / West Lake").
pub(super) const PATH_SEPS: &[char] = &['/', '>', '›', '／'];

/// "Control+a" -> (key, code, windowsVirtualKeyCode, text it types, modifier bits: Alt 1, Control 2, Meta 4, Shift 8).
fn parse_key(spec: &str) -> Result<(String, String, i64, Option<String>, i64)> {
    let parts: Vec<&str> = if spec.len() > 1 && spec.ends_with('+') { vec![spec] } else { spec.split('+').collect() };
    let (name, mods_in) = parts.split_last().ok_or_else(|| anyhow!("give a key, like Enter or Control+a"))?;
    let mut mods = 0;
    for m in mods_in {
        mods |= match m.to_ascii_lowercase().as_str() {
            "alt" | "option" => 1,
            "control" | "ctrl" => 2,
            "meta" | "cmd" | "command" => 4,
            "shift" => 8,
            other => bail!("unknown modifier {other:?} (Alt, Control, Meta, Shift)"),
        };
    }
    let named = |k: &str, c: &str, vk: i64, t: Option<&str>| Ok((k.to_string(), c.to_string(), vk, t.map(str::to_string), mods));
    match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => named("Enter", "Enter", 13, Some("\r")),
        "escape" | "esc" => named("Escape", "Escape", 27, None),
        "tab" => named("Tab", "Tab", 9, None),
        "backspace" => named("Backspace", "Backspace", 8, None),
        "delete" | "del" => named("Delete", "Delete", 46, None),
        "space" | " " => named(" ", "Space", 32, Some(" ")),
        "arrowup" | "up" => named("ArrowUp", "ArrowUp", 38, None),
        "arrowdown" | "down" => named("ArrowDown", "ArrowDown", 40, None),
        "arrowleft" | "left" => named("ArrowLeft", "ArrowLeft", 37, None),
        "arrowright" | "right" => named("ArrowRight", "ArrowRight", 39, None),
        "home" => named("Home", "Home", 36, None),
        "end" => named("End", "End", 35, None),
        "pageup" => named("PageUp", "PageUp", 33, None),
        "pagedown" => named("PageDown", "PageDown", 34, None),
        _ => {
            let mut cs = name.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) if c.is_ascii_alphabetic() => {
                    let shifted = mods & 8 != 0;
                    let ch = if shifted { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
                    Ok((ch.to_string(), format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as i64, Some(ch.to_string()), mods))
                }
                (Some(c), None) if c.is_ascii_digit() => Ok((c.to_string(), format!("Digit{c}"), c as i64, Some(c.to_string()), mods)),
                (Some(c), None) => Ok((c.to_string(), String::new(), c as i64, Some(c.to_string()), mods)),
                _ => bail!("unknown key {name:?}: use Enter, Escape, Tab, Backspace, Delete, Space, ArrowUp/Down/Left/Right, Home, End, PageUp, PageDown or one character"),
            }
        }
    }
}

impl Session {
    pub(super) fn backend(&self, id: u32) -> Result<i64> {
        self.elements
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.backend_node_id)
            .ok_or_else(|| anyhow!("unknown element id {id}; call read to refresh ids"))
    }

    pub(super) async fn object_id(&self, backend: i64) -> Result<String> {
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

    pub(super) async fn call_on(&self, backend: i64, func: &str, args: Value) -> Result<Value> {
        let mut v = self.call_result(backend, func, args, true, false).await?;
        Ok(v.get_mut("value").map(Value::take).unwrap_or_default())
    }

    pub(super) async fn call_result(&self, backend: i64, func: &str, args: Value, by_value: bool, await_promise: bool) -> Result<Value> {
        let oid = self.object_id(backend).await?;
        let r = self
            .cdp()
            .send(
                "Runtime.callFunctionOn",
                json!({"objectId": oid, "functionDeclaration": func, "arguments": args,
                       "returnByValue": by_value, "awaitPromise": await_promise}),
                self.s(),
            )
            .await?;
        let mut v: Value = serde_json::from_str(r.get())?;
        if let Some(ex) = v.get("exceptionDetails") {
            bail!("script error: {}", ex["text"].as_str().unwrap_or("exception"));
        }
        Ok(v["result"].take())
    }

    pub async fn click(&mut self, id: u32) -> Result<Option<String>> {
        let bid = self.backend(id)?;
        let mut ev = self.cdp().subscribe();
        self.do_click(bid).await?;
        // a checkbox, radio or switch toggles; it does not navigate
        let toggle = self.elements.iter().any(|e| e.id == id && e.kind == "toggle");
        self.after_action_grace(&mut ev, if toggle { 40 } else { 100 }).await;
        if toggle {
            // Inspect only the original node. A re-render may already have removed it.
            let state = self.call_on(bid, include_str!("checked.js"), json!([{"value":true},{"value":true}])).await;
            let status = match state.as_ref().ok() {
                Some(Value::Bool(true)) => "checked",
                Some(Value::Bool(false)) => "unchecked",
                Some(Value::String(v)) if v == "mixed" => "mixed",
                _ => "state unavailable",
            };
            return Ok(Some(format!("toggle {id}: {status}")));
        }
        Ok(None)
    }

    /// Click at a point of the page for things that have no element id (a canvas, a map, a drawn
    /// control). `(x, y)` are CSS px from the top-left of the viewport, or, with an element `id`, from
    /// the top-left of that element. Returns where the click landed in viewport px.
    pub async fn click_at(&mut self, x: f64, y: f64, id: Option<u32>) -> Result<(f64, f64)> {
        let lease = crate::pace::acquire().await?;
        let (px, py) = match id {
            Some(id) => {
                let [bx, by, w, h] = self
                    .element_box(id)
                    .await
                    .ok_or_else(|| anyhow!("element {id} has no visible box to click in (call read to refresh ids)"))?;
                if x < 0.0 || y < 0.0 || x > w || y > h {
                    bail!("({x}, {y}) is outside element {id}, which is {}x{} px: give x 0-{} and y 0-{} counted from its top-left corner", w as i64, h as i64, w as i64, h as i64);
                }
                (bx + x, by + y)
            }
            None => {
                let (_, vh, _) = self.viewport().await;
                let vw = self.eval("innerWidth").await.ok().and_then(|v| v.as_f64()).unwrap_or(1280.0);
                if x < 0.0 || y < 0.0 || x >= vw || y >= vh {
                    bail!("({x}, {y}) is outside the viewport, which is {}x{} px: take a new screenshot and read the position again", vw as i64, vh as i64);
                }
                (x, y)
            }
        };
        let mut ev = self.cdp().subscribe();
        self.click_point(px, py).await?;
        self.last_click = Some((px, py));
        drop(lease);
        self.after_action(&mut ev).await;
        Ok((px, py))
    }

    /// Real mouse events at a viewport point: move, press, release.
    async fn click_point(&self, x: f64, y: f64) -> Result<()> {
        for (ty, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            self.cdp()
                .send(
                    "Input.dispatchMouseEvent",
                    json!({"type": ty, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1}),
                    self.s(),
                )
                .await?;
        }
        Ok(())
    }

    pub(super) async fn do_click(&self, bid: i64) -> Result<()> {
        let _lease = crate::pace::acquire().await?;
        let _ = self
            .cdp()
            .send("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": bid}), self.s())
            .await;
        let center = self.center(bid).await;
        match center {
            Some((x, y)) => self.click_point(x, y).await?,
            // no box (e.g. covered/zero-size): fall back to a synthetic click
            None => {
                self.call_on(bid, "function(){this.click()}", json!([])).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn center(&self, bid: i64) -> Option<(f64, f64)> {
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

    pub async fn type_text(&mut self, id: u32, text: &str, submit: bool) -> Result<Option<String>> {
        let bid = self.backend(id)?;
        let mut ev = self.cdp().subscribe();
        let note = self.do_type(id, bid, text, !submit).await?;
        if submit {
            let _lease = crate::pace::acquire().await?;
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
        // Enter may submit a form; plain typing cannot navigate
        self.after_action_grace(&mut ev, if submit { 100 } else { 30 }).await;
        Ok(note)
    }

    /// Press a key or a chord ("Enter", "ArrowDown", "Control+a", "Shift+Tab") on the element with
    /// the focus, or on element `id` after focusing it.
    pub async fn press_key(&mut self, id: Option<u32>, spec: &str) -> Result<()> {
        let lease = crate::pace::acquire().await?;
        let (key, code, vk, text, mods) = parse_key(spec)?;
        let mut ev = self.cdp().subscribe();
        if let Some(id) = id {
            let bid = self.backend(id)?;
            self.cdp()
                .send("DOM.focus", json!({"backendNodeId": bid}), self.s())
                .await
                .map_err(|e| anyhow!("cannot focus element {id}: {e}"))?;
        }
        // editing chords are commands in the browser, not characters
        let command = match (mods & 6 != 0, key.to_ascii_lowercase().as_str()) {
            (true, "a") => Some("selectAll"),
            (true, "c") => Some("copy"),
            (true, "x") => Some("cut"),
            (true, "v") => Some("paste"),
            (true, "z") => Some("undo"),
            (true, "y") => Some("redo"),
            _ => None,
        };
        let typed = if mods & 6 != 0 || mods & 1 != 0 { None } else { text };
        let mut down = json!({"type": if typed.is_some() { "keyDown" } else { "rawKeyDown" }, "key": key, "code": code, "windowsVirtualKeyCode": vk, "modifiers": mods});
        if let Some(t) = &typed {
            down["text"] = json!(t);
        }
        if let Some(c) = command {
            down["commands"] = json!([c]);
        }
        self.cdp().send("Input.dispatchKeyEvent", down, self.s()).await?;
        self.cdp()
            .send("Input.dispatchKeyEvent", json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk, "modifiers": mods}), self.s())
            .await?;
        drop(lease);
        self.after_action(&mut ev).await;
        Ok(())
    }

    /// Put text into a field: text inputs, textareas and rich editors get real text input (so
    /// page scripts see typing); date / time / colour / range pickers get their value set the way
    /// a picker would, since they take no typed text.
    async fn do_type(&self, id: u32, bid: i64, text: &str, watch: bool) -> Result<Option<String>> {
        let lease = crate::pace::acquire().await?;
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
                return Ok(None);
            }
            _ => {}
        }
        self.cdp()
            .send("DOM.focus", json!({"backendNodeId": bid}), self.s())
            .await
            .map_err(|e| anyhow!("cannot focus element {id}: {e}"))?;
        // select existing content (inputs, textareas, editable regions) so the text replaces it
        let selected = self.call_result(bid, include_str!("select_all.js"), json!([{"value":watch}]), false, false).await?;
        let inserted = self.insert_text(text).await;
        drop(lease);
        let Some(handle) = selected["objectId"].as_str() else {
            return inserted.map(|_| None);
        };
        // Search debounce can outlast the normal quiet window. Arm before typing so that
        // synchronous updates count too. Bound the wait even on a throttled background tab.
        let updated = if inserted.is_ok() {
            let args = json!({"promiseObjectId":handle, "returnByValue":true});
            match timeout(Duration::from_millis(750), self.cdp().send("Runtime.awaitPromise", args, self.s())).await {
                Ok(Ok(raw)) => serde_json::from_str::<Value>(raw.get()).is_ok_and(|v| v["result"]["value"] == true),
                _ => false,
            }
        } else { false };
        let _ = self.cdp().send("Runtime.releaseObject", json!({"objectId":handle}), self.s()).await;
        inserted?;
        let status = if updated { "result area changed" } else { "no result update observed; results may still change" };
        Ok(Some(format!("field {id}: {status}")))
    }

    async fn insert_text(&self, text: &str) -> Result<()> {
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
        self.after_action_grace(&mut ev, 50).await; // (a few sites go to another page when an option is chosen)
        Ok(())
    }

    pub(super) async fn do_select(&self, id: u32, bid: i64, value: &str) -> Result<()> {
        let _lease = crate::pace::acquire().await?;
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
    pub(super) async fn do_upload(&self, id: u32, bid: i64, paths: &[String]) -> Result<()> {
        let _lease = crate::pace::acquire().await?;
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
    pub(super) async fn do_toggle(&self, bid: i64, on: bool) -> Result<()> {
        let state = self
            .call_on(
                bid,
                include_str!("checked.js"),
                json!([{"value":true}]),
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
        // Only the final field waits for suggestions, bounding debounce cost per batch.
        for (index, (id, v)) in fields.iter().enumerate() {
            if let Err(e) = self.fill_one(*id, v, index + 1 == fields.len()).await {
                errors.push(format!("{id}: {e}"));
            }
        }
        self.after_action_grace(&mut ev, 40).await; // nothing is submitted
        Ok(errors)
    }

    /// Choose from a custom dropdown the way a user does. `v` is one option, an array of options
    /// (multi-select: each is picked), or a path "A / B / C" (cascader: one level after another).
    /// Options are looked for where they pop up; if the wanted one is not offered and the field
    /// takes typing (searchable dropdown, autocomplete), its text is typed to filter the list.
    pub(super) async fn do_pick(&self, id: u32, bid: i64, v: &Value) -> Result<()> {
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

    pub(super) async fn pick_values(&self, id: u32, bid: i64, values: &[String]) -> Result<()> {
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

    pub(super) async fn pick_value(&self, id: u32, bid: i64, value: &str, may_open: bool) -> Result<()> {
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
            let lease = crate::pace::acquire().await?;
            if self.call_on(bid, TYPE_TARGET_JS, json!([{"value": true}])).await? == Value::Bool(true) {
                self.cdp().send("Input.insertText", json!({"text": value}), self.s()).await?;
                drop(lease);
                settle(self.cdp(), self.s()).await;
                at = self.find_option(bid, value, Duration::from_millis(2500)).await;
            }
        }
        let lease = crate::pace::acquire().await?;
        if lease.is_some() && at.is_some() {
            // Coordinates may have moved while another session held the lease.
            at = self.find_option(bid, value, Duration::ZERO).await;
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
        drop(lease);
        settle(self.cdp(), self.s()).await;
        Ok(())
    }

    /// Where a matching option is on screen, polling up to `wait` for it to show up.
    pub(super) async fn find_option(&self, bid: i64, value: &str, wait: Duration) -> Option<(f64, f64)> {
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

    async fn fill_one(&self, id: u32, v: &Value, watch: bool) -> Result<()> {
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
                    self.do_type(id, bid, &text, watch).await.map(|_| ())
                }
            }
        }
    }

}
