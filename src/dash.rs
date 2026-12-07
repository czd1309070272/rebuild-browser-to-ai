//! Local watch page: every tool call the AI makes, before/after screenshots with the target element
//! boxed, and the exact text the AI received. Loopback only; screenshots are taken only while
//! someone has the page open, so an unwatched aib pays nothing.

use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const PAGE: &str = include_str!("dash.html");
const KEEP_EVENTS: usize = 200;
const KEEP_IMAGES: usize = 30; // events that keep their screenshots
const WATCH_WINDOW: Duration = Duration::from_secs(10);

pub struct Event {
    pub seq: u64,
    pub at_ms: u128,
    pub tool: String,
    pub args: String,
    pub ms: u128,
    pub ok: bool,
    pub text: String,
    pub target: Option<[f64; 4]>, // x, y, w, h in CSS px (viewport coords)
    pub vw: f64,                  // CSS viewport width the screenshots were taken at
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

pub struct Dash {
    started: Instant,
    last_view: Option<Instant>,
    next_seq: u64,
    events: VecDeque<Event>,
    pub url: String,
    pub title: String,
    pub headed: bool,
    pub port: u16,
}

pub type Shared = Arc<Mutex<Dash>>;

impl Dash {
    /// Someone looked at the page recently: worth spending time on screenshots.
    pub fn watching(&self) -> bool {
        self.last_view.is_some_and(|t| t.elapsed() < WATCH_WINDOW)
    }

    pub fn push(&mut self, tool: &str, args: &Value, ms: u128, ok: bool, text: String) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        let mut a = args.to_string();
        if a.chars().count() > 300 {
            a = a.chars().take(300).collect::<String>() + "…";
        }
        self.events.push_back(Event {
            seq,
            at_ms: self.started.elapsed().as_millis(),
            tool: tool.to_string(),
            args: a,
            ms,
            ok,
            text,
            target: None,
            vw: 0.0,
            before: None,
            after: None,
        });
        while self.events.len() > KEEP_EVENTS {
            self.events.pop_front();
        }
        let n = self.events.len();
        for e in self.events.iter_mut().take(n.saturating_sub(KEEP_IMAGES)) {
            e.before = None;
            e.after = None;
        }
        seq
    }

    pub fn event_mut(&mut self, seq: u64) -> Option<&mut Event> {
        self.events.iter_mut().find(|e| e.seq == seq)
    }

    fn state(&self) -> Value {
        let events: Vec<Value> = self
            .events
            .iter()
            .map(|e| {
                json!({
                    "seq": e.seq, "at": e.at_ms, "tool": e.tool, "args": e.args, "ms": e.ms, "ok": e.ok,
                    "summary": e.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().take(160).collect::<String>(),
                    "chars": e.text.chars().count(),
                    "target": e.target, "vw": e.vw,
                    "before": e.before.is_some(), "after": e.after.is_some(),
                })
            })
            .collect();
        json!({"url": self.url, "title": self.title, "headed": self.headed, "events": events})
    }
}

/// Start the watch page on 127.0.0.1 (AIB_DASHBOARD_PORT, default 7777; "off" disables).
/// Tries the next few ports if taken (several aib processes can run at once).
pub async fn start() -> Option<Shared> {
    let want = std::env::var("AIB_DASHBOARD_PORT").unwrap_or_else(|_| "7777".into());
    if want == "off" || want == "0" {
        return None;
    }
    let base: u16 = want.parse().unwrap_or(7777);
    for port in base..base.saturating_add(10) {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await {
            let shared: Shared = Arc::new(Mutex::new(Dash {
                started: Instant::now(),
                last_view: None,
                next_seq: 1,
                events: VecDeque::new(),
                url: String::new(),
                title: String::new(),
                headed: false,
                port,
            }));
            let s = shared.clone();
            tokio::spawn(async move {
                while let Ok((sock, _)) = listener.accept().await {
                    let s = s.clone();
                    tokio::spawn(async move {
                        let _ = handle(sock, s).await;
                    });
                }
            });
            eprintln!("aib: watch page at http://127.0.0.1:{port}");
            return Some(shared);
        }
    }
    eprintln!("aib: no free port for the watch page");
    None
}

async fn handle(mut sock: TcpStream, dash: Shared) -> std::io::Result<()> {
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf)).await.unwrap_or(Ok(0))?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (status, ctype, body): (&str, &str, Vec<u8>) = {
        let mut d = dash.lock().unwrap();
        match path.split('?').next().unwrap_or("/") {
            "/" => ("200 OK", "text/html; charset=utf-8", PAGE.as_bytes().to_vec()),
            "/state" => {
                d.last_view = Some(Instant::now());
                ("200 OK", "application/json", d.state().to_string().into_bytes())
            }
            p if p.starts_with("/text/") => match p[6..].parse::<u64>().ok().and_then(|q| d.event_mut(q)) {
                Some(e) => ("200 OK", "text/plain; charset=utf-8", e.text.clone().into_bytes()),
                None => ("404 Not Found", "text/plain", b"no such event".to_vec()),
            },
            p if p.starts_with("/img/") => {
                let mut it = p[5..].split('/');
                let seq = it.next().and_then(|q| q.parse::<u64>().ok());
                let which = it.next().unwrap_or("after");
                let img = seq.and_then(|q| d.event_mut(q)).and_then(|e| {
                    if which == "before" { e.before.clone() } else { e.after.clone() }
                });
                match img {
                    Some(b) => ("200 OK", "image/jpeg", b),
                    None => ("404 Not Found", "text/plain", b"no image".to_vec()),
                }
            }
            _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
        }
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    sock.write_all(head.as_bytes()).await?;
    sock.write_all(&body).await?;
    sock.shutdown().await
}
