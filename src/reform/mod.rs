//! Reformer: DOMSnapshot (columnar) -> compact text for an AI, plus an element table.
//! Pure, synchronous, no allocation-heavy tree: uses first_child/next_sibling arrays.

use serde::Serialize;
use std::collections::HashMap;


mod snapshot;
mod tree;
mod widgets;
mod choices;
mod lines;
mod labels;
mod ads;
mod walk;
mod challenge;
mod tabulate;
mod fold;
mod hints;

pub use snapshot::*;
use fold::*;
use hints::*;
use labels::*;
use lines::*;
use tabulate::*;
use tree::*;


#[derive(Serialize, Debug, Clone)]
pub struct Element {
    pub id: u32,
    pub backend_node_id: i64,
    pub kind: &'static str,
    pub label: String,
    /// where it is in the document: x, y, width, height (CSS px; zeros if it has no box)
    pub rect: [f64; 4],
    /// what the page's own markup says about a thing only a picture shows (canvas, undescribed
    /// image, icon-only control): ids, class words, titles, icon names, the link it sits in
    pub note: String,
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
    /// the next element number that has not been handed out on this page
    pub next_id: u32,
    /// Number reservations only. Hidden controls never enter the actionable element list.
    #[serde(skip)]
    dormant: Vec<(i64, u32)>,
    pub node_count: usize,
}

impl Reformed {
    /// A page too big to take apart: its text only, as lines, with a first line that says so. No
    /// elements (so nothing to click by number); scrolling, finding and reading still work.
    pub fn text_only(title: String, url: String, text: &str, elements_on_page: usize, next_id: u32) -> Self {
        let note = format!(
            "[this page has {elements_on_page} elements, too many to take apart: only its text is shown, without element numbers. To act on something, open a smaller page (one page of the list, a filter, a detail view)]"
        );
        let mut lines: Vec<String> = vec![note];
        lines.extend(text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).map(str::to_string));
        let n = lines.len();
        let y: Vec<f64> = (0..n).map(|i| i as f64 * 22.0).collect();
        Reformed {
            title,
            url,
            text: lines.join("\n"),
            line_y: y.clone(),
            view_lines: lines.clone(),
            view_y: y.clone(),
            view_fixed: vec![false; n],
            view_y2: y.iter().map(|v| v + 20.0).collect(),
            view_serial: (0..n).collect(),
            lines,
            hidden_in: HashMap::new(),
            regions: Vec::new(),
            challenge: None,
            has_password: false,
            elements: Vec::new(),
            next_id,
            dormant: Vec::new(),
            node_count: elements_on_page,
        }
    }
}

const MAX_LABEL: usize = 120;
const MAX_HREF: usize = 60;
const MAX_CLICK_LABEL: usize = 80;

/// `vision`: the model can look at pictures, so say where the text view falls short (drawn content,
/// pictures without a description, icon-only controls) and give those places ids to look at.
pub fn reform(snap: &Snapshot, vision: bool, prior: Option<IdMemory>) -> Option<Reformed> {
    let doc = snap.documents.first()?;
    // ids carry over only for the same page: the same address, or the same path with another query
    // or #fragment (a filter, a dialog opened through the address)
    let url = snap.strings.get(doc.document_url.max(0) as usize).map_or("", |s| s.as_str());
    let path = |u: &str| u.split(['?', '#']).next().unwrap_or("").to_string();
    let prior = prior.filter(|m| m.url == url || path(&m.url) == path(url));
    let r = Ctx::new(snap, doc, vision, prior);
    Some(r.run())
}

/// What the previous snapshot of a page numbered: an element that is still there keeps its id, a
/// new one gets the next number, and a number that went away is never handed out again (so an old id
/// either still means the same element or means nothing, never a different one).
pub struct IdMemory {
    url: String,
    by_node: HashMap<i64, u32>,
    next: u32,
    /// every element of the last page: node, id, kind, label (to recognise one the page re-created)
    all: Vec<(i64, u32, &'static str, String)>,
}

// Each previous id belongs either to a surviving node or to one replacement queue.
type Replacements = HashMap<&'static str, HashMap<String, Vec<u32>>>;

impl IdMemory {
    pub fn of(p: &Reformed) -> Self {
        Self {
            url: p.url.clone(),
            by_node: p.elements.iter().map(|e| (e.backend_node_id, e.id)).chain(p.dormant.iter().copied()).collect(),
            next: p.next_id,
            all: p.elements.iter().map(|e| (e.backend_node_id, e.id, e.kind, e.label.clone())).collect(),
        }
    }

