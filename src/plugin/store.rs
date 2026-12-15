//! Local development registry. No dependency on browser or transport.
mod audit;
use super::package::{Package, digest};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

pub struct Store {
    db: Connection,
    root: PathBuf,
}

impl Store {
    pub fn open() -> Result<Self> {
        let root = crate::home::root().join("plugins");
        fs::create_dir_all(root.join("objects"))?;
        let db = Connection::open(root.join("registry.sqlite"))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS versions(id TEXT,version TEXT,hash TEXT UNIQUE,parent TEXT,installed INTEGER DEFAULT 0,PRIMARY KEY(id,version));
        CREATE TABLE IF NOT EXISTS plugin_sites(id TEXT PRIMARY KEY, origin TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS active(id TEXT PRIMARY KEY, hash TEXT,pinned INTEGER DEFAULT 0);
        CREATE TABLE IF NOT EXISTS quarantine(hash TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS jobs(id TEXT,task TEXT,cancelled INTEGER DEFAULT 0,PRIMARY KEY(id,task));
        CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY,body TEXT,hash TEXT);")?;
        audit::initialize(&db)?;
        Ok(Self { db, root })
    }

    pub fn transition(
        &self,
        id: &str,
        f: impl FnOnce(Value, &str) -> Result<Value>,
    ) -> Result<Value> {
        self.transition_at(id, None, f)
    }

    pub fn transition_at(
        &self,
        id: &str,
        origin: Option<&str>,
        f: impl FnOnce(Value, &str) -> Result<Value>,
    ) -> Result<Value> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some(origin) = origin {
            if self.site(id)?.is_none() {
                let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM versions WHERE id=?)", [id], |r| r.get(0))?;
                ensure!(!exists, "bind existing plugin before starting site work");
            }
            self.bind_in(&tx, id, origin)?;
        }
        let old = super::evolution::latest(&self.events(id)?);
        let active = self.active(id)?;
        let state = f(old.clone(), &active)?;
        if state["phase"] == "quarantined" {
            tx.execute(
                "INSERT OR IGNORE INTO quarantine(hash) VALUES(?)",
                [&active],
            )?;
        }
        if state != old {
            Self::append(
                &tx,
                id,
                state["candidate"].as_str().unwrap_or(&active),
                "evolution",
                state.clone(),
            )?;
        }
        tx.commit()?;
        Ok(state)
    }

    pub fn event(&self, id: &str, hash: &str, op: &str, detail: Value) -> Result<()> {
        // Reserve the writer before reading the chain head. A concurrent status
        // lookup can update the audit cursor, blocking a deferred lock upgrade.
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if op == "run.start" {
            tx.execute(
                "INSERT INTO jobs(id,task) VALUES(?,?)",
                params![id, detail["task"].as_str()],
            )?;
        }
        if op == "cancel" {
            tx.execute(
                "UPDATE jobs SET cancelled=1 WHERE id=? AND task=?",
                params![id, detail["task"].as_str()],
            )?;
        }
        Self::append(&tx, id, hash, op, detail)?;
        tx.commit()?;
        Ok(())
    }
    pub fn cancelled(&self, id: &str, task: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT cancelled FROM jobs WHERE id=? AND task=?",
            params![id, task],
            |r| r.get(0),
        )?)
    }
    fn append(tx: &Connection, id: &str, hash: &str, op: &str, detail: Value) -> Result<()> {
        let prev: String = tx
            .query_row(
                "SELECT hash FROM events ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis() as u64;
        let body = json!({"time_ms":now,"prev":prev,"id":id,"digest":hash,"op":op,"detail":detail,
            "host":env!("CARGO_PKG_VERSION"),"actor":"unverified local caller"})
        .to_string();
        tx.execute(
            "INSERT INTO events(body,hash) VALUES(?,?)",
            params![body, digest(body.as_bytes())],
        )?;
        Ok(())
    }

    pub fn snapshot(&self, hash: &str) -> Result<Package> {
        ensure!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid digest"
        );
        let bytes = fs::read(self.root.join("objects").join(hash))?;
        ensure!(digest(&bytes) == hash, "snapshot changed");
        let pkg: Package = serde_json::from_slice(&bytes)?;
        pkg.validate()?;
        Ok(pkg)
    }

    pub fn available(&self, hash: &str) -> Result<bool> {
        Ok(!self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM quarantine WHERE hash=?)",
            [hash],
            |r| r.get::<_, bool>(0),
        )?)
    }
    pub fn active(&self, id: &str) -> Result<String> {
        Ok(self
            .db
            .query_row("SELECT hash FROM active WHERE id=?", [id], |r| r.get(0))
            .optional()?
            .unwrap_or_default())
    }

    pub fn resolve(&self, key: &str) -> Result<String> {
        let hash = if let Some((id, v)) = key.split_once('@') {
            self.db
                .query_row(
                    "SELECT hash FROM versions WHERE id=? AND version=?",
                    params![id, v],
                    |r| r.get(0),
                )
                .context("unknown version")?
        } else {
            self.active(key)?
        };
        ensure!(!hash.is_empty(), "plugin not enabled");
        Ok(hash)
    }

    pub fn candidate(
        &mut self,
        pkg: &Package,
        parent: Option<&str>,
        reason: &str,
    ) -> Result<String> {
        let m = &pkg.manifest;
        let bytes = pkg.bytes()?;
        let hash = digest(&bytes);
        let path = self.root.join("objects").join(&hash);
        if !path.exists() {
            use std::io::Write;
            let mut f = fs::File::create_new(&path)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        self.snapshot(&hash)?;
        let base = if let Some(p) = parent {
            self.resolve(&format!("{}@{p}", m.id))?
        } else {
            self.active(&m.id)?
        };
        self.db.execute("INSERT INTO versions(id,version,hash,parent) VALUES(?,?,?,?) ON CONFLICT(hash) DO NOTHING",params![m.id,m.version,hash,base]).context("version already has different content")?;
        let base: String =
            self.db
                .query_row("SELECT parent FROM versions WHERE hash=?", [&hash], |row| {
                    row.get(0)
                })?;
        self.event(
            &m.id,
            &hash,
            "candidate",
            json!({"version":m.version,"parent":base,"reason":reason}),
        )?;
        let active = self.active(&m.id)?;
        let prior = if !active.is_empty() && active != hash {
            Some(self.snapshot(&active)?)
        } else {
            None
        };
        let (detail, result) = super::verifier::validate(pkg, &hash, &active, prior.as_ref());
        self.event(&m.id, &hash, "test", detail)?;
        result?;
        Ok(hash)
    }

    pub fn promote(&mut self, pkg: &Package, base: &str, reason: &str) -> Result<Value> {
        let m = &pkg.manifest;
        ensure!(self.active(&m.id)? == base, "stale active version");
        let prior = self.snapshot(base)?.manifest;
        let version = |s: &str| {
            s.split('.')
                .map(|n| n.parse::<u32>())
                .collect::<Result<Vec<_>, _>>()
        };
        ensure!(
            version(&m.version)? > version(&prior.version)?,
            "expected a newer version"
        );
        let hash = self.candidate(pkg, Some(&prior.version), reason)?;
        // The same activation check also protects direct enable, rollback and SSH sync.
        self.switch("update", &m.id, &hash, Some(base), None, None)
    }

    pub fn site(&self, id: &str) -> Result<Option<String>> {
        Ok(self.db.query_row("SELECT origin FROM plugin_sites WHERE id=?", [id], |r| r.get(0)).optional()?)
    }

    pub fn bind(&self, id: &str, site: &str) -> Result<Value> {
        ensure!(super::package::valid_id(id), "invalid plugin ID");
        let origin = super::site::normalize(site)?;
        let tx = rusqlite::Transaction::new_unchecked(&self.db, rusqlite::TransactionBehavior::Immediate)?;
        self.bind_in(&tx, id, &origin)?;
        tx.commit()?;
        Ok(json!({"id":id,"site":origin}))
    }

    fn bind_in(&self, tx: &Connection, id: &str, origin: &str) -> Result<()> {
        if let Some(old) = self.site(id)? {
            ensure!(old == origin, "plugin already belongs to another site; use a different ID");
        } else {
            tx.execute("INSERT INTO plugin_sites VALUES(?,?)", params![id, origin])?;
            Self::append(tx, id, &self.active(id)?, "bind", json!({"site":origin}))?;
        }
        Ok(())
    }

    pub fn list(&self) -> Result<Value> {
        let mut s=self.db.prepare("SELECT v.id,v.version,v.hash,v.parent,v.installed,a.pinned,s.origin FROM versions v LEFT JOIN plugin_sites s ON s.id=v.id LEFT JOIN active a ON a.hash=v.hash ORDER BY v.rowid")?;
        let rows=s.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"version":r.get::<_,String>(1)?,"digest":r.get::<_,String>(2)?,"parent":r.get::<_,String>(3)?,"installed":r.get::<_,bool>(4)?,"enabled":r.get::<_,Option<bool>>(5)?.is_some(),"pinned":r.get::<_,Option<bool>>(5)?,"site":r.get::<_,Option<String>>(6)?})))?;
        Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
    }

    pub fn change(&self, op: &str, id: &str, hash: &str) -> Result<Value> {
        self.switch(op, id, hash, None, None, None)
    }

    pub fn reviewed_enable(&self, id: &str, hash: &str, approved: &str) -> Result<Value> {
        ensure!(hash == approved, "approval must match the reviewed digest");
        self.switch("enable", id, hash, None, Some(approved), None)
    }

    pub(super) fn switch(
        &self,
        op: &str,
        id: &str,
        hash: &str,
        base: Option<&str>,
        approval: Option<&str>,
        work: Option<&Value>,
    ) -> Result<Value> {
        let old = self.active(id)?;
        let tx = self.db.unchecked_transaction()?;
        if let Some(expected) = work {
            ensure!(
                super::evolution::latest(&self.events(id)?) == *expected,
                "work changed"
            );
        }
        let mut increase = false;
        // Revocation must work even for damaged snapshots and failed retests.
        if !matches!(op, "disable" | "remove" | "unpin") {
            ensure!(self.available(hash)?, "quarantined version");
            let pkg = self.snapshot(hash)?;
            ensure!(pkg.manifest.id == id, "wrong plugin");
            let events = self.evidence(id, hash, None, None)?;
            if matches!(op, "enable" | "rollback" | "update") {
                // Disabling or removing a version must not erase its permission ceiling.
                let previous = events
                    .iter()
                    .rev()
                    .find(|e| matches!(e["op"].as_str(), Some("enable" | "rollback" | "update")));
                if let Some(prev) = previous {
                    let prior = prev["digest"].as_str().context("bad activation record")?;
                    ensure!(
                        old.is_empty() || old == prior,
                        "active pointer differs from audit"
                    );
                    let permissions: Vec<String> = match prev["detail"].get("permissions") {
                        Some(v) => serde_json::from_value(v.clone())?,
                        None => self.snapshot(prior)?.manifest.permissions,
                    };
                    increase = pkg
                        .manifest
                        .permissions
                        .iter()
                        .any(|p| !permissions.contains(p));
                } else {
                    ensure!(old.is_empty(), "missing prior activation record");
                }
            }
            ensure!(
                events
                    .iter()
                    .rev()
                    .find(|e| e["op"] == "test" && e["digest"] == hash)
                    .is_some_and(|e| super::verifier::passed(e, hash)),
                "missing passing report"
            );
        }
        if increase && approval != Some(hash) {
            Self::append(
                &tx,
                id,
                hash,
                "denied",
                json!({"op":op,"reason":"permission increase"}),
            )?;
            tx.commit()?;
            anyhow::bail!(
                "permission increase: review with plugin inspect and explicitly enable with --approve-digest HASH"
            );
        }
        ensure!(
            self.active(id)? == old && base.is_none_or(|b| b == old),
            "active version changed"
        );
        let pinned: bool = tx
            .query_row("SELECT pinned FROM active WHERE id=?", [id], |r| r.get(0))
            .optional()?
            .unwrap_or(false);
        let installed: bool = tx.query_row(
            "SELECT installed FROM versions WHERE id=? AND hash=?",
            params![id, hash],
            |r| r.get(0),
        )?;
        if matches!(op, "enable" | "rollback" | "update") && pinned && old != hash {
            tx.rollback()?;
            self.event(id, hash, "denied", json!({"op":op,"reason":"pinned"}))?;
            anyhow::bail!("version pinned");
        }
        match op {
            "install" | "remove" => {
                ensure!(op != "remove" || old != hash, "disable first");
                tx.execute(
                    "UPDATE versions SET installed=? WHERE hash=?",
                    params![op == "install", hash],
                )?;
            }
            "enable" | "rollback" | "update" => {
                if op == "update" {
                    tx.execute("UPDATE versions SET installed=1 WHERE hash=?", [hash])?;
                } else {
                    ensure!(installed, "install first");
                }
                tx.execute("INSERT INTO active(id,hash) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET hash=excluded.hash",params![id,hash])?;
            }
            "pin" | "unpin" => {
                ensure!(old == hash, "expected active version");
                tx.execute(
                    "UPDATE active SET pinned=? WHERE id=?",
                    params![op == "pin", id],
                )?;
            }
            "disable" => {
                ensure!(old == hash, "expected active version");
                tx.execute("DELETE FROM active WHERE id=?", [id])?;
            }
            _ => anyhow::bail!("unknown operation"),
        }
        let mut detail = json!({"before":old,"after":self.active(id)?,"op":op,"digest":hash});
        if matches!(op, "enable" | "rollback" | "update") {
            detail["permissions"] = json!(self.snapshot(hash)?.manifest.permissions);
            detail["reviewed"] = json!(approval.is_some());
        }
        Self::append(&tx, id, hash, op, detail.clone())?;
        if let Some(s) = work {
            let mut next = s.clone();
            next["phase"] = json!(if op == "rollback" {
                "rolled_back"
            } else {
                "released"
            });
            next["active"] = json!(hash);
            Self::append(&tx, id, hash, "evolution", next)?;
        }
        tx.commit()?;
        Ok(detail)
    }
}
