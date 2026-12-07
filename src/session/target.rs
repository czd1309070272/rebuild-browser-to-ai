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

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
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

    /// Nodes matching a CSS selector, as the elements of the page they stand for (document order).
    async fn by_selector(&self, selector: &str) -> Result<Vec<u32>> {
        let root = self.dom("DOM.getDocument", json!({"depth": 0})).await?;
        let root_id = root["root"]["nodeId"].as_i64().context("no document")?;
        let found = self
            .dom("DOM.querySelectorAll", json!({"nodeId": root_id, "selector": selector}))
            .await
            .map_err(|_| anyhow!("`{selector}` is not a valid CSS selector"))?;
        let mut ids: Vec<u32> = Vec::new();
        for n in found["nodeIds"].as_array().into_iter().flatten().filter_map(|n| n.as_i64()) {
            let Ok(d) = self.dom("DOM.describeNode", json!({"nodeId": n})).await else { continue };
            let mut bid = d["node"]["backendNodeId"].as_i64();
            // not itself an element of the page: the interactive one it stands for
            if bid.is_none_or(|b| !self.elements.iter().any(|e| e.backend_node_id == b)) {
                let best = async {
                    let obj = self.dom("DOM.resolveNode", json!({"nodeId": n})).await.ok()?;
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
    /// `{testid | css | text, kind?, nth?}`: `text` is the visible label (an exact match wins over a
    /// partial one), `kind` narrows to button, link, input, toggle, select ...; `nth` (1-based, in
    /// page order) picks one when several match.
    pub async fn resolve_target(&mut self, t: &Value, fresh: bool) -> Result<u32> {
        let get = |k: &str| t[k].as_str().filter(|s| !s.trim().is_empty());
        let (testid, css, text) = (get("testid"), get("css"), get("text"));
        if [testid, css, text].iter().filter(|x| x.is_some()).count() != 1 {
            bail!("target needs exactly one of testid, css or text (optionally kind and nth), e.g. {{\"text\": \"Sign in\", \"kind\": \"button\"}}");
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
            self.by_selector(&format!("[data-testid=\"{q}\"],[data-test-id=\"{q}\"],[data-test=\"{q}\"],[data-cy=\"{q}\"]")).await?
        } else if let Some(sel) = css {
            self.by_selector(sel).await?
        } else {
            let want = norm(text.unwrap());
            let exact: Vec<u32> = self.elements.iter().filter(|e| norm(&e.label) == want).map(|e| e.id).collect();
            if exact.is_empty() {
                self.elements.iter().filter(|e| norm(&e.label).contains(&want)).map(|e| e.id).collect()
            } else {
                exact
            }
        };
        if let Some(k) = get("kind") {
            ids.retain(|id| self.element(*id).is_some_and(|e| kind_ok(k, e.kind)));
        }
        let all: Vec<&Element> = self.elements.iter().collect();
        if ids.is_empty() {
            let hint = if text.is_some() || get("kind").is_some() { format!(" On the page now: {}", listed(&all)) } else { String::new() };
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
