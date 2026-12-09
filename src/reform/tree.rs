//! Read-only questions about the DOM snapshot: names, attributes, layout, visibility, sibling signatures.

use super::*;

/// Han ideographs, kana and CJK/full-width punctuation: scripts written without spaces.
pub(super) fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FA1F)
}

pub(super) fn is_skipped(name: &str) -> bool {
    ["script", "style", "noscript", "template", "head", "svg", "canvas", "iframe", "object", "embed", "link", "meta"]
        .iter()
        .any(|t| name.eq_ignore_ascii_case(t))
}

pub(super) fn is_interactive_tag(name: &str) -> bool {
    ["a", "button", "input", "select", "textarea"]
        .iter()
        .any(|t| name.eq_ignore_ascii_case(t))
}

pub(super) fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address" | "article" | "aside" | "blockquote" | "body" | "dd" | "details" | "div" | "dl"
            | "dt" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "header" | "hr"
            | "main" | "nav" | "ol" | "p" | "pre" | "section" | "table" | "tr" | "ul" | "caption"
            | "summary" | "tbody" | "thead" | "tfoot"
    )
}

/// The DOM snapshot with the lookups every pass needs. Read-only; knows nothing about output.
pub(super) struct Tree<'a> {
    pub(super) st: &'a [String],
    pub(super) n: &'a Nodes,
    /// node index -> layout index (-1 = no layout box)
    pub(super) lay: Vec<i32>,
    pub(super) layout: &'a Layout,
    pub(super) first_child: Vec<i32>,
    pub(super) next_sib: Vec<i32>,
}

impl<'a> Tree<'a> {
    pub(super) fn new(snap: &'a Snapshot, doc: &'a Doc) -> Self {
        let n = &doc.nodes;
        let len = n.node_type.len();
        let mut lay = vec![-1i32; len];
        for (li, &ni) in doc.layout.node_index.iter().enumerate() {
            if let Some(slot) = lay.get_mut(ni as usize) {
                *slot = li as i32;
            }
        }
        let mut first_child = vec![-1i32; len];
        let mut next_sib = vec![-1i32; len];
        for i in (0..len).rev() {
            let p = n.parent_index.get(i).copied().unwrap_or(-1);
            if p >= 0 {
                next_sib[i] = first_child[p as usize];
                first_child[p as usize] = i as i32;
            }
        }
        Self { st: &snap.strings, n, lay, layout: &doc.layout, first_child, next_sib }
    }

    pub(super) fn is_ancestor(&self, a: usize, mut i: usize) -> bool {
        while let Some(&p) = self.n.parent_index.get(i) {
            if p < 0 {
                return false;
            }
            if p as usize == a {
                return true;
            }
            i = p as usize;
        }
        false
    }

    /// A rendered control a human can see (not display:none / invisible / a 1px hidden box).
    pub(super) fn shown(&self, i: usize) -> bool {
        if !self.has_layout(i) || self.hidden_subtree(i) || self.style(i, 0) == "hidden" {
            return false;
        }
        self.bounds(i).is_some_and(|b| b.len() >= 4 && b[2] > 2.0 && b[3] > 2.0)
    }

