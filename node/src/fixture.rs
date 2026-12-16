//! H1 has exactly one immutable offline document. No caller URLs or script evaluation.
use aib_runtime::{
    cdp::{Browser, Mode, Profile},
    reform,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

pub struct Fixture {
    browser: Browser,
    sid: String,
    url: String,
}

impl Fixture {
    pub async fn open() -> Result<Self> {
        let browser = Browser::launch(Mode::Headless, Some(Profile::temp())).await?;
        let mut page = Self {
            browser,
            sid: String::new(),
            url: format!(
                "data:text/html;charset=utf-8;base64,{}",
                STANDARD.encode(include_bytes!("fixture.html"))
            ),
        };
        if let Err(e) = page.init().await {
            page.close().await;
            return Err(e);
        }
        Ok(page)
    }
    async fn init(&mut self) -> Result<()> {
        let target = self
            .call("Target.createTarget", json!({"url":"about:blank"}))
            .await?;
        let attached = self
            .call(
                "Target.attachToTarget",
                json!({"targetId":target["targetId"],"flatten":true}),
            )
            .await?;
        self.sid = attached["sessionId"].as_str().context("attach")?.into();
        self.call("Page.enable", json!({})).await?;
        self.call("Page.navigate", json!({"url":self.url})).await?;
        for _ in 0..100 {
            if self.at_fixture().await.is_ok()
                && self.read().await.is_ok_and(|text| text.contains("AIB-H1"))
            {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
        anyhow::bail!("fixture readiness")
    }
    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let sid = (!self.sid.is_empty()).then_some(self.sid.as_str());
        Ok(serde_json::from_str(
            self.browser.cdp.send(method, params, sid).await?.get(),
        )?)
    }
    async fn at_fixture(&self) -> Result<()> {
        let frames = self.call("Page.getFrameTree", json!({})).await?;
        ensure!(
            frames["frameTree"]["frame"]["url"] == self.url,
            "unexpected navigation"
        );
        Ok(())
    }
    pub async fn read(&self) -> Result<String> {
        self.at_fixture().await?;
        let raw = self
            .browser
            .cdp
            .send(
                "DOMSnapshot.captureSnapshot",
                json!({"computedStyles":reform::STYLES,"includeDOMRects":true}),
                Some(&self.sid),
            )
            .await?;
        let snap: reform::Snapshot = serde_json::from_str(raw.get())?;
        ensure!(snap.documents.len() == 1);
        let page = reform::reform(&snap, true, None).context("empty page")?;
        ensure!(page.url == self.url);
        Ok(page.text)
    }
    pub async fn screenshot(&self) -> Result<String> {
        self.at_fixture().await?;
        let png = self
            .call("Page.captureScreenshot", json!({"format":"png"}))
            .await?;
        self.at_fixture().await?;
        Ok(png["data"].as_str().context("png")?.into())
    }
    pub async fn close(self) {
        self.browser.close().await
    }
}
