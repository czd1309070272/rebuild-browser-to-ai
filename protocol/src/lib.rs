//! Hub wire v1. Grants are supplied by the authenticated receiver, never by JSON callers.
use serde::{Deserialize, Serialize};

pub const VERSION: u16 = 1;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Health,
    Open,
    Read,
    Screenshot,
    Draft,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub workspace: String,
    pub actor: String,
    pub gateway: String,
    pub device: String,
    pub session: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub target: Target,
    pub id: String,
    pub deadline_ms: u64,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Draft>,
    /// Local site alias, not a caller-supplied URL.
    pub site: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    Version,
    Invalid,
    Denied,
    Expired,
    Unsupported,
    Conflict,
    Unknown,
    Busy,
    Browser,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub version: u16,
    pub id: String,
    pub result: Result<String, Fault>,
}

pub struct Grant {
    pub target: Target,
    pub site: String,
    pub actions: Vec<Action>,
    pub expires_ms: u64,
}

pub fn valid_id(s: &str) -> bool {
    (1..=96).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

impl Request {
    pub fn check(&self, grant: &Grant, supported: &[Action], now_ms: u64) -> Result<(), Fault> {
        if !matches!((&self.action,&self.draft),(Action::Draft,Some(d)) if d.valid())
            && (self.action == Action::Draft || self.draft.is_some())
        {
            return Err(Fault::Invalid);
        }
        if self.version != VERSION {
            return Err(Fault::Version);
        }
        let t = &self.target;
        if [
            &t.workspace,
            &t.actor,
            &t.gateway,
            &t.device,
            &t.session,
            &self.id,
            &self.site,
        ]
        .into_iter()
        .any(|s| !valid_id(s))
        {
            return Err(Fault::Invalid);
        }
        if grant.target != self.target
            || grant.site != self.site
            || !grant.actions.contains(&self.action)
        {
            return Err(Fault::Denied);
        }
        if now_ms >= grant.expires_ms || now_ms >= self.deadline_ms {
            return Err(Fault::Expired);
        }
        if !supported.contains(&self.action) {
            return Err(Fault::Unsupported);
        }
        Ok(())
    }
}

/// Called after checking the grant. A reservation survives a lost response.
/// Persistent transports must durably reserve *before* dispatch.
pub fn admission(request: &Request, previous: Option<&Request>) -> Result<(), Fault> {
    match previous {
        None => Ok(()),
        Some(old) if old == request => Err(Fault::Unknown),
        Some(_) => Err(Fault::Conflict),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair() -> (Request, Grant) {
        let target = Target {
            workspace: "w".into(),
            actor: "a".into(),
            gateway: "g".into(),
            device: "d".into(),
            session: "s".into(),
        };
        (
            Request {
                version: VERSION,
                id: "r".into(),
                target: target.clone(),
                action: Action::Open,
                draft: None,
                site: "fixture".into(),
                deadline_ms: 100,
            },
            Grant {
                target,
                site: "fixture".into(),
                actions: vec![Action::Open],
                expires_ms: 90,
            },
        )
    }
    #[test]
    fn strict_wire() {
        let (r, g) = pair();
        let mut v = serde_json::to_value(&r).unwrap();
        assert_eq!(serde_json::from_value::<Request>(v.clone()).unwrap(), r);
        v["action"] = "shell".into();
        assert!(serde_json::from_value::<Request>(v.clone()).is_err());
        v["action"] = "open".into();
        v["grant"] = true.into();
        assert!(serde_json::from_value::<Request>(v).is_err());
        assert_eq!(
            Request { version: 2, ..r }.check(&g, &g.actions, 0),
            Err(Fault::Version)
        );
    }
    #[test]
    fn authority_and_capabilities() {
        let (mut r, g) = pair();
        assert_eq!(r.check(&g, &[], 0), Err(Fault::Unsupported));
        assert_eq!(r.check(&g, &g.actions, 90), Err(Fault::Expired));
        r.deadline_ms = 20;
        assert_eq!(r.check(&g, &g.actions, 20), Err(Fault::Expired));
        r.target.device = "other".into();
        assert_eq!(r.check(&g, &g.actions, 1), Err(Fault::Denied));
        r.site = "../fixture".into();
        assert_eq!(r.check(&g, &g.actions, 1), Err(Fault::Invalid));
    }
    #[test]
    fn lost_reply_never_replays() {
        let (r, g) = pair();
        let mut prior = None;
        let mut calls = 0;
        let mut dispatch = |q: &Request| {
            q.check(&g, &g.actions, 1)?;
            admission(q, prior.as_ref())?;
            prior = Some(q.clone());
            calls += 1;
            Ok(())
        };
        assert_eq!(dispatch(&r), Ok(()));
        assert_eq!(dispatch(&r), Err(Fault::Unknown));
        assert_eq!(
            dispatch(&Request {
                deadline_ms: 50,
                ..r
            }),
            Err(Fault::Conflict)
        );
        assert_eq!(calls, 1);
    }
}
/// Offline simulation only. Values are never interpreted as URLs, script, or paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub title: String,
    pub body: String,
    pub employees: Vec<u16>,
    pub attachment: bool,
}
impl Draft {
    pub fn valid(&self) -> bool {
        let mut seen = std::collections::HashSet::new();
        !self.title.trim().is_empty()
            && self.title.len() <= 128
            && !self.title.contains(['\r', '\n', '\0'])
            && self.body.len() <= 512
            && !self.body.contains(['\r', '\0'])
            && (1..=263).contains(&self.employees.len())
            && self
                .employees
                .iter()
                .all(|&id| (1..=280).contains(&id) && seen.insert(id))
    }
}
