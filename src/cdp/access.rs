use crate::domains::Policy;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub fn policy() -> Result<Policy> {
    let p = Policy::read(&crate::home::root())
        .context("域名白名单读取失败，已阻止访问，请检查启动器选项")?;
    ensure!(
        !p.enabled || !p.domains.is_empty(),
        "域名白名单已开启且为空，请先在执行电脑的启动器「选项」添加域名或关闭白名单"
    );
    Ok(p)
}

pub fn check(url: &str) -> Result<()> {
    ensure!(
        policy()?.allows(url),
        "域名白名单已阻止访问，请在执行电脑的启动器「选项」检查允许的域名"
    );
    Ok(())
}

// The browser target covers redirects and popups before AIB attaches to their tabs.
// Handle these on the wire, not the lossy broadcast used for page notifications.
pub(super) fn reply(id: u64, params: &str) -> Result<Value> {
    let event: Value = serde_json::from_str(params)?;
    let request = &event["requestId"];
    Ok(
        if check(event["request"]["url"].as_str().unwrap_or_default()).is_ok() {
            json!({"id":id,"method":"Fetch.continueRequest","params":{"requestId":request}})
        } else {
            json!({"id":id,"method":"Fetch.failRequest","params":{"requestId":request,"errorReason":"BlockedByClient"}})
        },
    )
}