    /// Elements the page threw away and made again (a form that renders itself from a template on
    /// every change): for a kind and label whose every earlier element is gone, the new ones with
    /// that kind and label take the old ids in order. Where some of that kind and label are still
    /// there (one row of a list was deleted) nothing is guessed.
    fn recreated(&self, present: &std::collections::HashSet<i64>) -> Replacements {
        let mut groups: HashMap<(&'static str, &str), (usize, usize)> = HashMap::new();
        for (node, _, kind, label) in &self.all {
            let g = groups.entry((kind, label.as_str())).or_default();
            g.0 += 1;
            if !present.contains(node) {
                g.1 += 1;
            }
        }
        // Reverse once so matching controls can pop ids in document order, without
        // scanning all already matched rows again for every control in a rebuilt list.
        let mut queues = Replacements::new();
        for (_, id, kind, label) in self.all.iter().rev() {
            if !label.is_empty() && groups.get(&(*kind, label.as_str())).is_some_and(|g| g.0 == g.1) {
                queues.entry(kind).or_default().entry(label.clone()).or_default().push(*id);
            }
        }
        queues
    }
}

struct Ctx<'a> {
    t: Tree<'a>,
    clickable: Vec<bool>,
    doc: &'a Doc,
    /// the reader can look at pictures: mark what only a picture shows
    vision: bool,
    /// how many such marks were added (they are capped so a picture-heavy page stays readable)
    hints: usize,
    // output state
    /// the page's lines in order; regions are collapsed to placeholders
    lines: Vec<Line>,
    /// every line, nothing collapsed: what a viewport shows
    view: Vec<Line>,
    node_now: usize,
    /// >0 while inside a table row
    choice_parent: Option<usize>,
    calendar: bool,
    in_row: usize,
    /// >0 while inside a rich-text editor: its content is text being edited, not controls
    in_editable: usize,
    ad_roots: std::collections::HashSet<usize>,
    ad_pending: bool,
    cur_node: usize,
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
    /// boxes with their own scrollbar named so far (capped: the page's own scroll is not one)
    scroll_boxes: usize,
    cur: String,
    prefix: String,
    /// non-whitespace plain (non-link) chars on the current line; >0 means we're mid-sentence
    plain: usize,
    has_password: bool,
    /// scheme://host of the page, stripped from same-origin absolute hrefs
    origin: String,
    regions: Vec<Region>,
    elements: Vec<Element>,
    /// ids the same page gave its elements last time (backend node -> id), and the ones given now
    prior_ids: HashMap<i64, u32>,
    /// ids of elements that were re-created under the same kind and label (see IdMemory::recreated)
    recreated: Replacements,
    next_id: u32,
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
    pub(super) fn new(snap: &'a Snapshot, doc: &'a Doc, vision: bool, prior: Option<IdMemory>) -> Self {
        let (prior_ids, next_id, recreated) = if let Some(mut memory) = prior {
            let present: std::collections::HashSet<i64> = doc.nodes.backend_node_id.iter().copied().collect();
            let recreated = memory.recreated(&present);
            memory.by_node.retain(|node, _| present.contains(node));
            (memory.by_node, memory.next.max(1), recreated)
        } else {
            (HashMap::new(), 1, Replacements::new())
        };
        let t = Tree::new(snap, doc);
        let n = t.n;
        let len = n.node_type.len();
        let mut clickable = vec![false; len];
        if let Some(c) = &n.is_clickable {
            for &i in &c.index {
                if let Some(s) = clickable.get_mut(i as usize) {
                    *s = true;
                }
            }
        }
        Self {
            t,
            clickable,
            doc,
            vision,
            hints: 0,
            lines: Vec::new(),
            view: Vec::new(),
            node_now: 0,
            choice_parent: None,
            calendar: false,
            in_row: 0,
            in_editable: 0,
            ad_roots: Default::default(),
            ad_pending: false,
            cur_node: 0,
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
            scroll_boxes: 0,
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
            prior_ids,
            recreated,
            next_id,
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
        let text = join_text(&self.lines);
        let challenge = self.detect_challenge(&title, &url, &text);
        // post-passes: pure functions of the lines and the tree
        let rows = tabulate(std::mem::take(&mut self.lines), &self.t, &self.ad_roots);
        let folded = fold_lists(rows.lines, &self.t, &rows.extra, self.regions.len() as u32 + 1);
        self.regions.extend(folded.regions);
        self.hidden_in.extend(folded.hidden_in);
        let view = tabulate(std::mem::take(&mut self.view), &self.t, &self.ad_roots).lines;
        let text = join_text(&folded.lines);
        Reformed {
            title,
            url,
            text,
            line_y: folded.lines.iter().map(|l| l.y).collect(),
            lines: folded.lines.into_iter().map(|l| l.text).collect(),
            view_y: view.iter().map(|l| l.y).collect(),
            view_y2: view.iter().map(|l| l.y2).collect(),
            view_fixed: view.iter().map(|l| l.fixed).collect(),
            view_serial: view.iter().map(|l| l.serial).collect(),
            view_lines: view.into_iter().map(|l| l.text).collect(),
            hidden_in: self.hidden_in,
            regions: self.regions,
            challenge,
            has_password: self.has_password,
            elements: self.elements,
            next_id: self.next_id,
            // A dropdown or dialog can disappear for several snapshots without leaving
            // the DOM. Keep only surviving backend identities, never guessed label matches.
            dormant: self.prior_ids.into_iter().take(512).collect(),
            node_count,
        }
    }
}

impl<'a> std::ops::Deref for Ctx<'a> {
    type Target = Tree<'a>;
    fn deref(&self) -> &Tree<'a> {
        &self.t
    }
}
