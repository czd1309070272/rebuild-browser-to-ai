//! CDP DOMSnapshot.captureSnapshot (only the fields we use).

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Snapshot {
    pub documents: Vec<Doc>,
    pub strings: Vec<String>,
}

impl Snapshot {
    /// A page whose changes the page-level mutation counter sees: one document, no shadow roots
    /// (changes inside those are invisible to it).
    pub fn plain(&self) -> bool {
        self.documents.len() == 1 && self.documents[0].nodes.shadow_root_type.as_ref().is_none_or(|s| s.index.is_empty())
    }

    /// Frames of the same process come as extra documents. Graft each one under its <iframe> node,
    /// so the page (an embedded form, a code widget) reads and acts as one tree.
    pub fn flatten_frames(&mut self) {
        if self.documents.len() < 2 {
            return;
        }
        let mut all: Vec<Option<Doc>> = std::mem::take(&mut self.documents).into_iter().map(Some).collect();
        let mut main = all[0].take().unwrap();
        let mut work: Vec<(i64, i64)> = Vec::new();
        let frames = |d: &Doc, base: i64, work: &mut Vec<(i64, i64)>| {
            if let Some(c) = &d.nodes.content_document_index {
                for (k, &node) in c.index.iter().enumerate() {
                    if let Some(&v) = c.value.get(k) {
                        work.push((node + base, v));
                    }
                }
            }
        };
        frames(&main, 0, &mut work);
        while let Some((frame_node, di)) = work.pop() {
            let Some(child) = all.get_mut(di as usize).and_then(Option::take) else { continue };
            let base = main.nodes.parent_index.len() as i64;
            // where the frame sits on the page: its content's boxes are relative to the frame
            let (fx, fy) = main.layout.node_index.iter().position(|&n| n == frame_node)
                .and_then(|p| main.layout.bounds.get(p))
                .map_or((0.0, 0.0), |b| (b.first().copied().unwrap_or(0.0), b.get(1).copied().unwrap_or(0.0)));
            frames(&child, base, &mut work);
            let (cn, mn) = (child.nodes, &mut main.nodes);
            mn.parent_index.extend(cn.parent_index.iter().map(|&p| if p < 0 { frame_node } else { p + base }));
            mn.node_type.extend(cn.node_type);
            mn.node_name.extend(cn.node_name);
            mn.node_value.extend(cn.node_value);
            mn.backend_node_id.extend(cn.backend_node_id);
            mn.attributes.extend(cn.attributes);
            let shift = |r: Option<RareBool>| r.map(|r| r.index.into_iter().map(|i| i + base).collect::<Vec<_>>());
            if let Some(ix) = shift(cn.is_clickable) {
                mn.is_clickable.get_or_insert_with(Default::default).index.extend(ix);
            }
            if let Some(ix) = shift(cn.input_checked) {
                mn.input_checked.get_or_insert_with(Default::default).index.extend(ix);
            }
            if let Some(ix) = shift(cn.option_selected) {
                mn.option_selected.get_or_insert_with(Default::default).index.extend(ix);
            }
            for (dst, src) in [(&mut mn.input_value, cn.input_value), (&mut mn.text_value, cn.text_value)] {
                if let Some(s) = src {
                    let d = dst.get_or_insert_with(Default::default);
                    d.index.extend(s.index.into_iter().map(|i| i + base));
                    d.value.extend(s.value);
                }
            }
            let (cl, ml) = (child.layout, &mut main.layout);
            ml.node_index.extend(cl.node_index.iter().map(|&i| i + base));
            ml.styles.extend(cl.styles);
            ml.bounds.extend(cl.bounds.into_iter().map(|mut b| {
                if b.len() >= 2 {
                    b[0] += fx;
                    b[1] += fy;
                }
                b
            }));
            ml.text.extend(cl.text);
            ml.scroll_rects.extend(cl.scroll_rects);
            ml.client_rects.extend(cl.client_rects);
        }
        self.documents = vec![main];
    }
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
    /// for frame owners (<iframe>): the document that holds the frame's content
    #[serde(rename = "contentDocumentIndex", default)]
    pub content_document_index: Option<RareString>,
    /// for shadow roots: open or closed
    #[serde(rename = "shadowRootType", default)]
    pub shadow_root_type: Option<RareString>,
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
    /// size of the content of an element that scrolls (empty rect for the others)
    #[serde(rename = "scrollRects", default)]
    pub scroll_rects: Vec<Vec<f64>>,
    /// the visible part of it
    #[serde(rename = "clientRects", default)]
    pub client_rects: Vec<Vec<f64>>,
}

/// Computed styles requested from CDP, in this order.
pub const STYLES: [&str; 5] = ["visibility", "opacity", "font-size", "position", "overflow-y"];