    pub(super) fn s(&self, i: i64) -> &'a str {
        if i < 0 { "" } else { self.st.get(i as usize).map_or("", |s| s.as_str()) }
    }

    pub(super) fn name(&self, i: usize) -> &'a str {
        self.s(self.n.node_name[i])
    }

    pub(super) fn attr(&self, i: usize, key: &str) -> Option<&'a str> {
        let a = self.n.attributes.get(i)?;
        a.chunks_exact(2)
            .find(|p| self.s(p[0]).eq_ignore_ascii_case(key))
            .map(|p| self.s(p[1]))
    }

    pub(super) fn has_layout(&self, i: usize) -> bool {
        self.lay[i] >= 0
    }

    pub(super) fn bounds(&self, i: usize) -> Option<&'a [f64]> {
        let li = self.lay[i];
        if li < 0 { return None }
        self.layout.bounds.get(li as usize).map(|b| b.as_slice())
    }

    /// A box with its own scrollbar and more content than shows (a terms text, a list, a grid):
    /// how much is hidden, in CSS px, and the visible height.
    pub(super) fn scroll_box(&self, i: usize) -> Option<(f64, f64)> {
        if !matches!(self.style(i, 4), "auto" | "scroll" | "overlay") {
            return None;
        }
        let li = self.lay[i];
        if li < 0 {
            return None;
        }
        let (s, c) = (self.layout.scroll_rects.get(li as usize)?, self.layout.client_rects.get(li as usize)?);
        let (sh, ch) = (*s.get(3)?, *c.get(3)?);
        (ch >= 30.0 && sh > ch + 4.0).then_some((sh - ch, ch))
    }

    pub(super) fn style(&self, i: usize, k: usize) -> &'a str {
        let li = self.lay[i];
        if li < 0 { return ""; }
        self.layout
            .styles
            .get(li as usize)
            .and_then(|v| v.get(k))
            .map_or("", |&s| self.s(s))
    }

    /// Element rendered and not hidden by the usual "invisible text" tricks.
    /// Used for hygiene against hidden prompt-injection text as well as noise.
    pub(super) fn hidden_subtree(&self, i: usize) -> bool {
        let Some(b) = self.bounds(i) else { return false };
        // The "visually hidden" pattern: an absolutely/fixed positioned box with real size placed
        // outside the page. A zero-size box at the origin (empty custom-element hosts, inline
        // wrappers) is NOT hidden: its fixed/absolute children (modals, menus) render elsewhere.
        let positioned = matches!(self.style(i, 3), "absolute" | "fixed");
        let sized = b.len() >= 4 && b[2] > 1.0 && b[3] > 1.0;
        if positioned && sized && (b[0] + b[2] <= 0.0 || b[1] + b[3] <= 0.0) {
            return true;
        }
        self.style(i, 1) == "0" // opacity:0 (not inherited, so check per element)
    }

    pub(super) fn text_visible(&self, i: usize) -> bool {
        if !self.has_layout(i) { return false }
        if self.style(i, 0) == "hidden" || self.style(i, 0) == "collapse" { return false }
        let fs = self.style(i, 2);
        if fs == "0px" { return false }
        true
    }

    /// Text of a subtree ignoring layout (options have no layout boxes).
    pub(super) fn collect_raw(&self, i: usize, out: &mut String) {
        if self.n.node_type[i] == 3 {
            out.push_str(self.s(self.n.node_value[i]));
            return;
        }
        let mut c = self.first_child[i];
        while c >= 0 {
            self.collect_raw(c as usize, out);
            c = self.next_sib[c as usize];
        }
    }

    pub(super) fn sig(&self, i: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.name(i).to_ascii_lowercase().hash(&mut h);
        self.attr(i, "class").unwrap_or("").hash(&mut h);
        h.finish()
    }

    /// (signature per node, same-signature sibling counts per (parent, signature))
    pub(super) fn sig_counts(&self) -> (Vec<u64>, HashMap<(i64, u64), usize>) {
        let len = self.n.node_type.len();
        let sigs: Vec<u64> = (0..len).map(|i| if self.n.node_type[i] == 1 { self.sig(i) } else { 0 }).collect();
        let mut count: HashMap<(i64, u64), usize> = HashMap::new();
        for i in 0..len {
            if self.n.node_type[i] == 1 {
                *count.entry((self.n.parent_index[i], sigs[i])).or_default() += 1;
            }
        }
        (sigs, count)
    }

    /// A class token whose last part is `word` (`x-select-item-option`, `menu__option`,
    /// `is-selected`): how component libraries mark list options and their state without ARIA.
    pub(super) fn class_part(&self, i: usize, word: &str) -> bool {
        self.attr(i, "class").is_some_and(|c| {
            c.split_ascii_whitespace().any(|t| t.rsplit(['-', '_']).next().is_some_and(|l| l.eq_ignore_ascii_case(word)))
        })
    }

    pub(super) fn has_text(&self, i: usize) -> bool {
        let mut c = self.first_child[i];
        while c >= 0 {
            let cu = c as usize;
            if (self.n.node_type[cu] == 3 && !self.s(self.n.node_value[cu]).trim().is_empty())
                || (self.n.node_type[cu] == 1 && self.has_text(cu))
            {
                return true;
            }
            c = self.next_sib[cu];
        }
        false
    }

    /// Text CSS generates for a ::before / ::after pseudo element.
    pub(super) fn pseudo_text(&self, i: usize) -> Option<&'a str> {
        let li = self.lay[i];
        if li >= 0 {
            if let Some(&t) = self.layout.text.get(li as usize) {
                if t >= 0 {
                    return Some(self.s(t));
                }
            }
        }
        // generated text can sit on a child layout object of the pseudo element
        let mut c = self.first_child[i];
        while c >= 0 {
            if let Some(t) = self.pseudo_text(c as usize) {
                return Some(t);
            }
            c = self.next_sib[c as usize];
        }
        None
    }

}
