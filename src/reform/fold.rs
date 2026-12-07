//! Post-pass: long runs of short repeated items fold into one expandable line.

use super::*;

/// Repeated short items (episode lists, tag clouds, tiny-cell tables) cost a lot and rarely matter.
/// Fold them by DOM *structure*: only a run of lines that come from sibling elements of one parent
/// that share a tag+class signature counts as a list, so neighbouring content (a different
/// container) is never swallowed. Long items (search results, posts, comments) are left alone.
pub(super) const FOLD_MIN_ITEMS: usize = 24; // siblings with the same signature before a parent counts as a list
pub(super) const FOLD_MAX_ITEM_CHARS: usize = 60; // average chars per item: "short"
pub(super) const FOLD_KEEP_ITEMS: usize = 3; // sample items left visible

impl<'a> Ctx<'a> {
    /// For every element: (item node, list key) if it is one of >= FOLD_MIN_ITEMS same-signature siblings.
    pub(super) fn list_items(&self) -> Vec<Option<(usize, (i64, u64))>> {
        let len = self.n.node_type.len();
        let (sigs, count) = self.sig_counts();
        (0..len)
            .map(|i| {
                let key = (self.n.parent_index[i], sigs[i]);
                (self.n.node_type[i] == 1 && count.get(&key).copied().unwrap_or(0) >= FOLD_MIN_ITEMS)
                    .then_some((i, key))
            })
            .collect()
    }

    /// The list item a line belongs to: the nearest ancestor (of the node the line started at) that is
    /// a member of a big same-signature sibling group.
    pub(super) fn item_of(&self, node: usize, items: &[Option<(usize, (i64, u64))>]) -> Option<(usize, (i64, u64))> {
        let mut a = node as i64;
        for _ in 0..16 {
            if a < 0 {
                return None;
            }
            if let Some(it) = items[a as usize] {
                return Some(it);
            }
            a = self.n.parent_index[a as usize];
        }
        None
    }

    pub(super) fn fold_lists(&mut self) {
        if self.lines.is_empty() {
            return;
        }
        let items = self.list_items();
        let tags: Vec<Option<(usize, (i64, u64))>> = self
            .line_node
            .iter()
            .zip(&self.lines)
            .map(|(&n, l)| if l.starts_with("[+ ") || l.starts_with('#') { None } else { self.item_of(n, &items) })
            .collect();
        let lines = std::mem::take(&mut self.lines);
        let ys = std::mem::take(&mut self.line_y);
        let nodes = std::mem::take(&mut self.line_node);
        let sers = std::mem::take(&mut self.line_serial);
        let mut lines: Vec<Option<String>> = lines.into_iter().map(Some).collect();
        let mut i = 0;
        while i < lines.len() {
            let Some((_, key)) = tags[i] else {
                self.lines.push(lines[i].take().unwrap());
                self.line_y.push(ys[i]);
                self.line_node.push(nodes[i]);
                self.line_serial.push(sers[i]);
                i += 1;
                continue;
            };
            let mut j = i;
            let mut distinct: Vec<usize> = Vec::new();
            let mut chars = 0usize;
            while j < lines.len() && tags[j].is_some_and(|(_, k)| k == key) {
                let item = tags[j].unwrap().0;
                if distinct.last() != Some(&item) {
                    distinct.push(item);
                }
                chars += lines[j].as_ref().unwrap().chars().count();
                j += 1;
            }
            let short = chars <= FOLD_MAX_ITEM_CHARS * distinct.len();
            // rows that carry actions (a Book button next to its price) are never hidden
            let actions = (i..j).any(|x| lines[x].as_ref().is_some_and(|l| l.contains(CELL_SEP) && has_action(l)));
            if distinct.len() >= FOLD_MIN_ITEMS && short && !actions {
                // keep the lines of the first few items as a sample
                let keep_until = distinct[FOLD_KEEP_ITEMS];
                let mut k = i;
                while k < j && tags[k].unwrap().0 != keep_until {
                    self.lines.push(lines[k].take().unwrap());
                    self.line_y.push(ys[k]);
                    self.line_node.push(nodes[k]);
                    self.line_serial.push(sers[k]);
                    k += 1;
                }
                let hidden: Vec<String> = (k..j).map(|x| lines[x].take().unwrap()).collect();
                let id = self.regions.len() as u32 + 1;
                for &s in &sers[k..j] {
                    self.hidden_in.insert(s, id);
                    for &e in self.row_extra.get(&s).into_iter().flatten() {
                        self.hidden_in.insert(e, id);
                    }
                }
                self.lines.push(format!(
                    "[+ list: {} more items ({} lines) - expand region {id}]",
                    distinct.len() - FOLD_KEEP_ITEMS,
                    hidden.len()
                ));
                self.line_y.push(ys[k]);
                self.line_node.push(nodes[k]);
                self.line_serial.push(usize::MAX);
                self.regions.push(Region { id, kind: "list".into(), label: String::new(), lines: hidden });
            } else {
                for x in i..j {
                    self.lines.push(lines[x].take().unwrap());
                    self.line_y.push(ys[x]);
                    self.line_node.push(nodes[x]);
                    self.line_serial.push(sers[x]);
                }
            }
            i = j;
        }
    }

}
