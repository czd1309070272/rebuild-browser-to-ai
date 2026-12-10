//! Where aib keeps what other programs need to find: the sessions of the command line (their
//! ports, logs) and the evidence trail.
//!
//! `AIB_HOME`, or `.aib` in the user's folder. Not `%LOCALAPPDATA%`: a program installed as a
//! packaged Windows app (Claude Desktop is one) has its writes there redirected into the package's
//! own folder, so a window started from the desktop would look in one place while the AI's aib
//! wrote in another and never see a session. The saved browser profile stays where it was (only aib
//! itself reads it).

use std::path::PathBuf;

pub fn root() -> PathBuf {
    if let Some(h) = std::env::var_os("AIB_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(h);
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".aib")
}
