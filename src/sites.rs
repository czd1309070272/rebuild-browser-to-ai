//! Sites that showed a human verification to the headless view. aib opens them in a real browser
//! window (kept in the background) from then on, instead of hitting the verification every time.
//! Stored one host per line in `%LOCALAPPDATA%\aib\headed-sites.txt`
//! (`AIB_HEADED_SITES=<file>` moves it, `AIB_HEADED_SITES=off` disables the memory).

use std::path::PathBuf;

fn file() -> Option<PathBuf> {
    match std::env::var("AIB_HEADED_SITES").ok().as_deref() {
        Some("off") => None,
        Some(p) if !p.is_empty() => Some(PathBuf::from(p)),
        _ => {
            let base = std::env::var("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local/share"));
            Some(base.join("aib").join("headed-sites.txt"))
        }
    }
}

/// `https://www.Example.com:8443/x` -> `example.com:8443`. None for non-web URLs.
pub fn host_key(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    (!host.is_empty()).then_some(host)
}

fn load() -> Vec<String> {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect())
        .unwrap_or_default()
}

pub fn needs_window(url: &str) -> bool {
    host_key(url).is_some_and(|h| load().contains(&h))
}

/// Returns true if the host was newly added.
pub fn remember(url: &str) -> bool {
    let (Some(h), Some(f)) = (host_key(url), file()) else { return false };
    let mut all = load();
    if all.contains(&h) {
        return false;
    }
    all.push(h);
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&f, all.join("\n") + "\n").is_ok()
}

#[cfg(test)]
mod tests {
    use super::host_key;
    #[test]
    fn keys() {
        assert_eq!(host_key("https://www.NPMJS.com/package/x").as_deref(), Some("npmjs.com"));
        assert_eq!(host_key("http://a.b.c:81?q").as_deref(), Some("a.b.c:81"));
        assert_eq!(host_key("about:blank"), None);
    }
}
