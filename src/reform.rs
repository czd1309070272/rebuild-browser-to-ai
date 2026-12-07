//! Reformer: DOMSnapshot (columnar) -> compact text for an AI, plus an element table.
//! Pure, synchronous, no allocation-heavy tree: uses first_child/next_sibling arrays.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ---------- CDP DOMSnapshot.captureSnapshot (only the fields we use) ----------

#[derive(Deserialize)]
pub struct Snapshot {
    pub documents: Vec<Doc>,
    pub strings: Vec<String>,
}

#[derive(Deserialize)]
pub struct Doc {
    #[serde(rename = "documentURL", default)]
    pub document_url: i64,
    #[serde(default)]
    pub title: i64,
    pub nodes: Nodes,
    pub layout: Layout,
}

#[derive(Deserialize, Default)]
pub struct Nodes {
    #[serde(rename = "parentIndex", default)]
    pub parent_index: Vec<i64>,
    #[serde(rename = "nodeType", default)]
    pub node_type: Vec<i64>,
    #[serde(rename = "nodeName", default)]
    pub node_name: Vec<i64>,
    #[serde(rename = "nodeValue", default)]
    pub node_value: Vec<i64>,
    #[serde(rename = "backendNodeId", default)]
    pub backend_node_id: Vec<i64>,
    #[serde(default)]
    pub attributes: Vec<Vec<i64>>,
    #[serde(rename = "isClickable", default)]
    pub is_clickable: Option<RareBool>,
    #[serde(rename = "inputValue", default)]
    pub input_value: Option<RareString>,
    /// value of textarea elements
    #[serde(rename = "textValue", default)]
    pub text_value: Option<RareString>,
    #[serde(rename = "inputChecked", default)]
    pub input_checked: Option<RareBool>,
    /// live selection state of <option> elements (the `selected` attribute is only the default)
    #[serde(rename = "optionSelected", default)]
    pub option_selected: Option<RareBool>,
}

#[derive(Deserialize, Default)]
pub struct RareBool {
    #[serde(default)]
    pub index: Vec<i64>,
}

#[derive(Deserialize, Default)]
pub struct RareString {
    #[serde(default)]
    pub index: Vec<i64>,
    #[serde(default)]
    pub value: Vec<i64>,
}

#[derive(Deserialize, Default)]
pub struct Layout {
    #[serde(rename = "nodeIndex", default)]
    pub node_index: Vec<i64>,
    #[serde(default)]
    pub styles: Vec<Vec<i64>>,
    #[serde(default)]
    pub bounds: Vec<Vec<f64>>,
    /// text of each layout object (string index), e.g. CSS-generated content
    #[serde(default)]
    pub text: Vec<i64>,
}

/// Computed styles requested from CDP, in this order.
pub const STYLES: [&str; 4] = ["visibility", "opacity", "font-size", "position"];

// ---------- Output ----------

#[derive(Serialize, Debug, Clone)]
pub struct Element {
    pub id: u32,
    pub backend_node_id: i64,
    pub kind: &'static str,
    pub label: String,
}

/// A collapsed page region (nav/aside/footer): shown as one placeholder line, expandable on demand.
#[derive(Serialize, Debug, Clone)]
pub struct Region {
    pub id: u32,
    pub kind: String,
    pub label: String,
    pub lines: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct Reformed {
    pub title: String,
    pub url: String,
    pub text: String,
    /// Main content as block-level lines (paginate on these); regions are collapsed to placeholders.
    pub lines: Vec<String>,
    /// document y (px) of each line in `lines`, for finding what is in the viewport
    pub line_y: Vec<f64>,
    /// every line in document order with its y, nothing folded: what a viewport shows
    pub view_lines: Vec<String>,
    pub view_y: Vec<f64>,
    /// line comes from a position:fixed/sticky element (repeats on every screen)
    pub view_fixed: Vec<bool>,
    /// bottom y of each view line (a line can span several screens)
    pub view_y2: Vec<f64>,
    /// serial number of each view line; `hidden_in` maps serials folded into a region
    pub view_serial: Vec<usize>,
    pub hidden_in: HashMap<usize, u32>,
    pub regions: Vec<Region>,
    /// Set when the page looks like a human-verification / bot challenge (reason inside).
    pub challenge: Option<String>,
    /// A visible password field is on the page (login form).
    pub has_password: bool,
    pub elements: Vec<Element>,
    pub node_count: usize,
}

const MAX_LABEL: usize = 120;
const MAX_HREF: usize = 60;
const MAX_CLICK_LABEL: usize = 80;

pub fn reform(snap: &Snapshot) -> Option<Reformed> {
    let doc = snap.documents.first()?;
    let r = Ctx::new(snap, doc);
    Some(r.run())
}

struct Ctx<'a> {
    st: &'a [String],
    n: &'a Nodes,
    /// node index -> layout index (-1 = no layout box)
    lay: Vec<i32>,
    layout: &'a Layout,
    first_child: Vec<i32>,
    next_sib: Vec<i32>,
    clickable: Vec<bool>,
    doc: &'a Doc,
    // output state
    lines: Vec<String>,
    line_y: Vec<f64>,
    /// DOM node each line started at (parallel to `lines`)
    line_node: Vec<usize>,
    node_now: usize,
    /// >0 while inside a table row
    in_row: usize,
    /// >0 while inside a rich-text editor: its content is text being edited, not controls
    in_editable: usize,
    ad_roots: std::collections::HashSet<usize>,
    ad_pending: bool,
    cur_node: usize,
    view_lines: Vec<String>,
    view_y: Vec<f64>,
    view_fixed: Vec<bool>,
    view_y2: Vec<f64>,
    view_serial: Vec<usize>,
    line_serial: Vec<usize>,
    /// serials of the lines merged into a table row, by the serial of the row's first line
    row_extra: HashMap<usize, Vec<usize>>,
    hidden_in: HashMap<usize, u32>,
    next_serial: usize,
    cur_y2: f64,
    last_y2: f64,
    /// page language is Chinese: labels in Chinese
    zh: bool,
    fixed_depth: usize,
    cur_fixed: bool,
    /// nesting depth of reply / child containers (threaded comments)
    reply_depth: usize,
    cur_depth: usize,
    /// output line count when each open reply container was entered
    reply_stack: Vec<usize>,
    /// depth announced by an attribute on an empty element (indent spacer cell) for the next line
    pending_depth: Option<usize>,
    /// interactive elements emitted on the current line so far
    els_in_line: usize,
    /// (right edge, top, bottom) of the last text box added to the current line, so two inline
    /// pieces that the page lays out apart (CSS blocks, margins, flex gaps) don't get glued.
    prev_text: Option<(f64, f64, f64)>,
    cur_y: Option<f64>,
    last_y: f64,
    /// hrefs of the last few links, to drop duplicate links to the same destination
    recent_hrefs: Vec<String>,
    cur: String,
    prefix: String,
    /// non-whitespace plain (non-link) chars on the current line; >0 means we're mid-sentence
    plain: usize,
    has_password: bool,
    /// scheme://host of the page, stripped from same-origin absolute hrefs
    origin: String,
    regions: Vec<Region>,
    elements: Vec<Element>,
    /// element id attribute -> node
    ids: HashMap<&'a str, usize>,
    /// form control node -> the <label> node that names it
    label_of_control: HashMap<usize, usize>,
    /// visible upload area -> the hidden file input it stands for
    upload_zone: HashMap<usize, usize>,
    /// areas that say files can be dropped on them (no file input inside)
    drop_zone: std::collections::HashSet<usize>,
}

impl<'a> Ctx<'a> {
    fn new(snap: &'a Snapshot, doc: &'a Doc) -> Self {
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
        let mut clickable = vec![false; len];
        if let Some(c) = &n.is_clickable {
            for &i in &c.index {
                if let Some(s) = clickable.get_mut(i as usize) {
                    *s = true;
                }
            }
        }
        Self {
            st: &snap.strings,
            n,
            lay,
            layout: &doc.layout,
            first_child,
            next_sib,
            clickable,
            doc,
            lines: Vec::new(),
            line_y: Vec::new(),
            line_node: Vec::new(),
            node_now: 0,
            in_row: 0,
            in_editable: 0,
            ad_roots: Default::default(),
            ad_pending: false,
            cur_node: 0,
            view_lines: Vec::new(),
            view_y: Vec::new(),
            view_fixed: Vec::new(),
            view_y2: Vec::new(),
            view_serial: Vec::new(),
            line_serial: Vec::new(),
            row_extra: HashMap::new(),
            hidden_in: HashMap::new(),
            next_serial: 0,
            cur_y2: 0.0,
            last_y2: 0.0,
            zh: false,
            fixed_depth: 0,
            cur_fixed: false,
            reply_depth: 0,
            cur_depth: 0,
            reply_stack: Vec::new(),
            pending_depth: None,
            els_in_line: 0,
            prev_text: None,
            cur_y: None,
            last_y: 0.0,
            recent_hrefs: Vec::new(),
            cur: String::new(),
            prefix: String::new(),
            plain: 0,
            has_password: false,
            origin: {
                let u = snap.strings.get(doc.document_url.max(0) as usize).map_or("", |s| s.as_str());
                u.find("://")
                    .map(|k| u[k + 3..].find('/').map_or(u.len(), |e| k + 3 + e))
                    .map(|e| u[..e].to_string())
                    .unwrap_or_default()
            },
            regions: Vec::new(),
            elements: Vec::new(),
            ids: HashMap::new(),
            label_of_control: HashMap::new(),
            upload_zone: HashMap::new(),
            drop_zone: Default::default(),
        }
    }

