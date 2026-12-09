//! Does this page ask for human verification? Only detects; never solves.

use super::*;

impl<'a> Ctx<'a> {
    /// Heuristic: does this page ask for human verification? Never tries to solve it.
    pub(super) fn detect_challenge(&self, title: &str, url: &str, text: &str) -> Option<String> {
        // specific enough to trust at any page length
        const STRONG: &[&str] = &[
            "just a moment", "attention required", "verify you are human", "are you a robot",
            "robot check", "pardon our interruption", "ds_svcp", "cdn-cgi/challenge",
            "challenge-platform", "安全验证", "人机验证", "请完成验证", "滑动验证",
        ];
        // generic words: only count when the page is short (an article *about* captchas is not one)
        const WEAK_HEAD: &[&str] = &["captcha", "security check", "unusual traffic", "验证码", "身份验证"];
        const BODY: &[&str] = &[
            "verify you are human", "verify you're human", "not a robot", "complete the following challenge",
            "bots use", "unusual traffic", "captcha", "are you a human", "confirm you are human",
            "checking your browser", "enable javascript and cookies to continue", "press & hold",
            "请完成安全验证", "拖动滑块", "点击验证", "向右滑动", "完成验证", "安全验证",
        ];
        const WIDGET: &[&str] = &["recaptcha", "hcaptcha", "h-captcha", "turnstile", "geetest", "px-captcha", "captcha-container"];

        // A page on the developer's own machine or network is a page they are building or testing,
        // not a gate in front of a site: a captcha form or a "verify" page there is the product.
        if crate::dev::dev_host(crate::dev::url_host(url)) {
            return None;
        }
        let head = format!("{} {}", title, url).to_lowercase();
        if let Some(k) = STRONG.iter().find(|k| head.contains(*k)) {
            return Some(format!("title/url matches {k:?}"));
        }
        if text.chars().count() >= 1500 {
            return None; // a long, real page that merely mentions captchas / has an invisible badge
        }
        if let Some(k) = WEAK_HEAD.iter().find(|k| head.contains(*k)) {
            return Some(format!("short page, title/url matches {k:?}"));
        }
        let body: String = text.chars().take(1500).collect::<String>().to_lowercase();
        if let Some(k) = BODY.iter().find(|k| body.contains(*k)) {
            return Some(format!("short page containing {k:?}"));
        }
        // a near-empty page that says the site refuses this browser (risk control, rate limit):
        // only on very short pages, where nothing else is there to read
        const BLOCK: &[&str] = &[
            "页面异常", "访问异常", "访问过于频繁", "请求过于频繁", "访问频繁", "操作频繁", "网络环境异常",
            "too many requests", "access denied", "request blocked", "temporarily blocked", "rate limit",
        ];
        if text.chars().count() < 400 {
            if let Some(k) = BLOCK.iter().find(|k| body.contains(*k)) {
                return Some(format!("near-empty page saying {k:?}: the site is refusing this browser"));
            }
        }
        for (i, attrs) in self.n.attributes.iter().enumerate() {
            if self.n.node_type.get(i) != Some(&1) {
                continue;
            }
            for p in attrs.chunks_exact(2) {
                if matches!(self.s(p[0]), "class" | "id" | "src" | "data-sitekey") {
                    let v = self.s(p[1]);
                    if let Some(k) = WIDGET.iter().find(|k| v.contains(*k)) {
                        return Some(format!("short page with {k} widget"));
                    }
                }
            }
        }
        None
    }

}
