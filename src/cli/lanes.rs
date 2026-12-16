//! One browser per daemon. Each named lane owns a Runner and its own page targets.
use super::*;
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{Mutex, RwLock, Semaphore};

const LIMIT: usize = 3;
type Slot = Arc<Mutex<Runner>>;

pub(super) struct Pool {
    primary: Slot,
    named: Mutex<HashMap<String, Slot>>,
    pub permits: Semaphore,
    // Legacy export tools temporarily change the process working directory.
    pub directory: RwLock<()>,
}

impl Pool {
    pub async fn new() -> Self {
        Self {
            primary: Arc::new(Mutex::new(Runner::new().await)),
            named: Mutex::new(HashMap::new()),
            permits: Semaphore::new(LIMIT),
            directory: RwLock::new(()),
        }
    }

    pub async fn slot(&self, lane: Option<&str>, create: bool) -> Result<Slot> {
        let Some(key) = lane else {
            return Ok(self.primary.clone());
        };
        let mut named = self.named.lock().await;
        if let Some(slot) = named.get(key) {
            return Ok(slot.clone());
        }
        if !create {
            bail!("no lane {key:?}; open a URL with --lane first");
        }
        if named.len() >= LIMIT {
            bail!("limit of {LIMIT} named lanes; use aib stop --lane NAME first");
        }
        let page = self.primary.lock().await.fork_lane().await?;
        let slot = Arc::new(Mutex::new(page));
        named.insert(key.to_owned(), slot.clone());
        Ok(slot)
    }

    // Never wait for the registry while holding the primary runner lock.
    pub fn status(&self) -> String {
        let Ok(named) = self.named.try_lock() else {
            return ", lanes updating".into();
        };
        if named.is_empty() {
            return String::new();
        }
        let mut keys: Vec<_> = named.keys().map(String::as_str).collect();
        keys.sort_unstable();
        format!(", lanes {}/{LIMIT} [{}]", keys.len(), keys.join(" "))
    }

    pub async fn remove(&self, key: &str) -> Result<()> {
        let mut named = self.named.lock().await;
        let slot = named
            .get(key)
            .ok_or_else(|| anyhow!("unknown lane {key:?}"))?;
        if Arc::strong_count(slot) != 1 {
            bail!("lane busy; wait for its command to finish");
        }
        let slot = named.remove(key).unwrap();
        slot.lock().await.close().await;
        Ok(())
    }

    pub async fn close(&self) {
        for (_, slot) in self.named.lock().await.drain() {
            slot.lock().await.close().await;
        }
        self.primary.lock().await.close().await;
    }
}

// Distinct operation names ensure an older daemon cannot silently run on the default page.
pub(super) fn route(mut req: Value, lane: Option<&str>) -> Result<Value> {
    if let Some(key) = lane {
        anyhow::ensure!(valid_name(key), "invalid lane name");
        req["lane"] = json!(key);
        req["op"] = json!(format!("lane_{}", req["op"].as_str().unwrap()));
    }
    Ok(req)
}