    /// id attributes and <label> -> control links (by `for`, or the first control inside).
    fn index_labels(&mut self) {
        let len = self.n.node_type.len();
        let mut labels = Vec::new();
        for i in 0..len {
            if self.n.node_type[i] != 1 {
                continue;
            }
            if let Some(id) = self.attr(i, "id") {
                self.ids.entry(id).or_insert(i);
            }
            if self.name(i).eq_ignore_ascii_case("label") {
                labels.push(i);
            }
        }
        for l in labels {
            let target = match self.attr(l, "for") {
                Some(f) => self.ids.get(f).copied(),
                None => self.find_control(l),
            };
            if let Some(t) = target {
                self.label_of_control.entry(t).or_insert(l);
            }
        }
        self.index_upload_zones();
    }

    /// Upload areas. A file input is usually hidden and dressed up as an area ("click or drag a
    /// file here"): that area (its label, or the nearest visible ancestor) becomes the upload
    /// control. An area whose text invites dropping files but holds no file input is a drop zone.
    fn index_upload_zones(&mut self) {
        let len = self.n.node_type.len();
        for i in 0..len {
            if self.n.node_type[i] != 1 || !self.name(i).eq_ignore_ascii_case("input") {
                continue;
            }
            if !self.attr(i, "type").is_some_and(|t| t.eq_ignore_ascii_case("file")) || self.shown(i) {
                continue;
            }
            let zone = match self.label_of_control.get(&i) {
                Some(&l) if self.shown(l) => Some(l),
                _ => {
                    let mut p = self.n.parent_index[i];
                    let mut found = None;
                    for _ in 0..5 {
                        if p < 0 {
                            break;
                        }
                        let pu = p as usize;
                        if self.shown(pu) && !matches!(self.name(pu).to_ascii_lowercase().as_str(), "body" | "html" | "form") {
                            found = Some(pu);
                            break;
                        }
                        p = self.n.parent_index[pu];
                    }
                    found
                }
            };
            if let Some(z) = zone {
                self.upload_zone.entry(z).or_insert(i);
            }
        }
        // an invitation to drop files: "drop files here", "drag ... here", "拖到此处", "拖拽上传"
        const DRAG: &[&str] = &["drop", "drag", "拖到", "拖拽", "拖入", "拖放"];
        const FILE: &[&str] = &["file", "upload", "上传", "文件", "图片", "photo", "image"];
        for i in 0..len {
            if self.n.node_type[i] != 3 {
                continue;
            }
            let t = self.s(self.n.node_value[i]).to_lowercase();
            if t.len() > 300 || !DRAG.iter().any(|k| t.contains(k)) {
                continue;
            }
            let Some(&par) = self.n.parent_index.get(i) else { continue };
            if par < 0 {
                continue;
            }
            // the area: the nearest block ancestor of the sentence
            let mut z = par as usize;
            for _ in 0..3 {
                if is_block(&self.name(z).to_ascii_lowercase()) {
                    break;
                }
                match self.n.parent_index.get(z) {
                    Some(&p) if p >= 0 => z = p as usize,
                    _ => break,
                }
            }
            let mut text = String::new();
            self.collect_raw(z, &mut text);
            let text = text.to_lowercase();
            if !FILE.iter().any(|k| text.contains(k)) || text.chars().count() > 120 || !self.shown(z) {
                continue;
            }
            // an invitation, not prose: it says where ("here", "this area", "此处") and is not a
            // link, list item, heading or menu entry *about* dragging
            const WHERE: &[&str] = &["here", "this area", "to this", "into this", "此处", "这里", "此区域", "区域"];
            if !WHERE.iter().any(|k| text.contains(k)) {
                continue;
            }
            let mut a = z as i64;
            let mut prose = false;
            for _ in 0..4 {
                if a < 0 {
                    break;
                }
                let nm = self.name(a as usize).to_ascii_lowercase();
                if matches!(nm.as_str(), "a" | "li" | "nav" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "button") {
                    prose = true;
                    break;
                }
                a = self.n.parent_index[a as usize];
            }
            if prose {
                continue;
            }
            // inside (or around) an upload area with a file input: that one handles it
            if self.upload_zone.keys().any(|&u| u == z || self.is_ancestor(u, z) || self.is_ancestor(z, u)) {
                continue;
            }
            self.drop_zone.insert(z);
        }
    }

    fn find_control(&self, i: usize) -> Option<usize> {
        let mut c = self.first_child[i];
        while c >= 0 {
            let cu = c as usize;
            if self.n.node_type[cu] == 1 {
                let nm = self.name(cu);
                if ["input", "select", "textarea"].iter().any(|t| nm.eq_ignore_ascii_case(t)) {
                    return Some(cu);
                }
                if let Some(f) = self.find_control(cu) {
                    return Some(f);
                }
            }
            c = self.next_sib[cu];
        }
        None
    }

    fn is_ancestor(&self, a: usize, mut i: usize) -> bool {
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

    /// The visible name of a form control from the page (aria-labelledby, then <label>).
    fn field_name(&self, i: usize) -> Option<String> {
        if let Some(ids) = self.attr(i, "aria-labelledby") {
            let t: Vec<String> = ids
                .split_whitespace()
                .filter_map(|id| self.ids.get(id))
                .filter_map(|&n| self.label_of(n, MAX_LABEL, false))
                .filter(|s| !s.is_empty())
                .collect();
            if !t.is_empty() {
                return Some(t.join(" "));
            }
        }
        let l = *self.label_of_control.get(&i)?;
        self.label_of(l, MAX_LABEL, false).filter(|s| !s.is_empty())
    }

    /// ` label="…"` (when the name is not already right there in the line) plus state flags.
    fn field_extras(&self, i: usize) -> String {
        let mut s = String::new();
        if let Some(name) = self.field_name(i) {
            let wraps = self.label_of_control.get(&i).is_some_and(|&l| self.is_ancestor(l, i));
            if !wraps && !self.cur.contains(name.as_str()) && self.attr(i, "aria-label") != Some(name.as_str()) {
                s += &format!(" label={name:?}");
            }
        }
        s += &self.field_extras_flags(i);
        s
    }

    fn has_control_role(&self, i: usize) -> bool {
        matches!(
            self.attr(i, "role").unwrap_or(""),
            "button" | "link" | "checkbox" | "switch" | "radio" | "combobox" | "slider" | "textbox" | "searchbox" | "spinbutton"
        )
    }

    /// A selectable item of a list widget: a container holding these is a list, not one button.
    fn is_item(&self, i: usize) -> bool {
        let role = self.attr(i, "role").unwrap_or("");
        matches!(role, "option" | "menuitem" | "menuitemcheckbox" | "menuitemradio" | "treeitem" | "tab")
            || (role.is_empty() && (self.attr(i, "aria-selected").is_some() || self.class_part(i, "option")))
    }

    /// A transparent/hidden `role=combobox` inside a clickable box: the box is the select a
    /// human sees and clicks (the input only carries the ARIA).
    fn hidden_combobox_inside(&self, i: usize) -> bool {
        self.hidden_combobox(i).is_some()
    }

    fn hidden_combobox(&self, i: usize) -> Option<usize> {
        // (node, inside a transparent/hidden box)
        let mut stack = vec![(self.first_child[i], false)];
        let mut seen = 0;
        while let Some((c, hid)) = stack.pop() {
            if c < 0 || seen > 80 {
                continue;
            }
            seen += 1;
            let c = c as usize;
            let here = hid || self.hidden_subtree(c);
            if self.attr(c, "role") == Some("combobox") {
                return (here || !self.shown(c)).then_some(c);
            }
            stack.push((self.next_sib[c], hid));
            stack.push((self.first_child[c], here));
        }
        None
    }

    /// A small icon that removes/closes/clears what it sits in (a chosen tag's ×, a clear
    /// button), drawn without a button role: the word it stands for.
    fn dismiss_word(&self, i: usize) -> Option<&'static str> {
        let c = self.attr(i, "class")?;
        let word = c.split_ascii_whitespace().find_map(|t| {
            let parts: Vec<String> = t.split(['-', '_']).map(|x| x.to_ascii_lowercase()).collect();
            let last = parts.last()?.as_str();
            let w = parts.iter().rev().find_map(|x| match x.as_str() {
                "remove" | "delete" | "close" => Some("remove"),
                "clear" => Some("clear"),
                _ => None,
            })?;
            // the word itself, or "<word>-icon/-btn"; not states like "is-closed", "closable"
            let at_end = matches!(last, "remove" | "delete" | "close" | "clear" | "icon" | "btn" | "button");
            at_end.then_some(w)
        })?;
        let b = self.bounds(i)?;
        if b.len() < 4 || b[2] > 48.0 || b[3] > 48.0 || !self.shown(i) {
            return None;
        }
        Some(word)
    }

    fn has_dismiss_inside(&self, i: usize) -> bool {
        let mut stack = vec![self.first_child[i]];
        let mut seen = 0;
        while let Some(c) = stack.pop() {
            if c < 0 || seen > 200 {
                continue;
            }
            seen += 1;
            let c = c as usize;
            if self.dismiss_word(c).is_some() {
                return true;
            }
            stack.push(self.next_sib[c]);
            stack.push(self.first_child[c]);
        }
        false
    }

