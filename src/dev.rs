//! Development mode (`AIB_DEV=1`): the browser also records what happens inside the page (console,
//! network) and every reply says whether the action broke anything, so a developer's AI can test
//! an app without taking pictures. Off by default: nothing is recorded and no extra tool shows up.

use std::sync::OnceLock;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AIB_DEV").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
    })
}

/// Hosts that are the developer's own: loopback, `*.localhost`, `*.test`, private network ranges,
/// plus whatever `AIB_DEV_HOSTS` lists (comma separated, exact host or `.suffix`). Response bodies
/// are shown only for these.
pub fn dev_host(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if h == "localhost" || h == "::1" || h.ends_with(".localhost") || h.ends_with(".test") {
        return true;
    }
    if let Ok(ip) = h.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local(),
            std::net::IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00,
        };
    }
    std::env::var("AIB_DEV_HOSTS").is_ok_and(|list| {
        list.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).any(|s| {
            if let Some(suffix) = s.strip_prefix('.') { h.ends_with(&format!(".{suffix}")) } else { h == s }
        })
    })
}

/// Host of a URL ("https://a.b:8080/x" -> "a.b"), brackets kept off for IPv6.
pub fn url_host(url: &str) -> &str {
    let rest = url.split("//").nth(1).unwrap_or(url);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    if let Some(v6) = auth.strip_prefix('[') {
        return v6.split(']').next().unwrap_or(v6);
    }
    auth.split(':').next().unwrap_or(auth)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_hosts() {
        for h in ["localhost", "127.0.0.1", "192.168.31.146", "10.0.0.5", "172.16.3.4", "app.localhost", "x.test", "[::1]"] {
            assert!(dev_host(h), "{h}");
        }
        for h in ["example.com", "8.8.8.8", "172.32.0.1", "192.169.0.1"] {
            assert!(!dev_host(h), "{h}");
        }
    }

    #[test]
    fn hosts_of_urls() {
        assert_eq!(url_host("https://192.168.31.146:13031/login?a=b"), "192.168.31.146");
        assert_eq!(url_host("http://u:p@a.b/x"), "a.b");
        assert_eq!(url_host("http://[::1]:3000/"), "::1");
    }
}
