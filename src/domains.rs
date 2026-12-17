//! Domain rules shared by the launcher and the browser host.
use std::{fs, io, path::Path};
use url::Url;

const FILE: &str = "domain-allowlist.json";

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub enabled: bool,
    pub domains: Vec<String>,
}

fn invalid() -> io::Error {
    io::Error::other("请输入域名或 HTTP(S) 网址，例如 example.com 或 *.example.com")
}

pub fn normalize(input: &str) -> io::Result<String> {
    let input = input.trim();
    if input.contains('\\') || input.chars().any(char::is_control) {
        return Err(invalid());
    }
    let full = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let url = Url::parse(&full).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    let host = url.host_str().ok_or_else(invalid)?.trim_end_matches('.');
    let name = host.strip_prefix("*.").unwrap_or(host);
    if name.is_empty()
        || name.contains('*')
        || name.split('.').any(str::is_empty)
        || (name != host && (!name.contains('.') || name.parse::<std::net::IpAddr>().is_ok()))
    {
        return Err(invalid());
    }
    Ok(host.to_owned())
}

impl Policy {
    pub fn read(dir: &Path) -> io::Result<Self> {
        let data = match fs::read(dir.join(FILE)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut policy: Self = serde_json::from_slice(&data)?;
        for rule in &mut policy.domains {
            *rule = normalize(rule)?;
        }
        policy.domains.sort();
        policy.domains.dedup();
        Ok(policy)
    }

    #[allow(dead_code)]
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("domains.{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, dir.join(FILE))
    }

    #[allow(dead_code)]
    pub fn allows(&self, address: &str) -> bool {
        if !self.enabled {
            return true;
        }
        let Ok(url) = Url::parse(address) else {
            return false;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let host = host.trim_end_matches('.');
        self.domains
            .iter()
            .any(|rule| match rule.strip_prefix('*') {
                Some(suffix) => host.len() > suffix.len() && host.ends_with(suffix),
                None => host == rule,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "aib-domain-test-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        assert!(!Policy::read(&dir).unwrap().enabled);
        let mut p = Policy {
            enabled: true,
            domains: vec!["EXAMPLE.org".into(), "example.org".into()],
        };
        p.save(&dir).unwrap();
        let loaded = Policy::read(&dir).unwrap();
        assert!(loaded.enabled);
        assert_eq!(loaded.domains, ["example.org"]);
        p.enabled = false;
        p.save(&dir).unwrap();
        assert!(Policy::read(&dir).unwrap().allows("https://other.org"));
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn domain_boundaries() {
        let mut p = Policy::default();
        assert!(p.allows("file:///a"));
        p.enabled = true;
        assert!(!p.allows("https://example.com"));
        p.domains
            .push(normalize(" HTTPS://EXAMPLE.com.:8443/path?a=1#x ").unwrap());
        assert!(p.allows("http://example.com/b"));
        assert!(!p.allows("https://sub.example.com/"));
        assert!(!p.allows("https://example.com@evil.test"));
        assert!(!p.allows("https://example.com.evil.test"));
        assert!(!p.allows("file://example.com/a"));
        p.domains = vec![normalize("*.Example.com").unwrap()];
        assert!(p.allows("https://a.b.example.com/"));
        assert!(!p.allows("https://example.com/"));
        assert!(!p.allows("https://badexample.com/"));
        for bad in ["*", "*.*.com", "file:///x", "https://a@b", ""] {
            assert!(normalize(bad).is_err());
        }
    }
}