    /// The one hidden checkbox/radio inside a clickable box that has no other visible control:
    /// the site draws its own check mark, and the box is what a human clicks to choose it.
    fn hidden_choice(&self, i: usize) -> Option<usize> {
        let mut stack = vec![self.first_child[i]];
        let (mut seen, mut found) = (0, None);
        while let Some(c) = stack.pop() {
            if c < 0 {
                continue;
            }
            if seen > 80 {
                // too big to be a checkbox's own box: a page-sized container is not one choice
                return None;
            }
            seen += 1;
            let c = c as usize;
            stack.push(self.next_sib[c]);
            if self.n.node_type[c] != 1 {
                continue;
            }
            let name = self.name(c);
            let ty = self.attr(c, "type").unwrap_or("").to_ascii_lowercase();
            if name.eq_ignore_ascii_case("input") && (ty == "checkbox" || ty == "radio") && !self.shown(c) {
                if found.is_some() {
                    return None; // a group of choices, not one
                }
                found = Some(c);
                continue;
            }
            if (is_interactive_tag(name) || self.has_control_role(c) || self.is_editable(c)) && self.shown(c) {
                return None;
            }
            stack.push(self.first_child[c]);
        }
        found
    }

    /// A class token whose last part is `word` (`x-select-item-option`, `menu__option`,
    /// `is-selected`): how component libraries mark list options and their state without ARIA.
    fn class_part(&self, i: usize, word: &str) -> bool {
        self.attr(i, "class").is_some_and(|c| {
            c.split_ascii_whitespace().any(|t| t.rsplit(['-', '_']).next().is_some_and(|l| l.eq_ignore_ascii_case(word)))
        })
    }

    fn is_editable(&self, i: usize) -> bool {
        let own = matches!(self.attr(i, "contenteditable").map(|v| v.to_ascii_lowercase()).as_deref(), Some("" | "true" | "plaintext-only"));
        if !own {
            return false;
        }
        // only the outermost editable root is an element; its contents are ordinary text
        let mut p = self.n.parent_index.get(i).copied().unwrap_or(-1);
        while p >= 0 {
            if matches!(self.attr(p as usize, "contenteditable").map(|v| v.to_ascii_lowercase()).as_deref(), Some("" | "true" | "plaintext-only")) {
                return false;
            }
            p = self.n.parent_index.get(p as usize).copied().unwrap_or(-1);
        }
        true
    }

    fn label_of_control_rev(&self, label: usize) -> Option<usize> {
        match self.attr(label, "for") {
            Some(f) => self.ids.get(f).copied(),
            None => self.find_control(label),
        }
    }

    fn input_checked(&self, i: usize) -> bool {
        self.n.input_checked.as_ref().is_some_and(|c| c.index.contains(&(i as i64)))
    }

    /// Current value of an input / textarea (what the user or the AI typed, not the default).
    fn live_value(&self, i: usize) -> Option<String> {
        for iv in [&self.n.input_value, &self.n.text_value].into_iter().flatten() {
            if let Some(p) = iv.index.iter().position(|&x| x == i as i64) {
                return Some(self.s(iv.value[p]).to_string());
            }
        }
        None
    }

    /// State flags only (required / disabled / readonly / invalid).
    fn field_extras_flags(&self, i: usize) -> String {
        let on = |k: &str| self.attr(i, k).is_some();
        let aria = |k: &str| self.attr(i, k) == Some("true");
        let mut s = String::new();
        if on("required") || aria("aria-required") { s += " required" }
        if on("disabled") || aria("aria-disabled") { s += " disabled" }
        if on("readonly") || aria("aria-readonly") { s += " readonly" }
        if aria("aria-invalid") { s += " invalid" }
        s
    }

    /// ARIA widgets built from divs/spans: show what they are and their state.
    /// `marker`: the widget's content follows as its own text (so no name stands in for it).
    fn emit_widget(&mut self, i: usize, role: &str, label: &str, marker: bool) {
        let label = if label.is_empty() && !marker {
            self.attr(i, "aria-label").map(str::to_owned).or_else(|| self.field_name(i)).unwrap_or_default()
        } else {
            label.to_string()
        };
        let mut st = String::new();
        let a = |k: &str| self.attr(i, k).unwrap_or("");
        let (kind, shown): (&'static str, &str) = match role {
            "checkbox" | "switch" | "radio" | "menuitemcheckbox" | "menuitemradio" => {
                match a("aria-checked") {
                    "true" => st += " checked",
                    "mixed" => st += " mixed",
                    _ => {}
                }
                ("toggle", role)
            }
            "combobox" => {
                if a("aria-expanded") == "true" { st += " (open)" }
                ("combobox", "combobox")
            }
            "option" => {
                if a("aria-selected") == "true" || a("aria-checked") == "true" || (a("aria-selected").is_empty() && self.class_part(i, "selected")) {
                    st += " (selected)"
                }
                ("option", "option")
            }
            "slider" | "spinbutton" => {
                let v = if a("aria-valuetext").is_empty() { a("aria-valuenow") } else { a("aria-valuetext") };
                if !v.is_empty() { st += &format!(" value={v:?}") }
                let (lo, hi) = (a("aria-valuemin"), a("aria-valuemax"));
                if !lo.is_empty() && !hi.is_empty() { st += &format!(" range={lo}..{hi}") }
                ("slider", role)
            }
            _ => ("editable", "textbox"),
        };
        // the visible name if it is not the widget's own text and not already in the line
        let mut extras = String::new();
        if let Some(n) = self.field_name(i).or_else(|| self.attr(i, "aria-label").map(str::to_owned)) {
            if n != label && !self.cur.contains(n.as_str()) {
                extras += &format!(" label={n:?}");
            }
        }
        extras += &self.field_extras_flags(i);
        if role == "combobox" {
            if let Some(c) = self.hidden_combobox(i) {
                for f in self.field_extras_flags(c).split_whitespace() {
                    if f != "readonly" && !extras.split_whitespace().any(|e| e == f) {
                        extras += &format!(" {f}");
                    }
                }
            }
        }
        let id = self.add_element(i, kind, &label);
        let body = if label.is_empty() { String::new() } else { format!(": {label}") };
        self.put(&format!(" [{id} {shown}{extras}{body}{st}] "));
    }

    /// A rendered control a human can see (not display:none / invisible / a 1px hidden box).
    fn shown(&self, i: usize) -> bool {
        if !self.has_layout(i) || self.hidden_subtree(i) || self.style(i, 0) == "hidden" {
            return false;
        }
        self.bounds(i).is_some_and(|b| b.len() >= 4 && b[2] > 2.0 && b[3] > 2.0)
    }

