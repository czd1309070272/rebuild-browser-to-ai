use super::*;
impl Session {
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
