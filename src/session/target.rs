//! Finding an element by what it is (a test id, a selector, its visible text) instead of by the
//! number of the last reply, which changes after every action. Used by dev mode's `target`.

use super::*;

/// Run on a node a selector matched: the interactive element it stands for. The node itself if it
/// is one, else the first one inside it, else the one it sits in (a `span` inside a button).
const BEST_JS: &str = r#"function(){
  const sel='a,button,input,select,textarea,summary,[role=button],[role=link],[role=checkbox],[role=switch],[role=radio],[role=combobox],[role=tab],[role=menuitem],[role=option],[contenteditable=""],[contenteditable=true],[onclick]';
  if(this.matches(sel)) return this;
  return this.querySelector(sel)||this.closest(sel);
}"#;

/// What counts as something a person can act on.
const INTERACTIVE: &str = "a,button,input,select,textarea,summary,[role=button],[role=link],[role=checkbox],[role=switch],[role=radio],[role=combobox],[role=tab],[role=menuitem],[role=option],[contenteditable=\"\"],[contenteditable=true],[onclick]";

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// CSS selector for an ARIA role, including the elements that have it without saying so
/// (`button` for `<button>` and `<input type=submit>`, `textbox` for text fields ...).
pub fn role_selector(role: &str) -> String {
    match role.to_ascii_lowercase().as_str() {
        "button" => "button,[role=button],input[type=button],input[type=submit],input[type=reset]".into(),
        "link" => "a[href],[role=link]".into(),
        "textbox" => "input:not([type]),input[type=text],input[type=email],input[type=search],input[type=tel],input[type=url],input[type=password],input[type=number],textarea,[role=textbox]".into(),
        "searchbox" => "input[type=search],[role=searchbox]".into(),
        "checkbox" => "input[type=checkbox],[role=checkbox]".into(),
        "radio" => "input[type=radio],[role=radio]".into(),
        "combobox" => "select,[role=combobox]".into(),
        other => format!("[role={other}]"),
    }
}

/// A role is a plain word: nothing here may become part of a selector by accident.
pub fn valid_role(role: &str) -> bool {
    !role.is_empty() && role.len() <= 32 && role.chars().all(|c| c.is_ascii_alphabetic() || c == '-')
}

/// CSS selector for a `kind` of element (as the page text names them), when it has a clear one.
pub fn kind_selector(kind: &str) -> Option<String> {
    Some(match kind.to_ascii_lowercase().as_str() {
        "button" => role_selector("button"),
        "link" => role_selector("link"),
        "input" => role_selector("textbox"),
        "toggle" => format!("{},{},{}", role_selector("checkbox"), role_selector("radio"), role_selector("switch")),
        "select" => role_selector("combobox"),
        _ => return None,
    })
}

/// A few elements of the page as `[id kind: label]`, to say what could have been meant.
fn listed(els: &[&Element]) -> String {
    let mut out: Vec<String> = els.iter().take(8).map(|e| format!("[{} {}: {}]", e.id, e.kind, e.label)).collect();
    if els.len() > 8 {
        out.push(format!("(+{} more)", els.len() - 8));
    }
    out.join(" ")
}

fn kind_ok(want: &str, kind: &str) -> bool {
    let w = want.to_lowercase();
    w == kind || (w == "button" && kind == "click") || (w == "link" && kind == "click")
}

impl Session {
    async fn dom(&self, method: &str, params: Value) -> Result<Value> {
        let r = self.cdp().send(method, params, self.s()).await?;
        Ok(serde_json::from_str(r.get())?)
    }

