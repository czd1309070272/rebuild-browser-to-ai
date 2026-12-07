//! Whether the model reading this browser can look at pictures. It is a fact about the
//! deployment (set `AIB_VISION=1` in the MCP server's environment), not something a model declares:
//! when off, aib shows no screenshot tool and no hint that mentions one, and the headless view
//! skips loading pictures for speed.

use std::sync::OnceLock;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AIB_VISION").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
    })
}
