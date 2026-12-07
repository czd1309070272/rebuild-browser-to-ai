//! Small helpers for the site names users write in allow-lists and on the command line.

/// The port written in a site ("127.0.0.1:8765", "http://host:8080/x"), if any.
pub fn site_port(site: &str) -> Option<u16> {
    let s = site.trim();
    let s = s.split("://").last().unwrap_or("");
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    s.rsplit_once(':').and_then(|(_, p)| p.parse().ok())
}

/// "https://www.Example.com/a" / "example.com" -> "example.com"; None for wildcards and empties.
pub fn site_host(site: &str) -> Option<String> {
    let s = site.trim().to_ascii_lowercase();
    let s = s.split("://").last().unwrap_or("");
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s.rsplit('@').next().unwrap_or("");
    let s = s.split(':').next().unwrap_or("");
    let s = s.trim_start_matches("www.").trim_matches('.');
    let ok = s.contains('.') || s == "localhost";
    (ok && !s.contains('*') && s.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-')).then(|| s.to_string())
}