    /// The elements that match `selector` inside open shadow roots (backend node ids), optionally
    /// only those inside a match of `within` (a host's light-DOM parents count too).
    async fn in_shadow_roots(&self, selector: &str, within: Option<&str>) -> Vec<i64> {
        const JS: &str = "((sel,within)=>{const out=[],seen=new Set(),roots=[];\
const find=r=>{for(const e of r.querySelectorAll('*')){if(e.shadowRoot){roots.push(e.shadowRoot);find(e.shadowRoot)}}};find(document);\
const inScope=e=>{if(!within)return true;for(let n=e;n;n=n.parentNode||n.host){if(n.nodeType===1&&n.matches(within))return true}return false};\
for(const r of roots){let l;try{l=r.querySelectorAll(sel)}catch(e){continue}for(const e of l){if(!seen.has(e)&&inScope(e)){seen.add(e);out.push(e)}}}return out})";
        let expr = format!("{JS}({},{})", json!(selector), json!(within));
        let Ok(r) = self.dom("Runtime.evaluate", json!({"expression": expr, "returnByValue": false})).await else { return vec![] };
        let Some(arr) = r["result"]["objectId"].as_str() else { return vec![] };
        let Ok(props) = self.dom("Runtime.getProperties", json!({"objectId": arr, "ownProperties": true})).await else { return vec![] };
        let mut out = Vec::new();
        for p in props["result"].as_array().into_iter().flatten() {
            let (Some(name), Some(oid)) = (p["name"].as_str(), p["value"]["objectId"].as_str()) else { continue };
            if name.parse::<usize>().is_err() {
                continue;
            }
            if let Ok(d) = self.dom("DOM.describeNode", json!({"objectId": oid})).await {
                if let Some(b) = d["node"]["backendNodeId"].as_i64() {
                    out.push(b);
                }
            }
        }
        out
    }

