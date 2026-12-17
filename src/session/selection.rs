use super::*;
impl Session {
    pub(crate) async fn plugin_origin(&self) -> Result<String> {
        let raw = self.cdp().send("Page.getFrameTree", json!({}), self.s()).await?;
        let tree: Value = serde_json::from_str(raw.get())?;
        let frame = &tree["frameTree"]["frame"];
        let url = frame["url"].as_str().unwrap_or_default();
        crate::cdp::access::check(url)?;
        let origin = frame["securityOrigin"].as_str().unwrap_or_default();
        Ok(if (origin.starts_with("https://") || origin.starts_with("http://"))
            && url.strip_prefix(origin).is_some_and(|rest| rest.starts_with('/')) {
            origin.to_owned()
        } else {
            String::new()
        })
    }

    pub(crate) async fn selection(
        &self,
        id: u32,
        expected: &Value,
        indices: &[usize],
    ) -> Result<Value> {
        let bid = self.backend(id)?;
        if expected.is_object() && expected["backend"] != bid {
            anyhow::bail!("target changed");
        }
        let mut result = self
            .call_result(
                bid,
                include_str!("selection.js"),
                json!([{"value":expected},{"value":indices}]),
                true,
                true,
            )
            .await?;
        let mut v = result["value"].take();
        anyhow::ensure!(v.is_object(), "missing selection result");
        if let Some(err) = v["error"].as_str() {
            anyhow::bail!("{err}")
        }
        v["backend"] = json!(bid);
        Ok(v)
    }
}
