//! Marks for what only a picture shows, and what the page itself says about each one (ids, class
//! words, titles, icon names, the link it sits in), so a picture never reaches the reader bare.

use super::*;

/// Marks per page; smallest picture worth a mark; biggest icon.
pub(super) const HINTS_MAX: usize = 24;
pub(super) const IMG_HINT_MIN: f64 = 80.0;
pub(super) const ICON_MAX: f64 = 80.0;

const NOTE_WORDS: usize = 8;
const NOTE_PART_MAX: usize = 60;

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        let mut t: String = s.chars().take(max).collect();
        t.push('…');
        t
    }
}

/// Words of identifiers ("btn-share", "iconShare_24") without noise: lowercase, 2+ letters, no
/// bare numbers, no repeats.
fn words(src: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tokens(src) {
        // "icon", "btn", "svg" ... name every control and say nothing
        let bare = matches!(t.as_str(), "icon" | "icons" | "btn" | "button" | "svg" | "img" | "image" | "ico" | "fa" | "fas" | "far" | "iconfont");
        // hashes and long ids ("1537436ff4618d35a13b…") name nothing
        let hashy = t.chars().count() > 14 || (t.chars().count() >= 8 && t.chars().any(|c| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_hexdigit()));
        if t.chars().count() >= 2 && !bare && !hashy && !t.chars().all(|c| c.is_ascii_digit()) && !out.contains(&t) && out.len() < max {
            out.push(t);
        }
    }
    out
}

/// "https://x/a/b/photo_01.jpg?w=3" -> "photo_01.jpg"
fn file_name(src: &str) -> Option<String> {
    if src.starts_with("data:") || src.starts_with("blob:") {
        return None;
    }
    let path = src.split(['?', '#']).next()?;
    let name = path.rsplit('/').next()?;
    // a content hash says nothing
    let stem = name.split('.').next().unwrap_or("");
    let hash = stem.chars().count() >= 16 && stem.chars().all(|c| c.is_ascii_hexdigit() || c == '-' || c == '_');
    (!name.is_empty() && !hash).then(|| clip(name, 40))
}

impl<'a> Ctx<'a> {
    pub(super) fn set_note(&mut self, id: u32, i: usize) {
        let note = self.hint_note(i);
        if let Some(e) = self.elements.iter_mut().rev().find(|e| e.id == id) {
            e.note = note;
        }
    }

    /// " (share)": the icon's name when its markup gives one, so an icon-only control says what it
    /// probably is even before anyone looks at it.
    pub(super) fn icon_hint(&self, i: usize) -> String {
        let mut w = self.icon_names(i);
        if w.is_empty() {
            w = self.attr(i, "class").map(|c| words(c, 2)).unwrap_or_default();
        }
        w.truncate(3);
        if w.is_empty() { String::new() } else { format!(" ({})", w.join(" ")) }
    }

    /// What the page's own markup says about element `i`, as `key=value` parts.
    pub(super) fn hint_note(&self, i: usize) -> String {
        let mut p: Vec<String> = Vec::new();
        let q = |k: &str| self.attr(i, k).map(str::trim).filter(|v| !v.is_empty());
        if let Some(v) = q("id") {
            p.push(format!("id={}", clip(v, 30)));
        }
        if let Some(c) = q("class") {
            let w = words(c, NOTE_WORDS);
            if !w.is_empty() {
                p.push(format!("class={}", w.join(" ")));
            }
        }
        for k in ["aria-label", "title", "role", "name", "data-testid"] {
            if let Some(v) = q(k) {
                p.push(format!("{k}={:?}", clip(v, NOTE_PART_MAX)));
            }
        }
        if let Some(f) = q("src").and_then(file_name) {
            p.push(format!("file={f}"));
        }
        let icons = self.icon_names(i);
        if !icons.is_empty() {
            p.push(format!("icon={}", icons.join(",")));
        }
        // the link it sits in says where it leads
        let mut a = self.n.parent_index[i];
        for _ in 0..6 {
            if a < 0 {
                break;
            }
            let au = a as usize;
            if self.name(au).eq_ignore_ascii_case("a") {
                if let Some(h) = self.attr(au, "href").filter(|h| !h.starts_with("javascript:")) {
                    p.push(format!("in link {}", clip(h, NOTE_PART_MAX)));
                }
                break;
            }
            a = self.n.parent_index[au];
        }
        // the container's own naming (toolbar, player, chart panel)
        let par = self.n.parent_index[i];
        if par >= 0 {
            let pu = par as usize;
            let mut w = self.attr(pu, "class").map(|c| words(c, 4)).unwrap_or_default();
            if let Some(l) = self.attr(pu, "aria-label").or_else(|| self.attr(pu, "title")).map(str::trim).filter(|l| !l.is_empty()) {
                w.insert(0, clip(l, 30));
            }
            if !w.is_empty() {
                p.push(format!("inside={}", w.join(" ")));
            }
        }
        p.join("; ")
    }

    /// Icon names found in the element's own subtree: svg `<use href="#icon-share">`, icon-font
    /// classes, small image file names.
    fn icon_names(&self, i: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut stack = vec![(i, 0usize)];
        let mut seen = 0;
        while let Some((n, d)) = stack.pop() {
            seen += 1;
            if seen > 40 || out.len() >= 4 {
                break;
            }
            let name = self.name(n).to_ascii_lowercase();
            let mut add = |s: &str| {
                for w in words(s, 4) {
                    if !out.contains(&w) && out.len() < 4 {
                        out.push(w);
                    }
                }
            };
            if name == "title" && self.n.parent_index[n] >= 0
                && self.name(self.n.parent_index[n] as usize).eq_ignore_ascii_case("svg")
            {
                let child = self.first_child[n];
                if child >= 0 && self.n.node_type[child as usize] == 3 {
                    let title = self.s(self.n.node_value[child as usize]).trim();
                    if !title.is_empty() {
                        return vec![clip(title, 60)];
                    }
                }
            }
            match name.as_str() {
                "use" => {
                    if let Some(h) = self.attr(n, "href").or_else(|| self.attr(n, "xlink:href")) {
                        add(h.rsplit('#').next().unwrap_or(""));
                    }
                }
                "img" if n != i => {
                    if let Some(f) = self.attr(n, "src").and_then(file_name) {
                        add(f.rsplit_once('.').map_or(f.as_str(), |(s, _)| s));
                    }
                }
                "svg" | "i" | "span" if n != i => {
                    for k in ["aria-label", "title"] {
                        if let Some(v) = self.attr(n, k) {
                            add(v);
                        }
                    }
                    if let Some(c) = self.attr(n, "class") {
                        if c.to_ascii_lowercase().contains("icon") || name == "i" || name == "svg" {
                            add(c);
                        }
                    }
                }
                _ => {}
            }
            if d < 4 {
                let mut c = self.first_child[n];
                while c >= 0 {
                    if self.n.node_type[c as usize] == 1 {
                        stack.push((c as usize, d + 1));
                    }
                    c = self.next_sib[c as usize];
                }
            }
        }
        out
    }
}
