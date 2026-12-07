//! Dev mode `evaluate`: run a script in the page and hand back the value. Only on the developer's
//! own hosts (see `dev::dev_host`): it can read anything the page can, so it is never offered on
//! someone else's site.

use super::*;

/// Longest a script (and the promise it returns) may run. Below the browser command timeout, so a
/// promise that never settles is reported, not mistaken for a frozen page.
pub const EVAL_MAX_MS: u64 = 25_000;

/// Waits for the promise this is called on, but not for ever.
const RACE_JS: &str = r#"function(ms){
  let t;
  return Promise.race([this, new Promise(r=>{t=setTimeout(()=>r(Symbol.for('aib.timeout')),ms)})]).finally(()=>clearTimeout(t));
}"#;

/// Turns whatever the script returned into JSON text: functions, DOM nodes, Maps, Sets, errors
/// and cycles become short descriptions instead of failing the whole call.
const SERIALIZE_JS: &str = r#"function(){
  const H=[], O=[];
  const node=n=>{
    let s='<'+String(n.nodeName||'').toLowerCase();
    if(n.id) s+='#'+n.id;
    if(typeof n.className==='string'&&n.className.trim()) s+='.'+n.className.trim().split(/\s+/).join('.');
    s+='>';
    const t=(n.nodeType===1?(n.innerText||n.textContent||''):(n.nodeValue||'')).replace(/\s+/g,' ').trim();
    return t?s+' "'+(t.length>40?t.slice(0,40)+'…':t)+'"':s;
  };
  const rep=function(k,v){
    if(typeof v==='function') return '[Function '+(v.name||'anonymous')+']';
    if(typeof v==='bigint') return v+'n';
    if(typeof v==='symbol') return String(v);
    if(typeof v==='number'&&!isFinite(v)) return String(v);
    if(!v||typeof v!=='object') return v;
    while(H.length&&H[H.length-1]!==this){H.pop();O.pop();}
    if(O.includes(v)) return '[Circular]';
    if(typeof Node!=='undefined'&&v instanceof Node) return node(v);
    if(v===window) return '[Window]';
    let out=v;
    if(v instanceof Error) out={error:v.name,message:v.message};
    else if(v instanceof Map) out={'[Map]':Array.from(v.entries())};
    else if(v instanceof Set) out={'[Set]':Array.from(v.values())};
    H.push(out); O.push(v);
    return out;
  };
  try{ const s=JSON.stringify(this,rep); return s===undefined?'undefined':s; }
  catch(e){ return '[could not be serialized: '+(e&&e.message||e)+']'; }
}"#;

/// What a script that threw said: the error and where, short.
fn thrown(d: &Value) -> String {
    let desc = d["exception"]["description"].as_str().or_else(|| d["exception"]["value"].as_str()).unwrap_or_else(|| d["text"].as_str().unwrap_or("error"));
    // the first lines of a stack are enough; the rest is internals
    let mut lines: Vec<&str> = desc.lines().take(4).collect();
    if lines.is_empty() {
        lines.push("error");
    }
    // a stack already says where ("at <anonymous>:1:6"); the position of the exception itself is
    // the fallback (and is one line off in repl mode, so not used next to a stack)
    let at = match (d["lineNumber"].as_i64(), d["columnNumber"].as_i64()) {
        (Some(l), Some(c)) if !desc.contains("\n    at ") => format!(" (line {}, column {})", l + 1, c + 1),
        _ => String::new(),
    };
    format!("{}{at}", lines.join("\n"))
}

impl Session {
    /// Page address as the browser has it right now (the page may have moved on by itself).
    async fn live_url(&self) -> String {
        self.current_url().await.unwrap_or_default()
    }

    /// Run `expr` in the page (top-level `await` works, a returned promise is awaited) and return
    /// its value as text: strings as they are, everything else as JSON.
    pub async fn dev_evaluate(&self, expr: &str, timeout_ms: u64, cap: usize) -> Result<String> {
        let url = self.live_url().await;
        if !own_page(&url) {
            let host = crate::dev::url_host(&url);
            bail!(
                "evaluate runs code inside the page, so it works only on your own hosts (localhost, loopback, *.localhost, *.test, \
private network addresses, and hosts listed in AIB_DEV_HOSTS). This page is {}",
                if url.starts_with("http") && !host.is_empty() { host.to_string() } else { format!("not a web page of yours ({})", if url.is_empty() { "no page" } else { "about:blank or a local file" }) }
            );
        }
        let timeout_ms = timeout_ms.clamp(100, EVAL_MAX_MS);
        let group = "aib-eval";
        let out = self.run_eval(expr, timeout_ms, group).await;
        let _ = self.cdp().send("Runtime.releaseObjectGroup", json!({"objectGroup": group}), self.s()).await;
        let text = out?;
        Ok(if text.chars().count() > cap {
            format!("{}… ({} chars in all; the rest was cut: return less, or raise max_chars)", text.chars().take(cap).collect::<String>(), text.chars().count())
        } else {
            text
        })
    }