    fn s(&self, i: i64) -> &'a str {
        if i < 0 { "" } else { self.st.get(i as usize).map_or("", |s| s.as_str()) }
    }

    fn name(&self, i: usize) -> &'a str {
        self.s(self.n.node_name[i])
    }

    fn attr(&self, i: usize, key: &str) -> Option<&'a str> {
        let a = self.n.attributes.get(i)?;
        a.chunks_exact(2)
            .find(|p| self.s(p[0]).eq_ignore_ascii_case(key))
            .map(|p| self.s(p[1]))
    }

    fn has_layout(&self, i: usize) -> bool {
        self.lay[i] >= 0
    }

    fn bounds(&self, i: usize) -> Option<&'a [f64]> {
        let li = self.lay[i];
        if li < 0 { return None }
        self.layout.bounds.get(li as usize).map(|b| b.as_slice())
    }

    fn style(&self, i: usize, k: usize) -> &'a str {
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
    fn hidden_subtree(&self, i: usize) -> bool {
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

    fn text_visible(&self, i: usize) -> bool {
        if !self.has_layout(i) { return false }
        if self.style(i, 0) == "hidden" || self.style(i, 0) == "collapse" { return false }
        let fs = self.style(i, 2);
        if fs == "0px" { return false }
        true
    }

    // ----- line building -----

    fn flush(&mut self) {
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
    fn put(&mut self, s: &str) {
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

    fn push_text(&mut self, raw: &str) {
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

    fn add_element(&mut self, i: usize, kind: &'static str, label: &str) -> u32 {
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

    // ----- text collection (for labels) -----

    /// Visible text under `i`. Returns false if it hit `limit` chars or nested interactive.
    fn collect(&self, i: usize, out: &mut String, limit: usize, strict: bool) -> bool {
        match self.n.node_type[i] {
            3 => {
                if self.text_visible(i) {
                    let v = self.s(self.n.node_value[i]);
                    let lbl = if is_count(v) { self.number_label(self.n.parent_index[i]) } else { None };
                    let lead = v.starts_with(char::is_whitespace);
                    for (k, w) in v.split_whitespace().chain(lbl).enumerate() {
                        // Chinese/Japanese text has no spaces: a highlighted word in its own tag
                        // (<strong>天气</strong>预报) joins its neighbours
                        let joined = k == 0
                            && !lead
                            && out.chars().last().is_some_and(is_cjk)
                            && w.chars().next().is_some_and(is_cjk);
                        if !out.is_empty() && !out.ends_with(' ') && !joined {
                            out.push(' ');
                        }
                        out.push_str(w);
                    }
                    if out.chars().count() > limit {
                        return false;
                    }
                }
                true
            }
            1 => {
                let name = self.name(i);
                if is_skipped(name) || self.hidden_subtree(i) {
                    return true;
                }
                if strict && (is_interactive_tag(name) || self.is_item(i) || self.has_control_role(i) || self.is_editable(i)) {
                    return false;
                }
                if name.eq_ignore_ascii_case("img") {
                    if let Some(alt) = self.attr(i, "alt") {
                        if !alt.trim().is_empty() && self.has_layout(i) {
                            sep(out);
                            out.push_str(alt.trim());
                            sep(out);
                        }
                    }
                    return true;
                }
                // block-level parts of a label (cover / title / stats) are separate facts
                let lname = name.to_ascii_lowercase();
                let block = is_block(&lname) || matches!(lname.as_str(), "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
                if block {
                    sep(out);
                }
                let mut c = self.first_child[i];
                while c >= 0 {
                    if !self.collect(c as usize, out, limit, strict) {
                        return false;
                    }
                    c = self.next_sib[c as usize];
                }
                if block {
                    sep(out);
                }
                true
            }
            _ => true,
        }
    }

    fn label_of(&self, i: usize, limit: usize, strict: bool) -> Option<String> {
        let mut out = String::new();
        // strict: the element itself may be a widget (an option); only what is inside it counts
        let complete = if strict {
            let mut c = self.first_child[i];
            let mut ok = true;
            while c >= 0 && ok {
                ok = self.collect(c as usize, &mut out, limit, true);
                c = self.next_sib[c as usize];
            }
            ok
        } else {
            self.collect(i, &mut out, limit, false)
        };
        if !complete {
            if strict { return None }
            out = out.chars().take(limit).collect();
            out.push('…');
        }
        let out = out.trim().trim_start_matches(SEP.trim()).trim_end_matches(SEP.trim()).trim().to_string();
        if out.is_empty() {
            for k in ["aria-label", "title", "alt", "placeholder", "value", "name"] {
                if let Some(v) = self.attr(i, k) {
                    if !v.trim().is_empty() {
                        return Some(v.trim().chars().take(limit).collect());
                    }
                }
            }
        }
        Some(out)
    }

    // ----- main walk -----

    fn run(mut self) -> Reformed {
        let node_count = self.n.node_type.len();
        self.ad_roots = self.find_ad_roots();
        self.zh = self.page_is_zh();
        self.index_labels();
        if node_count > 0 {
            self.walk(0);
        }
        self.flush();
        let title = self.s(self.doc.title).to_string();
        let url = self.s(self.doc.document_url).to_string();
        let text = self.lines.join("\n");
        let challenge = self.detect_challenge(&title, &url, &text);
        self.tabulate();
        self.fold_lists();
        let text = self.lines.join("\n");
        Reformed { title, url, text, lines: self.lines, line_y: self.line_y, view_lines: self.view_lines, view_y: self.view_y, view_fixed: self.view_fixed, view_y2: self.view_y2, view_serial: self.view_serial, hidden_in: self.hidden_in, regions: self.regions, challenge, has_password: self.has_password, elements: self.elements, node_count }
    }

    fn walk_children(&mut self, i: usize) {
        let mut c = self.first_child[i];
        while c >= 0 {
            self.walk(c as usize);
            c = self.next_sib[c as usize];
        }
    }

    fn walk(&mut self, i: usize) {
        self.node_now = i;
        if let Some(b) = self.bounds(i) {
            if b.len() >= 2 {
                self.last_y = b[1];
                if b.len() >= 4 {
                    self.last_y2 = b[1] + b[3];
                }
            }
        }
        match self.n.node_type[i] {
            9 | 11 => self.walk_children(i), // document / fragment
            3 => {
                if self.text_visible(i) {
                    let v = self.s(self.n.node_value[i]);
                    // Layout, not markup, decides whether two pieces touch: if this text sits
                    // below or clearly right of the previous one, keep them apart.
                    if !v.trim().is_empty() {
                        if let Some(b) = self.bounds(i).filter(|b| b.len() >= 4 && b[2] > 0.0) {
                            if let Some((right, top, bottom)) = self.prev_text {
                                let stacked = b[1] >= bottom - 1.0 && b[1] > top + 1.0;
                                let gap = b[0] - right > 1.5;
                                if (stacked || gap)
                                    && !self.cur.is_empty()
                                    && !self.cur.ends_with(' ')
                                    && !v.starts_with(char::is_whitespace)
                                {
                                    self.cur.push(' ');
                                }
                            }
                            self.prev_text = Some((b[0] + b[2], b[1], b[1] + b[3]));
                        }
                    }
                    match is_count(v).then(|| self.number_label(self.n.parent_index[i])).flatten() {
                        Some(lbl) => {
                            let lead = if v.starts_with(char::is_whitespace) { " " } else { "" };
                            let tail = if v.ends_with(char::is_whitespace) { " " } else { "" };
                            self.push_text(&format!("{lead}{} {lbl}{tail}", v.trim()));
                        }
                        None => self.push_text(v),
                    }
                }
            }
            1 => self.walk_element(i),
            _ => {}
        }
    }

    fn walk_element(&mut self, i: usize) {
        let raw = self.name(i);
        if raw.starts_with("::") {
            // a clearfix (`content:"."; visibility:hidden; height:0`) generates text nobody sees
            let unseen = self.style(i, 0) == "hidden" || self.bounds(i).is_some_and(|b| b.len() >= 4 && b[3] <= 0.5);
            if (raw == "::before" || raw == "::after") && self.has_layout(i) && !unseen {
                if let Some(t) = self.pseudo_text(i) {
                    let t = t.trim().trim_matches('"');
                    if !t.is_empty() {
                        self.push_text(&format!(" {t} "));
                    }
                }
            }
            return;
        }
        // Only a *short* fixed/sticky box repeats on every screen (headers, toolbars, small
        // sidebars). Whole content columns are often sticky too, but they scroll like normal text.
        if let Some(d) = self.depth_attr(i) {
            if !self.has_text(i) {
                // an empty spacer that carries the depth (indent cells): applies to the line it starts
                if self.cur.trim().is_empty() {
                    self.pending_depth = Some(d);
                } else {
                    self.cur_depth = d;
                }
            } else {
                // a container that states its own level: everything inside is at that depth
                if !self.cur.trim().is_empty() {
                    self.flush();
                }
                let saved = std::mem::replace(&mut self.reply_depth, d);
                self.walk_element_reply(i);
                if !self.cur.trim().is_empty() {
                    self.flush();
                }
                self.reply_depth = saved;
                return;
            }
        }
        self.walk_element_reply(i);
    }

    fn walk_element_reply(&mut self, i: usize) {
        if self.is_reply_container(i) {
            if !self.cur.trim().is_empty() {
                self.flush();
            }
            // a reply container directly wrapping another (nothing emitted in between) is one level
            let wrapper = self.reply_stack.last().is_some_and(|&n| n == self.lines.len());
            if !wrapper {
                self.reply_depth += 1;
            }
            self.reply_stack.push(self.lines.len());
            self.walk_element_pos(i);
            if !self.cur.trim().is_empty() {
                self.flush();
            }
            self.reply_stack.pop();
            if !wrapper {
                self.reply_depth -= 1;
            }
            return;
        }
        self.walk_element_pos(i);
    }

    fn walk_element_pos(&mut self, i: usize) {
        let pos = self.style(i, 3);
        let short = self.bounds(i).is_some_and(|b| b.len() >= 4 && b[3] <= PINNED_MAX_H);
        if (pos == "fixed" || pos == "sticky") && short {
            self.fixed_depth += 1;
            self.walk_element_ad(i);
            self.fixed_depth -= 1;
            return;
        }
        self.walk_element_ad(i);
    }

    fn walk_element_ad(&mut self, i: usize) {
        if self.ad_roots.contains(&i) && !self.hidden_subtree(i) {
            let lines_before = self.lines.len();
            if !self.cur.trim().is_empty() {
                self.flush();
            }
            self.ad_pending = true;
            self.walk_element_inner(i);
            self.ad_pending = false;
            let _ = lines_before;
            return;
        }
        self.walk_element_inner(i);
    }

    fn walk_element_inner(&mut self, i: usize) {
        let name = self.name(i).to_ascii_lowercase();
        let name = name.as_str();
        if matches!(name, "iframe" | "canvas" | "object" | "embed") {
            self.embedded(i, name);
            return;
        }
        if is_skipped(name) || self.hidden_subtree(i) {
            return;
        }
        let laid_out = self.has_layout(i);

        // ---- upload areas (a hidden file input dressed up as an area, or a drop target) ----
        if let Some(&input) = self.upload_zone.get(&i) {
            let extras = self.field_extras_flags(input);
            let multi = if self.attr(input, "multiple").is_some() { " multiple" } else { "" };
            let accept = self.attr(input, "accept").filter(|a| !a.is_empty()).map(|a| format!(" accept={a:?}")).unwrap_or_default();
            let files = self.live_value(input).filter(|v| !v.is_empty()).map(|v| format!(" value={v:?}")).unwrap_or_default();
            let id = self.add_element(input, "upload", "");
            self.put(&format!(" [{id} upload{multi}{accept}{extras}{files}] "));
            self.walk_children(i);
            return;
        }
        if self.drop_zone.contains(&i) {
            let id = self.add_element(i, "dropzone", "");
            self.put(&format!(" [{id} dropzone] "));
            self.walk_children(i);
            return;
        }

        // ---- interactive elements (must be rendered; not the content of an editor) ----
        if laid_out && self.in_editable == 0 {
            match name {
                "a" => {
                    if let Some(href) = self.attr(i, "href") {
                        let label = self.label_of(i, MAX_LABEL, false).unwrap_or_default();
                        if !href.starts_with("javascript:") && !label.is_empty()
                        {
                            // citation markers like "[ 12 ]" -> "#cite_note-..": pure noise
                            if label.starts_with('[') && label.ends_with(']') && href.starts_with('#') {
                                return;
                            }
                            let href = match href.strip_prefix(self.origin.as_str()) {
                                Some(rest) if !self.origin.is_empty() => if rest.is_empty() { "/" } else { rest },
                                _ => href,
                            };
                            // identity of the destination = the full target, before any shortening
                            let full_href = href.to_string();
                            // Long targets (tracking params, hashes) cost a lot and the id works for
                            // click anyway: keep the path, drop a long query, mark the cut with "…".
                            let href: String = if href.chars().count() <= MAX_HREF {
                                href.to_string()
                            } else if let Some(q) = href.find('?').filter(|&q| q >= 4) {
                                let mut h: String = href[..q].chars().take(MAX_HREF).collect();
                                h.push_str("?…");
                                h
                            } else {
                                let mut h: String = href.chars().take(MAX_HREF).collect();
                                h.push('…');
                                h
                            };
                            // same destination as a link just emitted (thumbnail + title, icon + text):
                            // keep the words, drop the duplicate id/href
                            if full_href.len() > 1 && !full_href.starts_with('#') && self.recent_hrefs.contains(&full_href) {
                                if !self.cur.trim_end().ends_with(label.as_str()) {
                                    self.put(&format!(" {label} "));
                                }
                                return;
                            }
                            self.recent_hrefs.push(full_href);
                            if self.recent_hrefs.len() > 3 {
                                self.recent_hrefs.remove(0);
                            }
                            let id = self.add_element(i, "link", &label);
                            // the URL helps for a line's leading link (titles, nav rows); later links in
                            // the same line (author lists, inline references) keep only their id
                            if self.plain == 0 && self.els_in_line <= 1 {
                                self.put(&format!(" [{id} {label}]({href}) "));
                            } else {
                                self.put(&format!(" [{id} {label}] "));
                            }
                            return;
                        }
                    }
                }
                "button" => {
                    let mut label = self.label_of(i, MAX_LABEL, false).unwrap_or_default();
                    if is_count(&label) {
                        if let Some(l) = self.number_label(i as i64) {
                            label = format!("{label} {l}");
                        }
                    }
                    let id = self.add_element(i, "button", &label);
                    self.put(&format!(" [{id} button: {label}] "));
                    return;
                }
                "input" => {
                    self.emit_input(i);
                    return;
                }
                "textarea" => {
                    let nm = self.attr(i, "name").unwrap_or("");
                    let ph = self.attr(i, "placeholder").unwrap_or("");
                    let aria = self.attr(i, "aria-label").unwrap_or("");
                    let val = self.live_value(i).unwrap_or_default();
                    let extras = self.field_extras(i);
                    let id = self.add_element(i, "textarea", nm);
                    let mut s = format!(" [{id} textarea");
                    if !nm.is_empty() { s += &format!(" name={nm:?}") }
                    if !aria.is_empty() { s += &format!(" label={aria:?}") }
                    if !ph.is_empty() { s += &format!(" placeholder={ph:?}") }
                    s += &extras;
                    if !val.is_empty() { s += &format!(" value={val:?}") }
                    s += "] ";
                    self.put(&s);
                    return;
                }
                "label" => {
                    // A label is the name of its control, not a control of its own, unless the
                    // control itself is hidden (custom-styled checkboxes): then the label is what
                    // a human clicks, so it becomes the toggle.
                    if let Some(c) = self.label_of_control_rev(i) {
                        let ty = self.attr(c, "type").unwrap_or("").to_ascii_lowercase();
                        if (ty == "checkbox" || ty == "radio") && !self.shown(c) {
                            if let Some(label) = self.label_of(i, MAX_CLICK_LABEL, false).filter(|l| !l.is_empty()) {
                                let checked = self.input_checked(c);
                                let extras = self.field_extras_flags(c);
                                let id = self.add_element(i, "toggle", &label);
                                self.put(&format!(" [{id} toggle {ty}: {label}{}{extras}] ", if checked { " checked" } else { "" }));
                                return;
                            }
                        }
                    }
                    self.walk_children(i);
                    return;
                }
                "select" => {
                    self.emit_select(i);
                    return;
                }
                "img" => {
                    if let Some(alt) = self.attr(i, "alt") {
                        let alt = alt.trim();
                        if !alt.is_empty() {
                            self.put(&format!(" [img: {alt}] "));
                        }
                    }
                    return;
                }
                _ => {}
            }
            // rich-text editor / contenteditable: an element to type into; its content stays text
            if self.is_editable(i) {
                let name_ = self.attr(i, "aria-label").map(str::to_owned).or_else(|| self.field_name(i));
                let extras = self.field_extras_flags(i);
                let id = self.add_element(i, "editable", name_.as_deref().unwrap_or(""));
                let label = name_.map(|n| format!(" label={n:?}")).unwrap_or_default();
                let ph = self.attr(i, "aria-placeholder").or_else(|| self.attr(i, "data-placeholder"));
                let ph = ph.map(|p| format!(" placeholder={p:?}")).unwrap_or_default();
                self.put(&format!(" [{id} editable{label}{ph}{extras}] "));
                self.in_editable += 1;
                self.walk_children(i);
                self.in_editable -= 1;
                return;
            }
            // generic clickable (div/span with handler or ARIA role)
            let role = self.attr(i, "role").unwrap_or("");
            // items of a component-library list mark selection without a role
            let role = if role.is_empty() && (self.attr(i, "aria-selected").is_some() || self.class_part(i, "option")) {
                "option"
            } else {
                role
            };
            let widget = matches!(
                role,
                "checkbox" | "switch" | "radio" | "menuitemcheckbox" | "menuitemradio" | "combobox" | "option"
                    | "slider" | "spinbutton" | "textbox" | "searchbox"
            );
            // screen-reader-only copies of a list (0-size boxes) are not what a human clicks
            if role == "option" && !self.shown(i) {
                return;
            }
            let aria_btn = widget || matches!(role, "button" | "link" | "tab" | "menuitem");
            if widget {
                if let Some(label) = self.label_of(i, MAX_CLICK_LABEL, true) {
                    self.emit_widget(i, role, &label, false);
                } else {
                    // it holds controls of its own (chosen tags with remove buttons): show the
                    // widget, then its content with those controls
                    self.emit_widget(i, role, "", true);
                    self.walk_children(i);
                }
                return;
            }
            if !aria_btn {
                if let Some(word) = self.dismiss_word(i) {
                    let label = match self.attr(i, "aria-label").or_else(|| self.attr(i, "title")).filter(|a| !a.trim().is_empty()) {
                        Some(a) => a.trim().to_string(),
                        None => {
                            // what it removes: the text of the tag it sits in
                            let p = self.n.parent_index[i];
                            let what = if p >= 0 { self.label_of(p as usize, 40, false).unwrap_or_default() } else { String::new() };
                            let what: String = what.chars().filter(|c| !matches!(c, '×' | '✕' | '✖' | '⨯')).collect();
                            let what = what.trim();
                            if word == "remove" && !what.is_empty() { format!("remove {what}") } else { word.to_string() }
                        }
                    };
                    let id = self.add_element(i, "click", &label);
                    self.put(&format!(" [{id} click: {label} ×] "));
                    return;
                }
            }
            if self.clickable[i] && !aria_btn && self.hidden_combobox_inside(i) {
                if self.has_dismiss_inside(i) {
                    // chosen tags with their × inside: the box, then the tags and their buttons
                    self.emit_widget(i, "combobox", "", true);
                    self.walk_children(i);
                } else {
                    let label = self.label_of(i, MAX_CLICK_LABEL, false).unwrap_or_default();
                    let label = label.trim().to_string();
                    self.emit_widget(i, "combobox", &label, false);
                }
                return;
            }
            // a custom-drawn checkbox/radio: the clickable box around a hidden native input
            if self.clickable[i] && !aria_btn && !matches!(name, "body" | "html") {
                if let Some(c) = self.hidden_choice(i) {
                    let label = self.label_of(i, MAX_CLICK_LABEL, false).unwrap_or_default();
                    let label = label.trim().to_string();
                    if !label.is_empty() {
                        let ty = self.attr(c, "type").unwrap_or("").to_ascii_lowercase();
                        let checked = if self.input_checked(c) { " checked" } else { "" };
                        let extras = self.field_extras_flags(c);
                        let id = self.add_element(i, "toggle", &label);
                        self.put(&format!(" [{id} toggle {ty}: {label}{checked}{extras}] "));
                        return;
                    }
                }
            }
            if self.clickable[i] || aria_btn {
                if let Some(label) = self.label_of(i, MAX_CLICK_LABEL, true) {
                    if !label.is_empty() && !matches!(name, "body" | "html") {
                        let label = if !label.chars().any(char::is_alphanumeric) {
                            match self.attr(i, "aria-label").or_else(|| self.attr(i, "title")).filter(|a| !a.trim().is_empty()) {
                                Some(a) => format!("{} {label}", a.trim()),
                                None => label,
                            }
                        } else {
                            label
                        };
                        let label = if role == "tab" && self.attr(i, "aria-selected") == Some("true") {
                            format!("{label} (selected)")
                        } else if self.attr(i, "aria-pressed") == Some("true") {
                            format!("{label} (pressed)")
                        } else {
                            label
                        };
                        let id = self.add_element(i, "click", &label);
                        // a clickable block (card, list row) is still a block: its own line
                        let block = self.in_row == 0 && (is_block(name) || name == "li");
                        if block {
                            self.flush();
                        }
                        self.put(&format!(" [{id} click: {label}] "));
                        if block {
                            self.flush();
                        }
                        return;
                    }
                }
            }
        }

        // ---- collapsible landmarks ----
        let role = self.attr(i, "role").unwrap_or("");
        if matches!(name, "nav" | "aside" | "footer")
            || matches!(role, "navigation" | "complementary" | "contentinfo")
        {
            self.region(i, name, role);
            return;
        }

        // ---- structure ----
        // Inside a table row, a row is one line: blocks, list items and breaks inside cells only
        // separate words, so a row never explodes into one line per cell.
        if self.in_row > 0 && name != "tr" && name != "table" {
            if matches!(name, "td" | "th") {
                if !self.cur.is_empty() && !self.cur.ends_with("| ") {
                    self.put(" | ");
                }
            } else if name == "br" || is_block(name) || name == "li" {
                self.push_text(" ");
            }
            self.walk_children(i);
            return;
        }
        match name {
            "tr" => {
                self.flush();
                self.in_row += 1;
                self.walk_children(i);
                self.in_row -= 1;
                self.flush();
            }
            "table" => {
                // a nested table resets row mode for its own rows
                let saved = std::mem::replace(&mut self.in_row, 0);
                self.flush();
                self.walk_children(i);
                self.flush();
                self.in_row = saved;
            }
            "br" => self.flush(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                let lvl = (name.as_bytes()[1] - b'0') as usize;
                self.prefix = format!("{} ", "#".repeat(lvl));
                self.walk_children(i);
                self.flush();
                self.prefix.clear();
            }
            "li" => {
                self.flush();
                self.prefix = "- ".into();
                self.walk_children(i);
                self.flush();
                self.prefix.clear();
            }
            "td" | "th" => {
                if !self.cur.is_empty() && !self.cur.ends_with("| ") {
                    self.cur.push_str(" | ");
                }
                self.walk_children(i);
            }
            _ if is_block(name) => {
                self.flush();
                self.walk_children(i);
                self.flush();
            }
            _ => self.walk_children(i),
        }
    }

    /// Heuristic: does this page ask for human verification? Never tries to solve it.
    fn detect_challenge(&self, title: &str, url: &str, text: &str) -> Option<String> {
        // specific enough to trust at any page length
        const STRONG: &[&str] = &[
            "just a moment", "attention required", "verify you are human", "are you a robot",
            "robot check", "pardon our interruption", "ds_svcp", "cdn-cgi/challenge",
            "challenge-platform", "安全验证", "人机验证", "请完成验证", "滑动验证",
        ];
        // generic words: only count when the page is short (an article *about* captchas is not one)
        const WEAK_HEAD: &[&str] = &["captcha", "security check", "unusual traffic", "验证码", "身份验证"];
        const BODY: &[&str] = &[
            "verify you are human", "verify you're human", "not a robot", "complete the following challenge",
            "bots use", "unusual traffic", "captcha", "are you a human", "confirm you are human",
            "checking your browser", "enable javascript and cookies to continue", "press & hold",
            "请完成安全验证", "拖动滑块", "点击验证", "向右滑动", "完成验证", "安全验证",
        ];
        const WIDGET: &[&str] = &["recaptcha", "hcaptcha", "h-captcha", "turnstile", "geetest", "px-captcha", "captcha-container"];

        let head = format!("{} {}", title, url).to_lowercase();
        if let Some(k) = STRONG.iter().find(|k| head.contains(*k)) {
            return Some(format!("title/url matches {k:?}"));
        }
        if text.chars().count() >= 1500 {
            return None; // a long, real page that merely mentions captchas / has an invisible badge
        }
        if let Some(k) = WEAK_HEAD.iter().find(|k| head.contains(*k)) {
            return Some(format!("short page, title/url matches {k:?}"));
        }
        let body: String = text.chars().take(1500).collect::<String>().to_lowercase();
        if let Some(k) = BODY.iter().find(|k| body.contains(*k)) {
            return Some(format!("short page containing {k:?}"));
        }
        // a near-empty page that says the site refuses this browser (risk control, rate limit):
        // only on very short pages, where nothing else is there to read
        const BLOCK: &[&str] = &[
            "页面异常", "访问异常", "访问过于频繁", "请求过于频繁", "访问频繁", "操作频繁", "网络环境异常",
            "too many requests", "access denied", "request blocked", "temporarily blocked", "rate limit",
        ];
        if text.chars().count() < 400 {
            if let Some(k) = BLOCK.iter().find(|k| body.contains(*k)) {
                return Some(format!("near-empty page saying {k:?}: the site is refusing this browser"));
            }
        }
        for (i, attrs) in self.n.attributes.iter().enumerate() {
            if self.n.node_type.get(i) != Some(&1) {
                continue;
            }
            for p in attrs.chunks_exact(2) {
                if matches!(self.s(p[0]), "class" | "id" | "src" | "data-sitekey") {
                    let v = self.s(p[1]);
                    if let Some(k) = WIDGET.iter().find(|k| v.contains(*k)) {
                        return Some(format!("short page with {k} widget"));
                    }
                }
            }
        }
        None
    }

    /// Walk a landmark; if it is big, replace it with a one-line placeholder and keep the text aside.
    fn region(&mut self, i: usize, name: &str, role: &str) {
        self.flush();
        let (start, el_start) = (self.lines.len(), self.elements.len());
        self.walk_children(i);
        self.flush();
        let seg: Vec<String> = self.lines.drain(start..).collect();
        let seg_y: Vec<f64> = self.line_y.drain(start..).collect();
        let seg_n: Vec<usize> = self.line_node.drain(start..).collect();
        let seg_s: Vec<usize> = self.line_serial.drain(start..).collect();
        let chars: usize = seg.iter().map(|l| l.len()).sum();
        let (mut links, mut buttons, mut inputs) = (0, 0, 0);
        for e in &self.elements[el_start..] {
            match e.kind {
                "link" => links += 1,
                "button" | "click" => buttons += 1,
                _ => inputs += 1,
            }
        }
        if chars < 300 && links + buttons + inputs < 6 {
            self.lines.extend(seg); // small: keep inline
            self.line_y.extend(seg_y);
            self.line_node.extend(seg_n);
            self.line_serial.extend(seg_s);
            return;
        }
        let kind = if role.is_empty() { name } else { role };
        let label = self
            .attr(i, "aria-label")
            .map(|l| l.trim().chars().take(40).collect::<String>())
            .unwrap_or_default();
        let id = self.regions.len() as u32 + 1;
        let mut parts = Vec::new();
        if links > 0 { parts.push(format!("{links} links")) }
        if buttons > 0 { parts.push(format!("{buttons} buttons")) }
        if inputs > 0 { parts.push(format!("{inputs} inputs")) }
        let lab = if label.is_empty() { String::new() } else { format!(" {label:?}") };
        self.lines.push(format!("[+ {kind}{lab}: {} - expand region {id}]", parts.join(", ")));
        self.line_y.push(seg_y.first().copied().unwrap_or(self.last_y));
        self.line_node.push(i);
        self.line_serial.push(usize::MAX);
        for s in seg_s {
            self.hidden_in.insert(s, id);
        }
        self.regions.push(Region { id, kind: kind.to_string(), label, lines: seg });
    }

    fn emit_input(&mut self, i: usize) {
        let ty = self.attr(i, "type").unwrap_or("text").to_ascii_lowercase();
        if ty == "hidden" {
            return;
        }
        if ty == "password" {
            self.has_password = true;
        }
        let nm = self.attr(i, "name").unwrap_or("");
        let ph = self.attr(i, "placeholder").unwrap_or("");
        let aria = self.attr(i, "aria-label").unwrap_or("");
        let val = self.live_value(i).unwrap_or_else(|| self.attr(i, "value").unwrap_or("").to_string());
        let checked = self.input_checked(i);
        let extras = self.field_extras(i);
        // an input that is really a dropdown (component-library selects, autocompletes)
        let combo = self.attr(i, "role") == Some("combobox");
        let kind = match ty.as_str() {
            "submit" | "button" | "reset" | "image" => "button",
            "checkbox" | "radio" => "toggle",
            _ if combo => "combobox",
            _ => "input",
        };
        let id = self.add_element(i, kind, if !nm.is_empty() { nm } else { ph });
        let mut s = if combo { format!(" [{id} combobox") } else { format!(" [{id} {kind} {ty}") };
        if !nm.is_empty() { s += &format!(" name={nm:?}") }
        if !aria.is_empty() { s += &format!(" label={aria:?}") }
        if !ph.is_empty() { s += &format!(" placeholder={ph:?}") }
        if ty == "range" {
            let (lo, hi) = (self.attr(i, "min").unwrap_or("0"), self.attr(i, "max").unwrap_or("100"));
            s += &format!(" range={lo}..{hi}");
        }
        // a pick-only dropdown is "readonly" for typing, not for choosing: the flag would mislead
        s += &if combo { extras.replace(" readonly", "") } else { extras };
        if combo && self.attr(i, "aria-expanded") == Some("true") {
            s += " (open)";
        }
        if kind == "toggle" {
            if checked { s += " checked" }
        } else if !val.is_empty() {
            s += &format!(" value={val:?}");
        }
        s += "] ";
        self.put(&s);
    }

    fn emit_select(&mut self, i: usize) {
        let nm = self.attr(i, "name").unwrap_or("");
        let mut opts = Vec::new();
        let mut stack = vec![self.first_child[i]];
        while let Some(mut c) = stack.pop() {
            while c >= 0 {
                let cu = c as usize;
                if self.n.node_type[cu] == 1 {
                    let nn = self.name(cu);
                    if nn.eq_ignore_ascii_case("option") {
                        let mut t = String::new();
                        self.collect_raw(cu, &mut t);
                        let sel = match &self.n.option_selected {
                            Some(os) => os.index.contains(&(cu as i64)),
                            None => self.attr(cu, "selected").is_some(),
                        };
                        opts.push(format!("{}{}", if sel { "*" } else { "" }, t.trim()));
                    } else if nn.eq_ignore_ascii_case("optgroup") {
                        stack.push(self.first_child[cu]);
                    }
                }
                c = self.next_sib[cu];
            }
        }
        let extras = self.field_extras(i);
        let multi = if self.attr(i, "multiple").is_some() { " multiple" } else { "" };
        let id = self.add_element(i, "select", nm);
        self.put(&format!(" [{id} select name={nm:?}{multi}{extras}: {}] ", opts.join(" | ")));
    }

    /// Text of a subtree ignoring layout (options have no layout boxes).
    fn collect_raw(&self, i: usize, out: &mut String) {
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
}

/// Repeated short items (episode lists, tag clouds, tiny-cell tables) cost a lot and rarely matter.
/// Fold them by DOM *structure*: only a run of lines that come from sibling elements of one parent
/// that share a tag+class signature counts as a list, so neighbouring content (a different
/// container) is never swallowed. Long items (search results, posts, comments) are left alone.
const FOLD_MIN_ITEMS: usize = 24; // siblings with the same signature before a parent counts as a list
const FOLD_MAX_ITEM_CHARS: usize = 60; // average chars per item: "short"
const FOLD_KEEP_ITEMS: usize = 3; // sample items left visible

// ---------- repeated cards -> table rows ----------
// A list of same-shaped cards (flights, products, search results) is emitted as one block of lines
// per card. Here each card becomes ONE line, cells joined by " | ", so a price and the button that
// books it sit on the same line. Nothing is dropped except cells that are identical in every row
// (and carry no element), which are stated once above the rows. Structure only; no site rules.

const CELL_SEP: &str = " | ";
const ROW_MIN: usize = 3; // same-shaped siblings before they count as rows
const ROW_MAX_LINES: usize = 12; // a card taller than this is content, not a row
const ROW_MAX_CHARS: usize = 240;
const CONST_CELL_MAX: usize = 40;

/// A line as a table cell: no list bullet, no heading hashes.
fn cell_text(l: &str) -> &str {
    let t = l.trim();
    let t = t.strip_prefix("- ").unwrap_or(t);
    let h = t.trim_start_matches('#');
    if h.len() < t.len() && h.starts_with(' ') { h.trim_start() } else { t }
}

/// Does the line hold an action control (not just a link)? Markers look like `[12 button: Book]`.
fn has_action(line: &str) -> bool {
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
    fn tabulate(&mut self) {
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

    fn sig(&self, i: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.name(i).to_ascii_lowercase().hash(&mut h);
        self.attr(i, "class").unwrap_or("").hash(&mut h);
        h.finish()
    }

    /// For every element: (item node, list key) if it is one of >= FOLD_MIN_ITEMS same-signature siblings.
    fn list_items(&self) -> Vec<Option<(usize, (i64, u64))>> {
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
    fn item_of(&self, node: usize, items: &[Option<(usize, (i64, u64))>]) -> Option<(usize, (i64, u64))> {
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

    fn fold_lists(&mut self) {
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

// ---------- generic semantics: ad marking and number labels ----------
// Only structural signals and common UI words; nothing is keyed to a particular site.

const AD_TOKENS: &[&str] = &["ad", "ads", "advert", "adverts", "advertisement", "advertising", "sponsored", "promoted"]; // not "sponsor": "Sponsor this project" buttons are not ads
const AD_TEXTS: &[&str] = &["广告", "推广", "赞助", "ad", "ads", "sponsored", "promoted", "advertisement"];

/// Common UI words -> label for a bare count next to them.
const NUM_WORDS: &[(&str, &str)] = &[
    ("view", "views"), ("views", "views"), ("viewed", "views"), ("play", "views"), ("plays", "views"),
    ("played", "views"), ("playcount", "views"), ("like", "likes"), ("likes", "likes"), ("liked", "likes"),
    ("thumb", "likes"), ("thumbs", "likes"), ("thumbsup", "likes"), ("upvote", "likes"), ("upvotes", "likes"),
    ("vote", "votes"), ("votes", "votes"), ("comment", "comments"), ("comments", "comments"),
    ("reply", "replies"), ("replies", "replies"), ("danmaku", "danmaku"), ("barrage", "danmaku"),
    ("share", "shares"), ("shares", "shares"), ("repost", "shares"), ("reposts", "shares"),
    ("retweet", "shares"), ("retweets", "shares"), ("fav", "favorites"), ("favs", "favorites"),
    ("favorite", "favorites"), ("favorites", "favorites"), ("favourite", "favorites"),
    ("favourites", "favorites"), ("collect", "favorites"), ("bookmark", "favorites"),
    ("bookmarks", "favorites"), ("star", "stars"), ("stars", "stars"), ("stargazers", "stars"),
    ("fork", "forks"), ("forks", "forks"), ("download", "downloads"), ("downloads", "downloads"),
    ("follower", "followers"), ("followers", "followers"), ("fans", "followers"),
];
const NUM_WORDS_ZH: &[(&str, &str)] = &[
    ("播放", "views"), ("观看", "views"), ("点赞", "likes"), ("评论", "comments"), ("回复", "replies"),
    ("弹幕", "danmaku"), ("分享", "shares"), ("转发", "shares"), ("收藏", "favorites"), ("粉丝", "followers"),
    ("下载", "downloads"),
];

/// Split identifiers like "video-card__stats--ad", "adBanner", "icon_like" into lowercase words.
fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
            cur.push(ch.to_ascii_lowercase());
        } else {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// "173.6万", "2.5k", "1,234", "12" - a bare count (not a time, date or version).
fn is_count(v: &str) -> bool {
    let t = v.trim().trim_end_matches('+');
    if t.is_empty() || t.chars().count() > 12 || !t.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let body = t.trim_end_matches(|c: char| matches!(c, '万' | '亿' | 'k' | 'K' | 'm' | 'M' | 'b' | 'B' | 'w' | 'W'));
    body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') && body.matches('.').count() <= 1
}

/// `ident`: identifier-like value (class, id, href) -> camelCase is split ("viewCount");
/// otherwise human text (title, alt, aria-label) -> only whitespace/punctuation splits, so a name
/// like "WebView Android" does not read as "view".
fn word_labels_kind(s: &str, ident: bool, out: &mut Vec<&'static str>) {
    let toks: Vec<String> = if ident {
        tokens(s)
    } else {
        s.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(|t| t.to_lowercase()).collect()
    };
    for t in toks {
        if let Some(&(_, l)) = NUM_WORDS.iter().find(|(w, _)| *w == t) {
            out.push(l);
        }
    }
    for &(w, l) in NUM_WORDS_ZH {
        if s.contains(w) {
            out.push(l);
        }
    }
}

impl<'a> Ctx<'a> {
    /// (signature per node, same-signature sibling counts per (parent, signature))
    fn sig_counts(&self) -> (Vec<u64>, HashMap<(i64, u64), usize>) {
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

    fn ad_marked(&self, i: usize) -> bool {
        let Some(a) = self.n.attributes.get(i) else { return false };
        for p in a.chunks_exact(2) {
            let (k, v) = (self.s(p[0]).to_ascii_lowercase(), self.s(p[1]));
            match k.as_str() {
                "class" | "id" => {
                    if tokens(v).iter().any(|t| AD_TOKENS.contains(&t.as_str())) {
                        return true;
                    }
                }
                "aria-label" | "title" => {
                    if AD_TEXTS.contains(&v.trim().to_lowercase().as_str()) {
                        return true;
                    }
                }
                _ if k == "data-ad" || k.starts_with("data-ad-") || k == "data-adid" => return true,
                _ => {}
            }
        }
        false
    }

    /// Items to mark as ads: for every ad signal, the repeated item (card) that contains it, so the
    /// whole card is flagged rather than a tiny label inside it.
    fn find_ad_roots(&self) -> std::collections::HashSet<usize> {
        let len = self.n.node_type.len();
        let mut marked: Vec<usize> = Vec::new();
        for i in 0..len {
            match self.n.node_type[i] {
                1 if self.ad_marked(i) => marked.push(i),
                3 => {
                    let v = self.s(self.n.node_value[i]).trim().to_lowercase();
                    if !v.is_empty() && AD_TEXTS.contains(&v.as_str()) && self.n.parent_index[i] >= 0 {
                        marked.push(self.n.parent_index[i] as usize);
                    }
                }
                _ => {}
            }
        }
        let mut roots = std::collections::HashSet::new();
        if marked.is_empty() {
            return roots;
        }
        let (sigs, count) = self.sig_counts();
        for m in marked {
            let mut a = m as i64;
            let mut root = m;
            for _ in 0..8 {
                if a < 0 {
                    break;
                }
                let au = a as usize;
                let nm = self.name(au);
                if nm.eq_ignore_ascii_case("body") || nm.eq_ignore_ascii_case("html") {
                    break;
                }
                if count.get(&(self.n.parent_index[au], sigs[au])).copied().unwrap_or(0) >= 3 {
                    root = au;
                    break;
                }
                a = self.n.parent_index[au];
            }
            roots.insert(root);
        }
        roots
    }

    /// Hint words from an element's own naming attributes.
    fn own_hints(&self, i: usize, out: &mut Vec<&'static str>) {
        let Some(a) = self.n.attributes.get(i) else { return };
        for p in a.chunks_exact(2) {
            let k = self.s(p[0]).to_ascii_lowercase();
            match k.as_str() {
                "class" | "id" | "href" | "xlink:href" | "data-icon" | "icon" | "name" => word_labels_kind(self.s(p[1]), true, out),
                "aria-label" | "title" | "alt" => word_labels_kind(self.s(p[1]), false, out),
                _ => {}
            }
        }
    }

    /// Hints from an icon-like element (svg, i, img, ...), including <use href="#icon-x"> and <title>.
    fn icon_hints(&self, i: usize, depth: usize, out: &mut Vec<&'static str>) {
        if depth > 3 {
            return;
        }
        match self.n.node_type[i] {
            1 => {
                self.own_hints(i, out);
                let mut c = self.first_child[i];
                while c >= 0 {
                    self.icon_hints(c as usize, depth + 1, out);
                    c = self.next_sib[c as usize];
                }
            }
            3 => {
                // <title> text inside an svg
                let p = self.n.parent_index[i];
                if p >= 0 && self.name(p as usize).eq_ignore_ascii_case("title") {
                    word_labels_kind(self.s(self.n.node_value[i]), false, out);
                }
            }
            _ => {}
        }
    }

    fn count_numbers(&self, i: usize, cap: usize, n: &mut usize) {
        if *n >= cap {
            return;
        }
        match self.n.node_type[i] {
            3 => {
                if is_count(self.s(self.n.node_value[i])) {
                    *n += 1;
                }
            }
            1 => {
                let mut c = self.first_child[i];
                while c >= 0 && *n < cap {
                    self.count_numbers(c as usize, cap, n);
                    c = self.next_sib[c as usize];
                }
            }
            _ => {}
        }
    }

    /// Label for a bare count, from the nearest container (up to 2 levels) that holds only this
    /// number: its own naming attributes and its icon-like children. Ambiguous -> no label.
    fn number_label(&self, start: i64) -> Option<&'static str> {
        let en = self.number_label_en(start)?;
        if !self.zh {
            return Some(en);
        }
        Some(match en {
            "views" => "播放", "likes" => "点赞", "votes" => "投票", "comments" => "评论",
            "replies" => "回复", "danmaku" => "弹幕", "shares" => "分享", "favorites" => "收藏",
            "stars" => "星标", "forks" => "复刻", "downloads" => "下载", "followers" => "粉丝",
            other => other,
        })
    }

    fn page_is_zh(&self) -> bool {
        (0..self.n.node_type.len())
            .find(|&i| self.n.node_type[i] == 1 && self.name(i).eq_ignore_ascii_case("html"))
            .and_then(|i| self.attr(i, "lang"))
            .is_some_and(|l| l.trim().to_ascii_lowercase().starts_with("zh"))
    }

    fn number_label_en(&self, start: i64) -> Option<&'static str> {
        let mut c = start;
        for _ in 0..2 {
            if c < 0 {
                return None;
            }
            let cu = c as usize;
            let mut n = 0;
            self.count_numbers(cu, 2, &mut n);
            if n > 1 {
                return None;
            }
            let mut cats: Vec<&'static str> = Vec::new();
            self.own_hints(cu, &mut cats);
            let mut ch = self.first_child[cu];
            while ch >= 0 {
                let chu = ch as usize;
                if self.n.node_type[chu] == 1 {
                    let nm = self.name(chu).to_ascii_lowercase();
                    if matches!(nm.as_str(), "svg" | "img" | "use") || !self.has_text(chu) {
                        self.icon_hints(chu, 0, &mut cats);
                    }
                }
                ch = self.next_sib[chu];
            }
            cats.sort_unstable();
            cats.dedup();
            match cats.len() {
                1 => return Some(cats[0]),
                0 => {}
                _ => return None,
            }
            c = self.n.parent_index[cu];
        }
        None
    }

    fn has_text(&self, i: usize) -> bool {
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
    fn pseudo_text(&self, i: usize) -> Option<&'a str> {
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

/// Han ideographs, kana and CJK/full-width punctuation: scripts written without spaces.
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FA1F)
}

/// Max height (CSS px) of a fixed/sticky box treated as pinned chrome: half the 800px viewport.
const PINNED_MAX_H: f64 = 400.0;

impl<'a> Ctx<'a> {
    /// A container of replies to the item above it (threaded comments): tag, class or id says
    /// "replies" / "sub-reply" / "reply-list" / "children" / "nested", or aria-level > 1 is handled by
    /// the page's own structure. Purely lexical on identifiers; no site knowledge.
    fn is_reply_container(&self, i: usize) -> bool {
        let mut words: Vec<String> = tokens(self.name(i));
        for k in ["class", "id"] {
            if let Some(v) = self.attr(i, k) {
                words.extend(tokens(v));
            }
        }
        let has = |w: &str| words.iter().any(|t| t == w);
        has("replies") || has("subreply") || has("subreplies") || has("subcomments") || has("children")
            || has("nested") || (has("sub") && (has("reply") || has("comment") || has("comments")))
            || (has("reply") && (has("list") || has("box") || has("container")))
    }
}

impl<'a> Ctx<'a> {
    /// iframe / canvas / plugin content is not in this document's text: say it is there instead of
    /// dropping it silently (tiny ones are tracking pixels and are ignored).
    fn embedded(&mut self, i: usize, name: &str) {
        if self.hidden_subtree(i) {
            return;
        }
        let Some(b) = self.bounds(i) else { return };
        if b.len() < 4 || b[2] < 50.0 || b[3] < 50.0 {
            return;
        }
        let (w, h) = (b[2] as i64, b[3] as i64);
        let what = match name {
            "iframe" => {
                let title = self.attr(i, "title").map(str::trim).filter(|t| !t.is_empty());
                let host = self.attr(i, "src").and_then(|s| s.split("//").nth(1)).and_then(|s| s.split('/').next()).unwrap_or("");
                match (title, host) {
                    (Some(t), _) => format!("iframe {t:?}"),
                    (None, h) if !h.is_empty() => format!("iframe from {h}"),
                    _ => "iframe".to_string(),
                }
            }
            "canvas" => format!("canvas {w}x{h}"),
            other => format!("{other} {w}x{h}"),
        };
        self.flush();
        self.put(&format!("[{what}: embedded content not included as text; screenshot shows it]"));
        self.flush();
    }
}

impl<'a> Ctx<'a> {
    /// Nesting depth stated by the page itself: aria-level (1 = top) on non-heading elements, or an
    /// integer indent / depth / level attribute (0 = top). Capped to keep output sane.
    fn depth_attr(&self, i: usize) -> Option<usize> {
        let name = self.name(i).to_ascii_lowercase();
        if matches!(name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
            || self.attr(i, "role").is_some_and(|r| r == "heading" || r == "treeitem" && false)
        {
            return None;
        }
        if self.attr(i, "role") == Some("heading") {
            return None;
        }
        if let Some(v) = self.attr(i, "aria-level").and_then(|v| v.trim().parse::<usize>().ok()) {
            return Some(v.saturating_sub(1).min(8));
        }
        for k in ["indent", "data-indent", "data-depth", "depth", "data-level", "level"] {
            if let Some(v) = self.attr(i, k).and_then(|v| v.trim().parse::<usize>().ok()) {
                return Some(v.min(8));
            }
        }
        None
    }
}

const SEP: &str = " · ";

/// Separator between block-level parts of a label (never doubled, never leading).
fn sep(out: &mut String) {
    let t = out.trim_end();
    if !t.is_empty() && !t.ends_with(SEP.trim()) {
        out.truncate(t.len());
        out.push_str(SEP);
    }
}

fn is_skipped(name: &str) -> bool {
    ["script", "style", "noscript", "template", "head", "svg", "canvas", "iframe", "object", "embed", "link", "meta"]
        .iter()
        .any(|t| name.eq_ignore_ascii_case(t))
}

fn is_interactive_tag(name: &str) -> bool {
    ["a", "button", "input", "select", "textarea"]
        .iter()
        .any(|t| name.eq_ignore_ascii_case(t))
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address" | "article" | "aside" | "blockquote" | "body" | "dd" | "details" | "div" | "dl"
            | "dt" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "header" | "hr"
            | "main" | "nav" | "ol" | "p" | "pre" | "section" | "table" | "tr" | "ul" | "caption"
            | "summary" | "tbody" | "thead" | "tfoot"
    )
}