    /// Nodes matching a CSS selector, as the elements of the page they stand for (document order).
    /// With `within`, only those inside an element that matches that selector.
    async fn by_selector(&self, selector: &str, within: Option<&str>) -> Result<Vec<u32>> {
        let root = self.dom("DOM.getDocument", json!({"depth": 0})).await?;
        let root_id = root["root"]["nodeId"].as_i64().context("no document")?;
        let mut nodes: Vec<i64> = Vec::new();
        let scopes: Vec<i64> = match within {
            None => vec![root_id],
            Some(w) => {
                let found = self
                    .dom("DOM.querySelectorAll", json!({"nodeId": root_id, "selector": w}))
                    .await
                    .map_err(|_| anyhow!("within `{w}` is not a valid CSS selector"))?;
                let s: Vec<i64> = found["nodeIds"].as_array().into_iter().flatten().filter_map(|n| n.as_i64()).collect();
                if s.is_empty() {
                    bail!("nothing on the page matches within `{w}`");
                }
                s
            }
        };
        for scope in scopes {
            let found = self
                .dom("DOM.querySelectorAll", json!({"nodeId": scope, "selector": selector}))
                .await
                .map_err(|_| anyhow!("`{selector}` is not a valid CSS selector"))?;
            for n in found["nodeIds"].as_array().into_iter().flatten().filter_map(|n| n.as_i64()) {
                if !nodes.contains(&n) {
                    nodes.push(n);
                }
            }
        }
        let mut ids: Vec<u32> = Vec::new();
        // elements inside open shadow roots (component libraries) are not reached by a plain query
        let mut cands: Vec<Value> = nodes.iter().map(|n| json!({"nodeId": n})).collect();
        for b in self.in_shadow_roots(selector, within).await {
            cands.push(json!({"backendNodeId": b}));
        }
        for n in cands {
            let Ok(d) = self.dom("DOM.describeNode", n.clone()).await else { continue };
            let mut bid = d["node"]["backendNodeId"].as_i64();
            // not itself an element of the page: the interactive one it stands for
            if bid.is_none_or(|b| !self.elements.iter().any(|e| e.backend_node_id == b)) {
                let best = async {
                    let obj = self.dom("DOM.resolveNode", n.clone()).await.ok()?;
                    let oid = obj["object"]["objectId"].as_str()?.to_string();
                    let r = self
                        .dom("Runtime.callFunctionOn", json!({"objectId": oid, "functionDeclaration": BEST_JS}))
                        .await
                        .ok()?;
                    let best = r["result"]["objectId"].as_str()?.to_string();
                    let d = self.dom("DOM.describeNode", json!({"objectId": best})).await.ok()?;
                    d["node"]["backendNodeId"].as_i64()
                };
                bid = best.await;
            }
            if let Some(e) = bid.and_then(|b| self.elements.iter().find(|e| e.backend_node_id == b)) {
                if !ids.contains(&e.id) {
                    ids.push(e.id);
                }
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    /// The element a `target` stands for, as its id in the page as it is right now. `target` is
    /// `{testid | css | text and/or role, kind?, nth?, within?}`: `text` is the visible label (an
    /// exact match wins over a partial one), `role` an ARIA role (button, link, textbox, checkbox,
    /// tab ...; with `text` it is the role and name), `kind` narrows to button, link, input, toggle,
    /// select ...; `nth` (1-based, in page order) picks one when several match; `within` is a CSS
    /// selector: only elements inside a match of it count.
    pub async fn resolve_target(&mut self, t: &Value, fresh: bool) -> Result<u32> {
        let get = |k: &str| t[k].as_str().filter(|s| !s.trim().is_empty());
        let (testid, css, text, role, within) = (get("testid"), get("css"), get("text"), get("role"), get("within"));
        let ways = testid.is_some() as usize + css.is_some() as usize + (text.is_some() || role.is_some()) as usize;
        if ways != 1 {
            bail!("target needs one of testid, css, or text and/or role (optionally kind, nth and within), e.g. {{\"text\": \"Sign in\", \"role\": \"button\"}}");
        }
        if let Some(r) = role {
            if !valid_role(r) {
                bail!("role must be a plain ARIA role like button, link, textbox, checkbox or tab, got {r:?}");
            }
        }
        // look at the page as it is now: ids and elements of an earlier reply may be gone (a
        // `fill` with several targets looks once, so its ids all belong to the same page)
        if fresh {
            self.wait_idle().await;
            self.snapshot().await?;
        }
        let what = t.to_string();
        let mut ids: Vec<u32> = if let Some(id) = testid {
            let q = id.replace('\\', "\\\\").replace('"', "\\\"");
            self.by_selector(&format!("[data-testid=\"{q}\"],[data-test-id=\"{q}\"],[data-test=\"{q}\"],[data-cy=\"{q}\"]"), within).await?
        } else if let Some(sel) = css {
            self.by_selector(sel, within).await?
        } else {
            let pool: Vec<u32> = if let Some(r) = role {
                self.by_selector(&role_selector(r), within).await?
            } else if within.is_some() {
                self.by_selector(INTERACTIVE, within).await?
            } else {
                self.elements.iter().map(|e| e.id).collect()
            };
            match text {
                None => pool,
                Some(w) => {
                    let want = norm(w);
                    let label = |id: &u32| self.element(*id).map(|e| norm(&e.label)).unwrap_or_default();
                    let exact: Vec<u32> = pool.iter().filter(|id| label(id) == want).copied().collect();
                    if exact.is_empty() {
                        pool.iter().filter(|id| label(id).contains(&want)).copied().collect()
                    } else {
                        exact
                    }
                }
            }
        };
        if let Some(k) = get("kind") {
            ids.retain(|id| self.element(*id).is_some_and(|e| kind_ok(k, e.kind)));
        }
        let all: Vec<&Element> = self.elements.iter().collect();
        if ids.is_empty() {
            let hint = if text.is_some() || role.is_some() || get("kind").is_some() { format!(" On the page now: {}", listed(&all)) } else { String::new() };
            bail!("no element matches target {what}.{hint}");
        }
        let pick = match t["nth"].as_u64() {
            Some(n) if n >= 1 && (n as usize) <= ids.len() => ids[n as usize - 1],
            Some(n) => bail!("target {what} has only {} match{}, so nth={n} is out of range", ids.len(), if ids.len() == 1 { "" } else { "es" }),
            None if ids.len() == 1 => ids[0],
            None => {
                let cands: Vec<&Element> = ids.iter().filter_map(|id| self.element(*id)).collect();
                bail!("target {what} matches {} elements: {}. Add nth (1-{}) or kind to pick one.", ids.len(), listed(&cands), ids.len());
            }
        };
        Ok(pick)
    }
}
