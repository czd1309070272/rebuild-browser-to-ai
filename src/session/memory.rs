//! Site memory: a per-host note of how to find an element again (`remember`/`recall`), and/or a
//! free-text note of experience (what worked, what did not), kept in
//! `<AIB_HOME>/memory/<host>.json`. Capped per host (the entry touched longest ago is evicted) and
//! self-healing (a locator that stops resolving is dropped after repeated misses), so it is cleaned
//! up as it is used instead of only by deleting the whole site.

use super::*;
use std::collections::BTreeMap;

const MAX_ENTRIES: usize = 50;
const MAX_MISSES: u32 = 3;

#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct MemoryEntry {
    target: Option<Value>,
    note: Option<String>,
    /// unix seconds this was last written (`remember`); for judging how stale it is. `recall` does
    /// not touch it: it says when the memory was made, not when it was last read.
    saved_at: u64,
    /// bumped on every write and every resolved `recall`; the lowest one is evicted over MAX_ENTRIES
    /// (plain LRU, without depending on clock resolution for ties)
    #[serde(default)]
    seq: u64,
    #[serde(default)]
    misses: u32,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct SiteMemory {
    #[serde(default)]
    next_seq: u64,
    #[serde(default)]
    entries: BTreeMap<String, MemoryEntry>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn file(host: &str) -> std::path::PathBuf {
    // a colon (a dev host's port, kept in `host` - see `memory_host`) is not valid in a Windows
    // file name
    crate::home::root().join("memory").join(format!("{}.json", host.replace(':', "_")))
}

fn load(host: &str) -> SiteMemory {
    std::fs::read_to_string(file(host)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(host: &str, mem: &SiteMemory) -> Result<()> {
    let f = file(host);
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(f, serde_json::to_string_pretty(mem)?)?;
    Ok(())
}

/// Like `export_test`'s Playwright locator priority (test id > role+name (by position when there
/// are several) > placeholder > id > a CSS path), but with one addition and used differently: this
/// builds a `target` for `resolve_target`, from the element's `locator_facts`, best first, and
/// `remember` tries them in order and keeps the first that actually resolves back to the same
/// element - `resolve_target`'s own idea of an element's role or name does not always agree with
/// `locator_facts`'s (they are two separate heuristics), so trusting the top one blindly is not
/// safe.
///
/// A link's `href` is tried right after test id, before role+name: list pages very often repeat
/// the same link text on every row ("Reorder", "Book", "Edit" ...) while each row's href is
/// unique, and visible text that happens to be unique *only* while the page is in some filtered or
/// scrolled state (which is often exactly when an element gets remembered) stops being unique once
/// the page is back to its unfiltered default - href does not have that problem.
fn candidate_targets(f: &Value) -> Vec<Value> {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut out = Vec::new();
    if let Some(t) = f["testid"].as_object() {
        if t["count"].as_u64() == Some(1) {
            if let Some(v) = t["value"].as_str() {
                out.push(json!({"testid": v}));
            }
        }
    }
    if let Some(href) = f["href"].as_str().filter(|h| !h.is_empty()) {
        out.push(json!({"css": format!("a[href=\"{}\"]", esc(href))}));
    }
    let (role, name) = (f["role"].as_str().unwrap_or(""), f["name"].as_str().unwrap_or(""));
    if !role.is_empty() && !name.is_empty() {
        let same = &f["same"];
        let mut t = json!({"role": role, "text": name});
        if same["count"].as_u64().unwrap_or(1) > 1 {
            t["nth"] = json!(same["index"].as_u64().unwrap_or(0) + 1);
        }
        out.push(t);
    }
    if let Some(p) = f["placeholder"].as_str().filter(|p| !p.is_empty()) {
        out.push(json!({"css": format!("[placeholder=\"{}\"]", esc(p))}));
    }
    if let (Some(id), Some(1)) = (f["id"].as_str().filter(|i| !i.is_empty()), f["idCount"].as_u64()) {
        out.push(json!({"css": format!("[id=\"{}\"]", esc(id))}));
    }
    if let Some(css) = f["css"].as_str().filter(|c| !c.is_empty()) {
        out.push(json!({"css": css}));
    }
    out
}

impl Session {
    /// The best candidate locator for `id` that, tried right now, actually resolves back to it -
    /// not just the top-priority guess, since `resolve_target`'s matching does not always agree
    /// with `locator_facts`'s (a role or accessible name computed one way is not always found the
    /// other way; a CSS path built from the live DOM always will be, so it is always offered last
    /// as a guaranteed fallback).
    async fn best_target(&mut self, id: u32) -> Result<Value> {
        let facts = self.locator_facts(id).await?;
        let candidates = candidate_targets(&facts);
        for (i, t) in candidates.iter().enumerate() {
            if self.resolve_target(t, i == 0).await.is_ok_and(|found| found == id) {
                return Ok(t.clone());
            }
        }
        bail!("could not find a locator for element {id} that resolves back to it")
    }

    /// The host memory is kept under: just the host for a public site (the port is never
    /// meaningful there), but host:port for a developer's own host (loopback, private network,
    /// *.localhost, *.test, AIB_DEV_HOSTS) - different ports there are usually unrelated projects,
    /// not the same site on a different door.
    fn memory_host(&self) -> Result<String> {
        let page = self.last.as_ref().ok_or_else(|| anyhow!("no page loaded; call open first"))?;
        let host = site_host(&page.url).ok_or_else(|| anyhow!("{} has no host to remember this under", page.url))?;
        Ok(match site_port(&page.url) {
            Some(p) if crate::dev::dev_host(&host) => format!("{host}:{p}"),
            _ => host,
        })
    }

    /// Save how to find `id` again under `name`, and/or a note of experience about the site;
    /// calling it again with the same name overwrites whichever of the two you give and keeps the
    /// other.
    pub async fn remember(&mut self, name: &str, id: Option<u32>, note: Option<String>) -> Result<String> {
        if id.is_none() && note.is_none() {
            bail!("remember needs an id, a note, or both");
        }
        let target = match id {
            Some(id) => Some(self.best_target(id).await?),
            None => None,
        };
        let host = self.memory_host()?;
        let mut mem = load(&host);
        let had = mem.entries.get(name).cloned().unwrap_or_default();
        mem.next_seq += 1;
        let seq = mem.next_seq;
        if !mem.entries.contains_key(name) && mem.entries.len() >= MAX_ENTRIES {
            if let Some(evict) = mem.entries.iter().min_by_key(|(_, e)| e.seq).map(|(k, _)| k.clone()) {
                mem.entries.remove(&evict);
            }
        }
        mem.entries.insert(name.to_string(), MemoryEntry { target: target.or(had.target), note: note.or(had.note), saved_at: now(), seq, misses: 0 });
        let count = mem.entries.len();
        save(&host, &mem)?;
        Ok(format!("Remembered {name:?} on {host} ({count} remembered there now)."))
    }

    /// Without `name`: everything remembered for the current host. With it: the note (if any) and,
    /// if a locator was saved, its element id resolved against the page as it is now - a locator
    /// that keeps failing is dropped after a few tries instead of being kept around forever.
    pub async fn recall(&mut self, name: Option<&str>) -> Result<String> {
        let host = self.memory_host()?;
        let mut mem = load(&host);
        let Some(name) = name else {
            if mem.entries.is_empty() {
                return Ok(format!("Nothing remembered on {host} yet."));
            }
            let mut lines: Vec<String> = mem
                .entries
                .iter()
                .map(|(n, e)| {
                    format!(
                        "{n:?}{}{}",
                        if e.target.is_some() { " (has a locator)" } else { "" },
                        e.note.as_deref().map(|t| format!(": {t}")).unwrap_or_default()
                    )
                })
                .collect();
            lines.sort();
            return Ok(format!("Remembered on {host}:\n{}", lines.join("\n")));
        };
        let Some(entry) = mem.entries.get(name).cloned() else {
            return Ok(format!("Nothing remembered as {name:?} on {host}."));
        };
        let note_line = entry.note.as_deref().map(|n| format!("\nnote: {n}")).unwrap_or_default();
        let Some(target) = entry.target else {
            return Ok(format!("{name:?} on {host}.{note_line}"));
        };
        match self.resolve_target(&target, true).await {
            Ok(id) => {
                mem.next_seq += 1;
                let e = mem.entries.get_mut(name).unwrap();
                e.misses = 0;
                e.seq = mem.next_seq;
                save(&host, &mem)?;
                Ok(format!("[{id}] {name:?} on {host}, resolved.{note_line}"))
            }
            Err(err) => {
                let e = mem.entries.get_mut(name).unwrap();
                e.misses += 1;
                let gone = e.misses >= MAX_MISSES;
                if gone {
                    mem.entries.remove(name);
                }
                save(&host, &mem)?;
                Ok(format!(
                    "{name:?} on {host} no longer resolves ({err}).{}{note_line}",
                    if gone { " Forgotten after repeated misses; remember it again if it is still useful." } else { "" }
                ))
            }
        }
    }

    /// Delete one named memory (see `remember`) for the current host.
    pub fn forget(&self, name: &str) -> Result<String> {
        let host = self.memory_host()?;
        let mut mem = load(&host);
        if mem.entries.remove(name).is_none() {
            return Ok(format!("Nothing remembered as {name:?} on {host}."));
        }
        save(&host, &mem)?;
        Ok(format!("Forgot {name:?} on {host}."))
    }

    /// Delete everything remembered (see `remember`) for the current host.
    pub fn forget_site(&self) -> Result<String> {
        let host = self.memory_host()?;
        let f = file(&host);
        if f.exists() {
            std::fs::remove_file(&f)?;
        }
        Ok(format!("Forgot everything remembered on {host}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_links_href_is_tried_before_role_and_name() {
        // real bug, found by testing against a real page: a list repeats "Reorder" on every row,
        // and is unique only while the row is the single one left after a search filter - the
        // href (which encodes the row's own SKU) stays unique either way
        let f = json!({"tag": "a", "role": "link", "name": "Reorder", "same": {"count": 1, "index": 0}, "href": "/supplier.html?sku=SKU-1007"});
        let c = candidate_targets(&f);
        assert_eq!(c[0], json!({"css": "a[href=\"/supplier.html?sku=SKU-1007\"]"}), "{c:?}");
        assert!(c.iter().any(|t| t["role"] == "link" && t["text"] == "Reorder"), "{c:?}");
    }

    #[test]
    fn a_testid_still_comes_before_href() {
        let f = json!({"tag": "a", "testid": {"attr": "data-testid", "value": "buy", "count": 1}, "href": "/x?id=1"});
        assert_eq!(candidate_targets(&f)[0], json!({"testid": "buy"}));
    }

    #[test]
    fn no_href_means_no_href_candidate() {
        let f = json!({"tag": "button", "role": "button", "name": "Save", "same": {"count": 1, "index": 0}});
        let c = candidate_targets(&f);
        assert!(!c.iter().any(|t| t.get("css").is_some_and(|v| v.as_str().unwrap_or("").starts_with("a["))), "{c:?}");
    }
}
