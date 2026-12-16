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
                STANDARD.encode(
                    include_str!("fixture.html").replace(
                        "<!--options-->",
                        &(1..=280)
                            .map(|id| format!("<option value={id}>员工 {id:03}</option>"))
                            .collect::<String>()
                    )
                )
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
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({"width":1160,"height":820,"deviceScaleFactor":1,"mobile":false}),
        )
        .await?;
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
impl Fixture {
    async fn fixed(&self, expression: String) -> Result<Value> {
        self.at_fixture().await?;
        let result = self
            .call(
                "Runtime.evaluate",
                json!({"expression":expression,"returnByValue":true,"awaitPromise":true}),
            )
            .await?;
        ensure!(
            result.get("exceptionDetails").is_none(),
            "fixture evaluation"
        );
        Ok(result["result"]["value"].clone())
    }

    /// Fixed code plus JSON literals. Only this immutable offline page is supported.
    pub async fn draft(&self, d: &aib_protocol::Draft, deadline: u64) -> Result<String> {
        use aib_runtime::pace;
        use std::time::{Instant, SystemTime, UNIX_EPOCH};
        let started = Instant::now();
        let check = || -> Result<()> {
            ensure!(
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() < deadline as u128,
                "draft deadline"
            );
            Ok(())
        };
        ensure!(d.valid(), "invalid draft");
        let ids = self
            .fixed(
                "Array.from(document.querySelector('#employees').options,o=>Number(o.value))"
                    .into(),
            )
            .await?;
        ensure!(ids == json!((1..=280).collect::<Vec<_>>()));
        let empty = self
            .fixed("document.querySelector('#employees').selectedOptions.length".into())
            .await?;
        ensure!(empty == 0, "fresh draft required");
        for (selector, value) in [("#title", &d.title), ("#body", &d.body)] {
            let _lease = pace::acquire().await?;
            check()?;
            self.fixed(format!("(()=>{{const e=document.querySelector('{selector}');e.value={};e.dispatchEvent(new Event('input',{{bubbles:true}}));return true}})()",serde_json::to_string(value)?)).await?;
        }
        if d.attachment {
            let _lease = pace::acquire().await?;
            check()?;
            self.fixed(r#"(()=>{const c=document.createElement('canvas');c.width=64;c.height=64;
            const ctx=c.getContext('2d');ctx.fillStyle='#38bdf8';ctx.fillRect(0,0,64,64);
            const bytes=Uint8Array.from(atob(c.toDataURL('image/png').split(',')[1]),c=>c.charCodeAt(0));
            const f=document.querySelector('#file'),dt=new DataTransfer();
            dt.items.add(new File([bytes],'fixture.png',{type:'image/png'}));f.files=dt.files;
            f.dispatchEvent(new Event('change',{bubbles:true}));return f.files.length})()"#.into()).await?;
        }
        let select = Instant::now();
        for (i, id) in d.employees.iter().enumerate() {
            let _lease = pace::acquire().await?;
            check()?;
            let count=self.fixed(format!(r#"(()=>{{
                const e=document.querySelector('#employees'),o=e.options[{}];
                if(!o||o.disabled||o.selected||Number(o.value)!=={id})throw Error('stale');
                o.selected=true;e.dispatchEvent(new Event('input',{{bubbles:true}}));
                e.dispatchEvent(new Event('change',{{bubbles:true}}));
                const n=e.selectedOptions.length;document.querySelector('#count').textContent='已选择 '+n+' 人';
                return n;
            }})()"#,id-1)).await?;
            ensure!(count == i + 1, "unexpected selection count");
        }
        let mut actual = self
            .fixed(
                r#"(()=>{const q=s=>document.querySelector(s),file=q('#file').files[0];
          return {title:q('#title').value,body:q('#body').value,
            employees:Array.from(q('#employees').selectedOptions,o=>Number(o.value)),
            attachment:file?{name:file.name,bytes:file.size,type:file.type}:null}})()"#
                    .into(),
            )
            .await?;
        let mut expected = d.employees.clone();
        expected.sort_unstable();
        ensure!(
            actual["employees"] == json!(expected)
                && actual["title"] == d.title
                && actual["body"] == d.body
        );
        if d.attachment {
            ensure!(
                actual["attachment"]["name"] == "fixture.png"
                    && actual["attachment"]["type"] == "image/png"
                    && actual["attachment"]["bytes"].as_u64().unwrap_or(0) > 0
            );
        } else {
            ensure!(actual["attachment"].is_null())
        }
        actual["select_ms"] = json!(select.elapsed().as_millis());
        actual["total_ms"] = json!(started.elapsed().as_millis());
        Ok(actual.to_string())
    }
}
