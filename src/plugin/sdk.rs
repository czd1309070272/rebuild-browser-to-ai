//! All browser-bound plugin operations pass through this host-owned gate.
use super::{Store, package::Manifest, policy};
use crate::session::Session;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
pub enum Kind {
    Selection,
    Records,
}

#[derive(serde::Serialize)]
pub struct Spec {
    pub kind: Kind,
    pub capability: &'static str,
    pub read: &'static str,
    pub write: Option<&'static str>,
}
pub const REGISTRY: &[Spec] = &[
    Spec {
        kind: Kind::Selection,
        capability: "selection.v1",
        read: "selection.read",
        write: Some("selection.append"),
    },
    Spec {
        kind: Kind::Records,
        capability: "records.v1",
        read: "records.read",
        write: None,
    },
];

pub fn resolve(m: &Manifest) -> Result<&'static Spec> {
    let spec = REGISTRY
        .iter()
        .find(|s| m.api_version == 1 && m.requires == [s.capability])
        .context("unsupported_capability")?;
    ensure!(
        m.permissions.iter().any(|p| p == spec.read)
            && m.permissions
                .iter()
                .all(|p| p == spec.read || Some(p.as_str()) == spec.write),
        "unsupported permission"
    );
    Ok(spec)
}

pub struct Gate<'a> {
    session: &'a Session,
    db: &'a Store,
    manifest: &'a Manifest,
    name: &'a str,
    hash: &'a str,
    task: &'a str,
    target: u32,
    count: usize,
    page: Value,
    spec: &'static Spec,
    approval: Option<Value>,
}

impl<'a> Gate<'a> {
    pub async fn open(
        session: &'a Session,
        db: &'a Store,
        manifest: &'a Manifest,
        name: &'a str,
        hash: &'a str,
        task: &'a str,
        target: u32,
        count: usize,
        apply: bool,
        events: &[Value],
    ) -> Result<Self> {
        let spec = resolve(manifest)?;
        let approval = if apply {
            let write = spec.write.context("read-only capability")?;
            ensure!(
                manifest.permissions.iter().any(|p| p == write),
                "write not declared"
            );
            Some(policy::approval(events, hash, task)?)
        } else {
            None
        };
        let page = session.selection(target, &json!("context"), &[]).await?;
        let site = db.site(&manifest.id)?.context("plugin has no site")?;
        ensure!(page["origin"] == site && session.plugin_origin().await? == site, "plugin target outside bound site");
        let gate = Self {
            session,
            db,
            manifest,
            name,
            hash,
            task,
            target,
            count,
            page,
            spec,
            approval,
        };
        gate.check()?;
        Ok(gate)
    }
    fn check(&self) -> Result<()> {
        let id = &self.manifest.id;
        ensure!(
            self.db.site(id)?.as_deref() == self.page["origin"].as_str()
                && self.db.available(self.hash)?
                && self.db.active(id)? == self.hash
                && !self.db.cancelled(id, self.task)?,
            "plugin changed or task cancelled"
        );
        let write = if let Some(grant) = &self.approval {
            ensure!(policy::fresh(grant), "expired grant");
            self.spec.write
        } else {
            None
        };
        policy::authorize(id, self.name, &self.page, self.count, self.spec.read, write)
    }
    pub fn kind(&self) -> Kind {
        self.spec.kind
    }
    pub fn scope(&self, scope: &str) -> Result<()> {
        ensure!(
            self.approval
                .as_ref()
                .is_some_and(|g| g["detail"]["scopeDigest"] == scope),
            "preview scope changed"
        );
        Ok(())
    }
    pub async fn read(&self, verify: bool) -> Result<Value> {
        self.check()?;
        let mode = match self.spec.kind {
            Kind::Records => json!("records"),
            Kind::Selection if verify => json!("verify"),
            Kind::Selection => Value::Null,
        };
        let raw = self.session.selection(self.target, &mode, &[]).await?;
        ensure!(
            raw["retry"] == true
                || ["origin", "url", "epoch", "backend"]
                    .iter()
                    .all(|&k| self.page[k] == raw[k]),
            "page changed"
        );
        if let Some(rows) = raw["records"].as_array() {
            policy::authorize(
                &self.manifest.id,
                self.name,
                &self.page,
                rows.len(),
                self.spec.read,
                None,
            )?;
        }
        Ok(raw)
    }
    pub async fn append(&self, scope: &str, raw: &Value, indices: &[usize]) -> Result<usize> {
        self.check()?;
        self.scope(scope)?;
        ensure!(
            self.spec.kind == Kind::Selection && !indices.is_empty(),
            "unsupported operation"
        );
        let limit = if raw["kind"] == "cascader" { 8 } else { 20 };
        ensure!(indices.len() <= limit, "oversized selection batch");
        let lease = crate::pace::acquire().await?;
        self.check()?;
        self.scope(scope)?;
        let indices = if lease.is_some() { &indices[..1] } else { indices };
        let reply = self.session.selection(self.target, raw, indices).await?;
        let attempted = reply["attempted"].as_u64().context("missing batch receipt")?;
        ensure!((1..=indices.len() as u64).contains(&attempted), "invalid batch receipt");
        Ok(attempted as usize)
    }
}
