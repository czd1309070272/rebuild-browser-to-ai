//! A device-local binding belongs to the plugin ID, across all versions.
use super::{Store, flag};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

// Accept only explicit HTTP(S) origins. The browser supplies canonical ASCII hosts.
pub(super) fn normalize(input: &str) -> Result<String> {
    let lower = input.to_ascii_lowercase();
    let (scheme, authority) = lower
        .split_once("://")
        .context("expected http(s)://host[:port]")?;
    ensure!(
        matches!(scheme, "http" | "https"),
        "expected HTTP(S) origin"
    );
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !authority.ends_with(']') => {
            ensure!(
                !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()),
                "invalid port"
            );
            (host, Some(port.parse::<u16>()?))
        }
        _ => (authority, None),
    };
    let host = if host.starts_with('[') && host.ends_with(']') {
        format!(
            "[{}]",
            host[1..host.len() - 1].parse::<std::net::Ipv6Addr>()?
        )
    } else {
        ensure!(
            host.len() <= 253
                && host.split('.').all(|part| !part.is_empty()
                    && part.len() <= 63
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')),
            "use an exact ASCII host without path, credentials or wildcard"
        );
        host.to_owned()
    };
    Ok(match (scheme, port) {
        (_, None) | ("https", Some(443)) | ("http", Some(80)) => format!("{scheme}://{host}"),
        (_, Some(p)) => format!("{scheme}://{host}:{p}"),
    })
}

pub fn catalog(origin: &str) -> Result<Value> {
    let db = Store::open()?;
    let mut items = Vec::new();
    for row in db.list()?.as_array().unwrap() {
        if row["site"] == origin
            && row["enabled"] == true
            && db.available(row["digest"].as_str().unwrap())?
        {
            items.push(row.clone());
        }
    }
    Ok(json!({"origin":origin,"items":items}))
}

// The controller must also trust this exact version for the same site.
pub fn visible(catalog: &Value, args: &[String], manifests: bool) -> Result<Vec<Value>> {
    let origin = catalog["origin"]
        .as_str()
        .context("missing session origin")?;
    let db = Store::open()?;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in catalog["items"]
        .as_array()
        .context("missing session catalog")?
    {
        let id = row["id"].as_str().context("missing plugin ID")?;
        ensure!(
            seen.insert(id) && row["site"] == origin,
            "invalid site catalog"
        );
        let hash = db.active(id)?;
        if hash.is_empty()
            || row["digest"] != hash
            || db.site(id)?.as_deref() != Some(origin)
            || !db.available(&hash)?
        {
            continue;
        }
        if !manifests {
            out.push(row.clone());
            continue;
        }
        let m = db.snapshot(&hash)?.manifest;
        if flag(args, "--component")
            .is_some_and(|k| !m.activation.components.iter().any(|s| s == k))
            || flag(args, "--task")
                .is_some_and(|t| !m.activation.tasks.iter().any(|s| t.contains(s)))
        {
            continue;
        }
        out.push(json!(m));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_origins() {
        assert_eq!(
            normalize("HTTPS://A.Example:443/").unwrap(),
            "https://a.example"
        );
        assert_eq!(normalize("http://[::1]:8080").unwrap(), "http://[::1]:8080");
        for bad in [
            "*",
            "https://*.example",
            "https://a@b",
            "https://a/b",
            "https://a?x",
            "http://",
            "file:///tmp",
            "https://a:65536",
        ] {
            assert!(normalize(bad).is_err(), "{bad}");
        }
    }
}
