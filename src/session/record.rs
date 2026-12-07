//! Dev mode: a background task that listens to the browser's events and keeps what happened in the
//! page (console messages, uncaught errors, network requests) in memory, so replies and the
//! `console` / `network` tools can say what an action broke.

use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const CONSOLE_MAX: usize = 500;
const NET_MAX: usize = 1000;
const TEXT_MAX: usize = 400;
const HEADER_MAX: usize = 40;
/// How many saved response bodies are kept, and how much of one (in characters).
const BODIES_MAX: usize = 60;
const BODY_KEEP: usize = 32_000;
/// Only requests that carry application data are saved; scripts, styles and images are not.
const BODY_KINDS: &[&str] = &["Fetch", "XHR", "Document"];

#[derive(Clone, Debug)]
pub struct Console {
    pub seq: u64,
    pub sid: Option<String>,
    /// error, warning, log, info, debug, or "exception" for an uncaught error
    pub level: String,
    pub text: String,
    /// "file.js:12:5" when the browser said where
    pub at: String,
}

#[derive(Clone, Debug, Default)]
pub struct Req {
    pub seq: u64,
    pub sid: Option<String>,
    pub id: String,
    pub method: String,
    pub url: String,
    pub kind: String,
    pub status: Option<u16>,
    pub mime: String,
    pub error: Option<String>,
    pub canceled: bool,
    pub bytes: Option<u64>,
    pub ms: Option<u64>,
    pub started: f64,
    pub req_headers: Vec<(String, String)>,
    pub res_headers: Vec<(String, String)>,
}

impl Req {
    /// Did this request fail: an HTTP error, or the connection itself broke (not a cancel).
    pub fn failed(&self) -> bool {
        self.status.is_some_and(|s| s >= 400) || (self.error.is_some() && !self.canceled)
    }
}

#[derive(Default)]
pub struct Log {
    seq: u64,
    pub console: VecDeque<Console>,
    pub net: VecDeque<Req>,
    /// Response bodies of the developer's own API calls and pages, saved when each request
    /// finished: the browser throws them away on the next navigation. Newest last.
    bodies: VecDeque<(Option<String>, String, String)>,
}

pub type Shared = Arc<Mutex<Log>>;

impl Log {
    pub fn seq(&self) -> u64 {
        self.seq
    }

