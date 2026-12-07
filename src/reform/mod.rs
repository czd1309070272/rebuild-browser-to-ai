//! Reformer: DOMSnapshot (columnar) -> compact text for an AI, plus an element table.
//! Pure, synchronous, no allocation-heavy tree: uses first_child/next_sibling arrays.

use serde::Serialize;
use std::collections::HashMap;


mod snapshot;
mod tree;
mod widgets;
mod lines;
mod labels;
mod ads;
mod walk;
mod challenge;
mod tabulate;
mod fold;

pub use snapshot::*;
use labels::*;
use tabulate::*;
use tree::*;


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

    pub(super) fn run(mut self) -> Reformed {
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
}
