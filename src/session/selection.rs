use super::*;
impl Session {
    pub(crate) async fn selection(
        &self,
        id: u32,
        expected: &Value,
        indices: &[usize],
    ) -> Result<Value> {
        let bid = self.backend(id)?;
        let mut v = self
            .call_on(
                bid,
                include_str!("selection.js"),
                json!([{"value":expected},{"value":indices}]),
            )
            .await?;
        if let Some(err) = v["error"].as_str() {
            anyhow::bail!("{err}")
        }
        v["backend"] = json!(bid);
        Ok(v)
    }
}
