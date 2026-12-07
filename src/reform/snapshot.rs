//! CDP DOMSnapshot.captureSnapshot (only the fields we use).

use serde::Deserialize;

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
