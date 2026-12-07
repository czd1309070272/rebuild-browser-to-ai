//! The output buffer: text pieces become lines, interactive elements get ids.

use super::*;

impl<'a> Ctx<'a> {
    pub(super) fn flush(&mut self) {
        let indented;
        let t = if self.cur_depth > 0 && !self.cur.trim().is_empty() {
            indented = format!("{}↳ {}", "  ".repeat(self.cur_depth - 1), self.cur.trim());
            indented.as_str()
        } else {
            self.cur.trim()
        };
        // a line that only repeats the previous line's words (title shown as a link label and again
        // as plain text, often with highlight spans splitting it up) adds nothing
        // Only a plain-text echo of the element line just before it is dropped (two identical
        // comments in a row are both kept).
        let repeats_prev = t.chars().count() >= 8
            && !t.contains('[')
            && self.lines.last().is_some_and(|prev| {
                let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                prev.contains('[') && norm(prev).contains(&norm(t))
            });
        if !t.is_empty() && !repeats_prev {
            let y = self.cur_y.unwrap_or(self.last_y);
            let serial = self.next_serial;
            self.next_serial += 1;
            self.view_y2.push(self.cur_y2.max(y));
            self.view_serial.push(serial);
            self.line_serial.push(serial);
            self.view_lines.push(t.to_string());
            self.view_fixed.push(self.cur_fixed);
            self.view_y.push(y);
            self.lines.push(t.to_string());
            self.line_y.push(y);
            self.line_node.push(self.cur_node);
        }
        self.cur.clear();
        self.cur_y = None;
        self.els_in_line = 0;
        self.prev_text = None;
        self.plain = 0;
    }

    /// All appends go through here so a pending "- " / "# " prefix is only
    /// emitted when the block actually has content (no empty bullets/headings).
    pub(super) fn put(&mut self, s: &str) {
        let s = if self.cur.is_empty() || self.cur.ends_with(' ') { s.trim_start() } else { s };
        if s.is_empty() {
            return;
        }
        if self.cur.is_empty() {
            self.cur_y = Some(self.last_y);
            self.cur_y2 = self.last_y2;
            self.cur_node = self.node_now;
            self.cur_fixed = self.fixed_depth > 0;
            self.cur_depth = self.pending_depth.take().unwrap_or(self.reply_depth);
        }
        if self.cur.is_empty() && !self.prefix.is_empty() {
            self.cur.push_str(&self.prefix);
            self.prefix.clear();
        }
        if let Some(y) = self.cur_y {
            self.cur_y = Some(y.min(self.last_y));
        }
        self.cur_y2 = self.cur_y2.max(self.last_y2);
        if self.ad_pending {
            self.cur.push_str("[ad] ");
            self.ad_pending = false;
        }
        self.cur.push_str(s);
    }

    pub(super) fn push_text(&mut self, raw: &str) {
        let mut it = raw.split_whitespace();
        let Some(first) = it.next() else {
            if !raw.is_empty() && !self.cur.is_empty() && !self.cur.ends_with(' ') {
                self.cur.push(' ');
            }
            return;
        };
        if raw.starts_with(char::is_whitespace) && !self.cur.is_empty() && !self.cur.ends_with(' ')
        {
            self.cur.push(' ');
        }
        self.put(first);
        self.plain += first.chars().filter(|c| c.is_alphabetic()).count();
        for w in it {
            self.cur.push(' ');
            self.cur.push_str(w);
            self.plain += w.chars().filter(|c| c.is_alphabetic()).count();
        }
        if raw.ends_with(char::is_whitespace) {
            self.cur.push(' ');
        }
    }

    pub(super) fn add_element(&mut self, i: usize, kind: &'static str, label: &str) -> u32 {
        let id = self.elements.len() as u32 + 1;
        self.els_in_line += 1;
        self.elements.push(Element {
            id,
            backend_node_id: self.n.backend_node_id[i],
            kind,
            label: label.to_string(),
        });
        id
    }

}