    pub(super) async fn call_json(&self, method: &str, params: Value) -> Result<Value> {
        let r = self.cdp().send(method, params, self.s()).await?;
        Ok(serde_json::from_str(r.get())?)
    }

    async fn run_eval(&self, expr: &str, timeout_ms: u64, group: &str) -> Result<String> {
        // (a script with top-level `await` on a promise that never settles keeps this call open: give
        // up here, well before the browser-command timeout that would mark the page as frozen)
        let started = Instant::now();
        let sent = tokio::time::timeout(
            Duration::from_millis(timeout_ms + 1500),
            self.call_json(
                "Runtime.evaluate",
                json!({"expression": expr, "replMode": true, "userGesture": true, "timeout": timeout_ms,
                       "awaitPromise": false, "returnByValue": false, "objectGroup": group}),
            ),
        )
        .await
        .map_err(|_| anyhow!("the script was still running, or waiting on a promise that did not settle, after {timeout_ms} ms (the page is fine; the script was not stopped)"))?;
        let ev = match sent {
            Ok(v) => v,
            // the browser ends a script that runs past `timeout` with an "Internal error"
            Err(e) if e.to_string().contains("Internal error") && started.elapsed() >= Duration::from_millis(timeout_ms.saturating_sub(150)) => {
                bail!("the script ran for {timeout_ms} ms without finishing and was stopped (an endless loop?)")
            }
            Err(e) => return Err(e),
        };
        if ev.get("exceptionDetails").is_some() {
            bail!("the script threw: {}", thrown(&ev["exceptionDetails"]));
        }
        let mut res = ev["result"].clone();
        if res["subtype"] == "promise" {
            let r = self
                .call_json(
                    "Runtime.callFunctionOn",
                    json!({"objectId": res["objectId"], "functionDeclaration": RACE_JS, "arguments": [{"value": timeout_ms}],
                           "awaitPromise": true, "returnByValue": false, "userGesture": true, "objectGroup": group}),
                )
                .await?;
            if r.get("exceptionDetails").is_some() {
                bail!("the promise the script returned was rejected: {}", thrown(&r["exceptionDetails"]));
            }
            res = r["result"].clone();
            if res["type"] == "symbol" && res["description"] == "Symbol(aib.timeout)" {
                bail!("the promise the script returned was still pending after {timeout_ms} ms");
            }
        }
        if let Some(u) = res["unserializableValue"].as_str() {
            return Ok(u.to_string());
        }
        match res["type"].as_str().unwrap_or("undefined") {
            "undefined" => Ok("undefined".into()),
            "string" => Ok(res["value"].as_str().unwrap_or("").to_string()),
            "symbol" => Ok(res["description"].as_str().unwrap_or("Symbol()").to_string()),
            _ if res.get("objectId").is_none() => Ok(res["value"].to_string()), // numbers, booleans, null
            _ => {
                let r = self
                    .call_json(
                        "Runtime.callFunctionOn",
                        json!({"objectId": res["objectId"], "functionDeclaration": SERIALIZE_JS, "returnByValue": true, "objectGroup": group}),
                    )
                    .await?;
                if r.get("exceptionDetails").is_some() {
                    bail!("the value could not be read: {}", thrown(&r["exceptionDetails"]));
                }
                Ok(r["result"]["value"].as_str().unwrap_or("undefined").to_string())
            }
        }
    }
}

/// An http(s) page on one of the developer's own hosts. (A `data:` URL that merely contains
/// "//localhost" does not count.)
pub fn own_page(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    (u.starts_with("http://") || u.starts_with("https://")) && crate::dev::dev_host(crate::dev::url_host(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_own_web_pages_count() {
        assert!(own_page("http://127.0.0.1:8765/x.html"));
        assert!(own_page("https://192.168.31.146:13031/"));
        assert!(own_page("http://app.localhost/"));
        assert!(!own_page("https://example.com/"));
        assert!(!own_page("about:blank"));
        assert!(!own_page("data:text/html,<p>//localhost</p>"));
        assert!(!own_page("file:///C:/x.html"));
        assert!(!own_page(""));
        assert!(!own_page("https://example.com/?//localhost"));
        assert!(!own_page("https://localhost.example.com/"));
    }

    #[test]
    fn a_thrown_error_is_short_and_placed() {
        let d = json!({"exception": {"description": "ReferenceError: x is not defined\n    at <anonymous>:1:1\n    at a\n    at b\n    at c"}, "lineNumber": 0, "columnNumber": 4});
        let t = thrown(&d);
        assert!(t.starts_with("ReferenceError: x is not defined"));
        assert!(t.contains("<anonymous>:1:1") && !t.contains("column"));
        assert_eq!(t.lines().count(), 4);
        // no stack: the position is all there is
        let d = json!({"exception": {"description": "SyntaxError: Unexpected token"}, "lineNumber": 0, "columnNumber": 4});
        assert!(thrown(&d).ends_with("(line 1, column 5)"));
    }
}
