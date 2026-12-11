//! `extract`: a `<table>` read as rows and columns instead of plain text, so a long or multi-table
//! page can be read one table at a time, with its header kept separate from its data rows.

use super::*;

/// Runs on the table element itself (`this`): one row of cell text per `<tr>`, and how many of
/// the leading rows are header rows (`<thead>`, or the first row if every cell in it is a `<th>`).
/// `colSpan`/`rowSpan` are not expanded: a spanning cell appears once, where it starts in the markup.
const PARSE_TABLE_JS: &str = r#"function(){
  const cell = c => (c.innerText===undefined ? (c.textContent||'') : c.innerText).replace(/\s+/g,' ').trim();
  const rows = [...this.rows].map(r => [...r.cells].map(cell));
  let headerRows = this.tHead ? this.tHead.rows.length : 0;
  if (!headerRows && rows.length && this.rows[0].cells.length
      && [...this.rows[0].cells].every(c => c.tagName === 'TH')) headerRows = 1;
  return {headerRows, rows};
}"#;

impl Session {
    /// The table named by `id` (an id `read`/`open` marked `table`): its header row, if it has one
    /// (a multi-row `<thead>` keeps only the first; the extra rows stay as data), and its data rows.
    pub async fn extract_table(&self, id: u32) -> Result<(Option<Vec<String>>, Vec<Vec<String>>)> {
        let bid = self.backend(id)?;
        let v = self.call_on(bid, PARSE_TABLE_JS, json!([])).await.map_err(|_| {
            anyhow!("element {id} is not a table (or it is no longer on the page); call read to refresh ids")
        })?;
        let header_rows = v["headerRows"].as_u64().unwrap_or(0) as usize;
        let mut rows: Vec<Vec<String>> = v["rows"]
            .as_array()
            .map(|rs| {
                rs.iter()
                    .map(|r| r.as_array().map(|c| c.iter().map(|c| c.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default();
        if rows.is_empty() {
            bail!("element {id} is a table with no rows");
        }
        let header = (header_rows > 0).then(|| rows.remove(0));
        // a second (or third...) header row is rare (colgroups, two-line headings): keep it as a
        // plain data row rather than guess how to fold it into the first
        //
        // a `<tr>` with no cells at all carries nothing (a spacer row some pages use for a visual
        // rule between sections) rather than a short one: drop it instead of reporting 0 columns
        rows.retain(|r| !r.is_empty());
        Ok((header, rows))
    }
}
