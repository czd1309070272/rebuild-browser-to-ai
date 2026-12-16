//! The CDP wire client: one websocket, request/response matching, events, timeouts.


use anyhow::{Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;


pub(super) type Reply = Result<Box<RawValue>, String>;

/// How long one browser command may stay unanswered.
pub(super) const SEND_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) type Pending =Arc<Mutex<HashMap<u64, oneshot::Sender<Reply>>>>;

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct Event {
    pub method: String,
    pub session_id: Option<String>,
    pub params: Box<RawValue>,
}

#[derive(Deserialize)]
pub(super) struct Incoming {
    id: Option<u64>,
    method: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    result: Option<Box<RawValue>>,
    error: Option<Value>,
    params: Option<Box<RawValue>>,
}

/// (cloning shares the one connection: the clones count and fail together)
#[derive(Clone)]
pub struct Cdp {
    tx: mpsc::UnboundedSender<Message>,
    next_id: Arc<AtomicU64>,
    pending: Pending,
    events: broadcast::Sender<Event>,
    /// set once a command went unanswered: the page is frozen, so later commands fail at once
    stalled: Arc<std::sync::atomic::AtomicBool>,
}

impl Cdp {
    /// Keep the transport, event stream and request IDs shared. A slow target
    /// must not poison the timeout flag of its siblings.
    pub(crate) fn for_lane(&self) -> Self {
        Self { stalled: Default::default(), ..self.clone() }
    }

    pub fn stalled(&self) -> bool {
        self.stalled.load(Ordering::Relaxed)
    }

    pub async fn connect(ws_url: &str) -> Result<Self> {
        // A big page's DOM snapshot is tens of MB in one message; the library's default (64 MB per
        // message, 16 MB per frame) closes the connection on it. The browser is our own child
        // process, so there is nothing to defend against; huge pages are cut by a node ceiling
        // (see session::nav) before they get to a size that hurts.
        let cfg = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        // a browser that has just started may not accept the connection yet: a few quick retries
        let mut tries = 0;
        let (ws, _) = loop {
            match tokio_tungstenite::connect_async_with_config(ws_url, Some(cfg.clone()), false).await {
                Ok(c) => break c,
                Err(e) if tries >= 8 => return Err(anyhow!("could not connect to the browser's debugging port ({e})")),
                Err(_) => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
        };
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let pending: Pending = Arc::default();
        let (events, _) = broadcast::channel(1024);

        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if sink.send(m).await.is_err() {
                    break;
                }
            }
        });

        let stalled: Arc<std::sync::atomic::AtomicBool> = Default::default();
        let (p, ev, dead) = (pending.clone(), events.clone(), stalled.clone());
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(t) = msg else { continue };
                let Ok(inc) = serde_json::from_str::<Incoming>(t.as_str()) else {
                    continue;
                };
                if let Some(id) = inc.id {
                    let reply = match (inc.result, inc.error) {
                        (_, Some(e)) => Err(e.to_string()),
                        (Some(r), None) => Ok(r),
                        (None, None) => Ok(RawValue::from_string("{}".into()).unwrap()),
                    };
                    if let Some(s) = p.lock().unwrap().remove(&id) {
                        let _ = s.send(reply);
                    }
                } else if let (Some(method), Some(params)) = (inc.method, inc.params) {
                    let _ = ev.send(Event { method, session_id: inc.session_id, params });
                }
            }
            // connection closed (the browser crashed or was closed): nothing will answer again, so
            // later calls fail at once and the runner starts a new browser
            dead.store(true, Ordering::Relaxed);
            for (_, s) in p.lock().unwrap().drain() {
                let _ = s.send(Err("connection closed".into()));
            }
        });

        Ok(Self { tx, next_id: Arc::new(AtomicU64::new(1)), pending, events, stalled })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Send a command and return the raw `result` JSON.
    pub async fn send(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<Box<RawValue>> {
        if self.stalled() && method != "Browser.close" {
            bail!("{method}: the browser stopped answering earlier (the page is frozen or blocked by a dialog)");
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (otx, orx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, otx);
        self.tx
            .send(Message::text(msg.to_string()))
            .map_err(|_| anyhow!("ws writer closed"))?;
        // A frozen page, a blocking dialog or a stuck renderer never answers: fail instead of
        // leaving the caller waiting forever.
        match tokio::time::timeout(SEND_TIMEOUT, orx).await {
            Ok(Ok(Ok(r))) => Ok(r),
            Ok(Ok(Err(e))) => bail!("{method}: {e}"),
            Ok(Err(_)) => bail!("{method}: dropped"),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                self.stalled.store(true, Ordering::Relaxed);
                bail!(
                    "{method}: the browser did not answer within {} s (the page may be frozen or blocked by a dialog)",
                    SEND_TIMEOUT.as_secs()
                )
            }
        }
    }

}