    fn next(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn push_console(&mut self, sid: Option<String>, level: &str, text: String, at: String) {
        let seq = self.next();
        self.console.push_back(Console { seq, sid, level: level.into(), text, at });
        while self.console.len() > CONSOLE_MAX {
            self.console.pop_front();
        }
    }

    fn req_mut(&mut self, sid: &Option<String>, id: &str) -> Option<&mut Req> {
        self.net.iter_mut().rev().find(|r| r.id == id && &r.sid == sid)
    }

    fn keep_body(&mut self, sid: Option<String>, id: String, text: String) {
        self.bodies.retain(|(s, i, _)| !(s == &sid && i == &id));
        self.bodies.push_back((sid, id, text));
        while self.bodies.len() > BODIES_MAX {
            self.bodies.pop_front();
        }
    }

    fn event(&mut self, method: &str, sid: Option<String>, v: &Value) {
        match method {
            "Runtime.consoleAPICalled" => {
                let level = match v["type"].as_str().unwrap_or("log") {
                    "warning" => "warning",
                    "error" | "assert" => "error",
                    "info" => "info",
                    "debug" | "trace" => "debug",
                    _ => "log",
                };
                let text = v["args"].as_array().into_iter().flatten().map(arg_text).collect::<Vec<_>>().join(" ");
                let at = frame(&v["stackTrace"]["callFrames"][0]);
                self.push_console(sid, level, cut(&text, TEXT_MAX), at);
            }
            "Runtime.exceptionThrown" => {
                let d = &v["exceptionDetails"];
                let desc = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or("uncaught error");
                // the message and the first stack lines are what a developer needs
                let text: Vec<&str> = desc.lines().take(3).collect();
                let at = if d["url"].is_string() {
                    format!("{}:{}:{}", short_file(d["url"].as_str().unwrap_or("")), d["lineNumber"].as_i64().unwrap_or(0) + 1, d["columnNumber"].as_i64().unwrap_or(0) + 1)
                } else {
                    frame(&d["stackTrace"]["callFrames"][0])
                };
                self.push_console(sid, "exception", cut(&text.join(" | "), TEXT_MAX), at);
            }
            // resource failures are reported by the network log; everything else the browser itself
            // complains about (CSP, deprecations, mixed content) is useful here
            "Log.entryAdded" => {
                let e = &v["entry"];
                if e["source"].as_str() == Some("network") {
                    return;
                }
                let level = match e["level"].as_str().unwrap_or("info") {
                    "error" => "error",
                    "warning" => "warning",
                    _ => return,
                };
                let at = match e["url"].as_str() {
                    Some(u) => format!("{}:{}", short_file(u), e["lineNumber"].as_i64().unwrap_or(0) + 1),
                    None => String::new(),
                };
                self.push_console(sid, level, cut(e["text"].as_str().unwrap_or(""), TEXT_MAX), at);
            }
            "Network.requestWillBeSent" => {
                let id = v["requestId"].as_str().unwrap_or("").to_string();
                let url = v["request"]["url"].as_str().unwrap_or("").to_string();
                let method = v["request"]["method"].as_str().unwrap_or("GET").to_string();
                let headers = headers(&v["request"]["headers"]);
                if let Some(r) = self.req_mut(&sid, &id) {
                    // a redirect reuses the id: the request now goes to the new address
                    r.url = url;
                    r.method = method;
                    r.req_headers = headers;
                    return;
                }
                let seq = self.next();
                self.net.push_back(Req {
                    seq,
                    sid,
                    id,
                    method,
                    url,
                    kind: v["type"].as_str().unwrap_or("").to_string(),
                    started: v["timestamp"].as_f64().unwrap_or(0.0),
                    req_headers: headers,
                    ..Default::default()
                });
                while self.net.len() > NET_MAX {
                    self.net.pop_front();
                }
            }
            "Network.responseReceived" => {
                let id = v["requestId"].as_str().unwrap_or("").to_string();
                let r = &v["response"];
                if let Some(q) = self.req_mut(&sid, &id) {
                    q.status = r["status"].as_f64().map(|s| s as u16);
                    q.mime = r["mimeType"].as_str().unwrap_or("").to_string();
                    q.res_headers = headers(&r["headers"]);
                }
            }
            "Network.loadingFinished" => {
                let id = v["requestId"].as_str().unwrap_or("").to_string();
                let ts = v["timestamp"].as_f64().unwrap_or(0.0);
                if let Some(q) = self.req_mut(&sid, &id) {
                    q.bytes = v["encodedDataLength"].as_f64().map(|b| b as u64);
                    q.ms = Some(((ts - q.started).max(0.0) * 1000.0) as u64);
                }
            }
            "Network.loadingFailed" => {
                let id = v["requestId"].as_str().unwrap_or("").to_string();
                let ts = v["timestamp"].as_f64().unwrap_or(0.0);
                if let Some(q) = self.req_mut(&sid, &id) {
                    // "inspector" = blocked through the protocol, i.e. by aib itself (fonts and
                    // images it skips to be fast): not something the page got wrong
                    let own = v["blockedReason"].as_str() == Some("inspector");
                    let why = if own { Some("skipped by aib".to_string()) } else { v["blockedReason"].as_str().map(|b| format!("blocked: {b}")).or_else(|| v["errorText"].as_str().map(str::to_string)) };
                    q.error = Some(why.unwrap_or_else(|| "failed".into()));
                    q.canceled = own || v["canceled"].as_bool().unwrap_or(false);
                    q.ms = Some(((ts - q.started).max(0.0) * 1000.0) as u64);
                }
            }
            _ => {}
        }
    }
}

/// Start listening on `cdp`; the log lives as long as the connection.
pub fn spawn(cdp: &Cdp) -> Shared {
    let log: Shared = Arc::default();
    let cdp = cdp.clone();
    let mut rx = cdp.subscribe();
    let shared = log.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(e) => {
                    if !matches!(
                        e.method.as_str(),
                        "Runtime.consoleAPICalled"
                            | "Runtime.exceptionThrown"
                            | "Log.entryAdded"
                            | "Network.requestWillBeSent"
                            | "Network.responseReceived"
                            | "Network.loadingFinished"
                            | "Network.loadingFailed"
                    ) {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(e.params.get()) {
                        let wanted = {
                            let mut g = shared.lock().unwrap();
                            g.event(&e.method, e.session_id.clone(), &v);
                            // a finished call to one of the developer's own hosts: save its body now
                            if e.method == "Network.loadingFinished" {
                                let id = v["requestId"].as_str().unwrap_or("");
                                g.net.iter().rev().find(|r| r.id == id && r.sid == e.session_id).filter(|r| {
                                    BODY_KINDS.contains(&r.kind.as_str()) && r.bytes.is_some_and(|b| b <= 1_000_000) && crate::dev::dev_host(crate::dev::url_host(&r.url))
                                }).map(|r| (r.id.clone(), r.sid.clone()))
                            } else {
                                None
                            }
                        };
                        if let Some((id, sid)) = wanted {
                            let (cdp, shared) = (cdp.clone(), shared.clone());
                            tokio::spawn(async move {
                                let Ok(res) = cdp.send("Network.getResponseBody", json!({"requestId": id}), sid.as_deref()).await else { return };
                                let Ok(v) = serde_json::from_str::<Value>(res.get()) else { return };
                                let text = if v["base64Encoded"].as_bool() == Some(true) {
                                    format!("(binary, {} bytes)", v["body"].as_str().map_or(0, |b| b.len() * 3 / 4))
                                } else {
                                    v["body"].as_str().unwrap_or("").chars().take(BODY_KEEP).collect()
                                };
                                shared.lock().unwrap().keep_body(sid, id, text);
                            });
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
    log
}

impl Session {
    /// Newest entry number so far (0 when nothing is recorded or dev mode is off).
    pub fn dev_seq(&self) -> u64 {
        self.log.as_ref().map_or(0, |l| l.lock().unwrap().seq())
    }

    /// Console entries of the current tab newer than `since`.
    pub fn dev_console(&self, since: u64) -> Vec<Console> {
        let Some(l) = &self.log else { return Vec::new() };
        l.lock().unwrap().console.iter().filter(|c| c.seq > since && c.sid.as_deref() == Some(self.sid.as_str())).cloned().collect()
    }

    /// Requests of the current tab newer than `since`.
    pub fn dev_net(&self, since: u64) -> Vec<Req> {
        let Some(l) = &self.log else { return Vec::new() };
        l.lock().unwrap().net.iter().filter(|r| r.seq > since && r.sid.as_deref() == Some(self.sid.as_str())).cloned().collect()
    }

    /// Requests of the current tab that have not finished (long-lived EventSource / WebSocket
    /// connections are not counted: they are open by design), as "METHOD url".
    pub fn dev_pending(&self) -> Vec<String> {
        let Some(l) = &self.log else { return Vec::new() };
        l.lock()
            .unwrap()
            .net
            .iter()
            .filter(|r| r.ms.is_none() && r.sid.as_deref() == Some(self.sid.as_str()) && !matches!(r.kind.as_str(), "EventSource" | "WebSocket"))
            .map(|r| format!("{} {}", r.method, r.url))
            .collect()
    }

    /// Host of the page being looked at.
    pub fn dev_page_host(&self) -> String {
        self.last.as_ref().map(|p| crate::dev::url_host(&p.url).to_string()).unwrap_or_default()
    }

    /// The body of a finished request, as text (capped), when the browser still has it.
    pub async fn dev_body(&self, r: &Req, cap: usize) -> Result<String> {
        // saved when the request finished, so it is still here after the page has navigated away
        let saved = self.log.as_ref().and_then(|l| l.lock().unwrap().bodies.iter().rev().find(|(s, i, _)| s == &r.sid && i == &r.id).map(|(_, _, t)| t.clone()));
        let body = match saved {
            Some(t) => t,
            None => {
                let res = self.cdp().send("Network.getResponseBody", json!({"requestId": r.id}), r.sid.as_deref()).await?;
                let v: Value = serde_json::from_str(res.get())?;
                if v["base64Encoded"].as_bool() == Some(true) {
                    return Ok(format!("(binary, {} bytes)", v["body"].as_str().map_or(0, |b| b.len() * 3 / 4)));
                }
                v["body"].as_str().unwrap_or("").to_string()
            }
        };
        Ok(if body.chars().count() > cap { format!("{}… ({} chars in all)", body.chars().take(cap).collect::<String>(), body.chars().count()) } else { body })
    }
}

fn cut(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        let mut t: String = s.chars().take(max).collect();
        t.push('…');
        t
    }
}

fn short_file(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().filter(|f| !f.is_empty()).unwrap_or(path).to_string()
}

fn frame(f: &Value) -> String {
    match f["url"].as_str() {
        Some(u) if !u.is_empty() => format!("{}:{}:{}", short_file(u), f["lineNumber"].as_i64().unwrap_or(0) + 1, f["columnNumber"].as_i64().unwrap_or(0) + 1),
        _ => String::new(),
    }
}

/// One console argument as text: strings and numbers as they are, anything else by its description.
fn arg_text(a: &Value) -> String {
    if let Some(v) = a.get("value") {
        return match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
    }
    let d = a["description"].as_str().or(a["unserializableValue"].as_str()).unwrap_or_else(|| a["type"].as_str().unwrap_or("?"));
    // an Error prints its message and stack: keep the first line
    d.lines().next().unwrap_or(d).to_string()
}

fn headers(h: &Value) -> Vec<(String, String)> {
    h.as_object()
        .into_iter()
        .flatten()
        .take(HEADER_MAX)
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn console_and_exception() {
        let mut l = Log::default();
        l.event(
            "Runtime.consoleAPICalled",
            Some("s".into()),
            &json!({"type": "error", "args": [{"type": "string", "value": "boom"}, {"type": "number", "value": 3}],
                    "stackTrace": {"callFrames": [{"url": "http://h/a/app.js", "lineNumber": 11, "columnNumber": 4}]}}),
        );
        l.event(
            "Runtime.exceptionThrown",
            Some("s".into()),
            &json!({"exceptionDetails": {"text": "Uncaught", "url": "http://h/b.js", "lineNumber": 0, "columnNumber": 2,
                    "exception": {"description": "TypeError: x is undefined\n    at f (b.js:1:3)"}}}),
        );
        assert_eq!(l.console[0].text, "boom 3");
        assert_eq!(l.console[0].at, "app.js:12:5");
        assert_eq!(l.console[1].level, "exception");
        assert!(l.console[1].text.starts_with("TypeError: x is undefined"));
        assert_eq!(l.console[1].at, "b.js:1:3");
    }

    #[test]
    fn request_lifecycle() {
        let mut l = Log::default();
        let s = Some("s".to_string());
        l.event("Network.requestWillBeSent", s.clone(), &json!({"requestId": "1", "type": "Fetch", "timestamp": 10.0, "request": {"url": "http://h/api", "method": "POST", "headers": {"A": "b"}}}));
        l.event("Network.responseReceived", s.clone(), &json!({"requestId": "1", "response": {"status": 500, "mimeType": "application/json", "headers": {}}}));
        l.event("Network.loadingFinished", s.clone(), &json!({"requestId": "1", "timestamp": 10.25, "encodedDataLength": 42.0}));
        let r = &l.net[0];
        assert!(r.failed());
        assert_eq!((r.status, r.ms, r.bytes), (Some(500), Some(250), Some(42)));
        l.event("Network.requestWillBeSent", s.clone(), &json!({"requestId": "2", "timestamp": 11.0, "request": {"url": "http://h/x", "method": "GET"}}));
        l.event("Network.loadingFailed", s.clone(), &json!({"requestId": "2", "timestamp": 11.1, "errorText": "net::ERR_ABORTED", "canceled": true}));
        assert!(!l.net[1].failed(), "a cancel is not a failure");
        l.event("Network.requestWillBeSent", s.clone(), &json!({"requestId": "3", "timestamp": 12.0, "request": {"url": "http://x/f.woff2", "method": "GET"}, "type": "Font"}));
        l.event("Network.loadingFailed", s.clone(), &json!({"requestId": "3", "timestamp": 12.0, "errorText": "net::ERR_BLOCKED_BY_CLIENT", "blockedReason": "inspector"}));
        assert!(!l.net[2].failed(), "what aib itself skips is not a failure");
    }
}
