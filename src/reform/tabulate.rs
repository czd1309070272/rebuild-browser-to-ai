//! Post-pass: repeated same-shaped cards become one table row each.

use super::*;

// ---------- repeated cards -> table rows ----------
// A list of same-shaped cards (flights, products, search results) is emitted as one block of lines
// per card. Here each card becomes ONE line, cells joined by " | ", so a price and the button that
// books it sit on the same line. Nothing is dropped except cells that are identical in every row
// (and carry no element), which are stated once above the rows. Structure only; no site rules.

pub(super) const CELL_SEP: &str = " | ";
pub(super) const ROW_MIN: usize = 3; // same-shaped siblings before they count as rows
pub(super) const ROW_MAX_LINES: usize = 12; // a card taller than this is content, not a row
pub(super) const ROW_MAX_CHARS: usize = 240;
pub(super) const CONST_CELL_MAX: usize = 40;

/// A line as a table cell: no list bullet, no heading hashes.
pub(super) fn cell_text(l: &str) -> &str {
    let t = l.trim();
    let t = t.strip_prefix("- ").unwrap_or(t);
    let h = t.trim_start_matches('#');
    if h.len() < t.len() && h.starts_with(' ') { h.trim_start() } else { t }
}

/// Does the line hold an action control (not just a link)? Markers look like `[12 button: Book]`.
pub(super) fn has_action(line: &str) -> bool {
    const KINDS: [&str; 8] = ["button", "click", "toggle", "input", "select", "combobox", "editable", "upload"];
    let mut rest = line;
    while let Some(p) = rest.find('[') {
        let after = &rest[p + 1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && after.as_bytes().get(digits) == Some(&b' ') {
            let w = &after[digits + 1..];
            if KINDS.iter().any(|k| w.starts_with(k)) {
                return true;
            }
        }
        rest = after;
    }
    false
}

impl<'a> Ctx<'a> {
    pub(super) fn tabulate(&mut self) {
        if self.lines.len() < ROW_MIN * 2 {
            return;
        }
        let (sigs, count) = self.sig_counts();
        let is_member = |i: usize| {
            self.n.node_type[i] == 1 && count.get(&(self.n.parent_index[i], sigs[i])).copied().unwrap_or(0) >= ROW_MIN
        };
        // for each line: the group-member ancestors it sits under, innermost first
        let chains: Vec<Vec<usize>> = self
            .line_node
            .iter()
            .zip(&self.lines)
            .map(|(&n, l)| {
                let t = l.trim_start();
                let mut v = Vec::new();
                // (a heading inside a card is the card's title; the size limits keep section
                // headings with their long bodies from being squeezed into one row)
                if t.starts_with("[+ ") || t.starts_with('↳') {
                    return v;
                }
                let mut a = n as i64;
                for _ in 0..16 {
                    if a < 0 {
                        break;
                    }
                    if is_member(a as usize) {
                        v.push(a as usize);
                    }
                    a = self.n.parent_index[a as usize];
                }
                v
            })
            .collect();
        // size of every candidate card
        let mut stats: HashMap<usize, (usize, usize)> = HashMap::new();
        for (c, l) in chains.iter().zip(&self.lines) {
            let n = l.chars().count();
            for &m in c {
                let e = stats.entry(m).or_default();
                e.0 += 1;
                e.1 += n;
            }
        }
        // each line belongs to the outermost card that is still small enough to be a row
        let tags: Vec<Option<(usize, (i64, u64))>> = chains
            .iter()
            .map(|c| {
                c.iter().rev().find_map(|&m| {
                    let (lines, chars) = stats[&m];
                    ((2..=ROW_MAX_LINES).contains(&lines) && chars <= ROW_MAX_CHARS)
                        .then(|| (m, (self.n.parent_index[m], sigs[m])))
                })
            })
            .collect();

        let lines = std::mem::take(&mut self.lines);
        let ys = std::mem::take(&mut self.line_y);
        let nodes = std::mem::take(&mut self.line_node);
        let sers = std::mem::take(&mut self.line_serial);
        let mut i = 0;
        while i < lines.len() {
            let mut j = i;
            let mut starts: Vec<usize> = Vec::new(); // first line of each card in the run
            if let Some((_, key)) = tags[i] {
                while j < lines.len() && tags[j].is_some_and(|(_, k)| k == key) {
                    if j == i || tags[j].unwrap().0 != tags[j - 1].unwrap().0 {
                        starts.push(j);
                    }
                    j += 1;
                }
            }
            if starts.len() < ROW_MIN {
                // not a run of rows: keep the first line, retry from the next
                self.lines.push(lines[i].clone());
                self.line_y.push(ys[i]);
                self.line_node.push(nodes[i]);
                self.line_serial.push(sers[i]);
                i += 1;
                continue;
            }
            let mut bounds = starts.clone();
            bounds.push(j);
            let mut rows: Vec<Vec<&str>> = (0..starts.len())
                .map(|r| lines[bounds[r]..bounds[r + 1]].iter().map(|l| cell_text(l)).collect())
                .collect();
            // cells that are the same in every row and hold no element are said once
            let mut same: Vec<String> = Vec::new();
            let cols = rows[0].len();
            if cols >= 3 && rows.iter().all(|r| r.len() == cols) {
                let keep: Vec<bool> = (0..cols)
                    .map(|c| {
                        let v = rows[0][c];
                        !(v.chars().count() <= CONST_CELL_MAX && !v.contains('[') && rows.iter().all(|r| r[c] == v))
                    })
                    .collect();
                if keep.iter().any(|&k| k) && keep.iter().any(|&k| !k) {
                    same = (0..cols).filter(|&c| !keep[c]).map(|c| rows[0][c].to_string()).collect();
                    for r in rows.iter_mut() {
                        *r = r.iter().enumerate().filter(|(c, _)| keep[*c]).map(|(_, v)| *v).collect();
                    }
                }
            }
            if !same.is_empty() {
                self.lines.push(format!("[{} rows; same in every row: {}]", rows.len(), same.join(", ")));
                self.line_y.push(ys[i]);
                self.line_node.push(nodes[i]);
                self.line_serial.push(usize::MAX);
            }
            for (r, cells) in rows.iter().enumerate() {
                let (a, b) = (bounds[r], bounds[r + 1]);
                self.lines.push(cells.join(CELL_SEP));
                self.line_y.push(ys[a]);
                self.line_node.push(nodes[a]);
                self.line_serial.push(sers[a]);
                let extra: Vec<usize> = sers[a + 1..b].iter().copied().filter(|&s| s != usize::MAX).collect();
                if !extra.is_empty() && sers[a] != usize::MAX {
                    self.row_extra.insert(sers[a], extra);
                }
            }
            i = j;
        }
    }

}
