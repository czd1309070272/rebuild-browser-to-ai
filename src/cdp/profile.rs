//! Browser profile directories: temporary, or persistent and locked to one aib process.

use anyhow::Result;
use std::fs::File;
use std::path::PathBuf;

/// Browser profile dir. Persistent by default so logins survive between runs; held under an
/// exclusive lock (Windows) so two aib processes never share one Chrome profile.
pub struct Profile {
    pub path: PathBuf,
    pub persistent: bool,
    _lock: Option<File>,
}

pub(super) fn default_profile_dir() -> PathBuf {
    if let Ok(d) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(d).join("aib").join("profile");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local").join("share").join("aib").join("profile")
}

pub(super) fn try_lock(dir: &std::path::Path) -> Option<File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0); // exclusive: a second open fails while we hold it
    }
    o.open(dir.join("aib.lock")).ok()
}

impl Profile {
    /// `AIB_PROFILE=<dir>` overrides the location, `AIB_PROFILE=temp` forces a throwaway profile.
    pub fn acquire() -> Self {
        let custom = std::env::var("AIB_PROFILE").ok();
        if custom.as_deref() == Some("temp") {
            return Self::temp();
        }
        let path = custom.map(PathBuf::from).unwrap_or_else(default_profile_dir);
        if std::fs::create_dir_all(&path).is_ok() {
            if let Some(lock) = try_lock(&path) {
                return Self { path, persistent: true, _lock: Some(lock) };
            }
            eprintln!("aib: profile {} is in use by another aib; using a temporary profile", path.display());
        }
        Self::temp()
    }

    /// The saved profile or an error saying who holds it (for `aib login`: a temporary profile
    /// would throw the login away).
    pub fn acquire_persistent() -> Result<Self> {
        let path = std::env::var("AIB_PROFILE").ok().filter(|p| p != "temp").map(PathBuf::from).unwrap_or_else(default_profile_dir);
        std::fs::create_dir_all(&path)?;
        match try_lock(&path) {
            Some(lock) => Ok(Self { path, persistent: true, _lock: Some(lock) }),
            None => anyhow::bail!(
                "the aib profile {} is in use by another aib (usually the MCP server of an AI session, or the background process of the command line: `aib stop`). \
Close that session, or ask the AI to open the site and hand it to you (handoff) to sign in there.",
                path.display()
            ),
        }
    }

    pub(super) fn temp() -> Self {
        let path = std::env::temp_dir().join(format!("aib-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Self { path, persistent: false, _lock: None }
    }

}
