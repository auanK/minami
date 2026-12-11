use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct InspectionReport {
    pub epub_version: String,
    pub package_path: String,
    pub metadata: BookMetadata,
    pub resources: Vec<ManifestResource>,
    pub spine: Vec<SpineEntry>,
    pub navigation: Vec<NavigationEntry>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct BookMetadata {
    pub titles: Vec<String>,
    pub languages: Vec<String>,
    pub editors: Vec<String>,
    pub contributors: Vec<Contributor>,
    /// Literal credit lines recorded by Minami.
    pub credits: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Contributor {
    pub name: String,
    /// Optional OPF role, e.g. "trl" (translator) or "ill" (illustrator).
    pub role: Option<String>,
}

#[derive(Debug, Default)]
pub struct MetadataEdits {
    /// Replace the first title or add one if absent.
    pub title: Option<String>,
    /// Replace the first language or add one if absent.
    pub language: Option<String>,
    pub contributor: Option<Contributor>,
    /// Append each distinct credit verbatim, in the supplied order.
    pub credits: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ManifestResource {
    pub id: String,
    pub path: String,
    pub media_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpineEntry {
    pub idref: String,
    pub linear: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct NavigationEntry {
    pub id: Option<String>,
    pub title: String,
    pub path: String,
    pub fragment: Option<String>,
    /// Zero-based document order (preorder), independent of NCX playOrder.
    pub position: usize,
    /// Zero for a direct child of navMap.
    pub depth: usize,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TocDocument {
    #[serde(default)]
    pub doc_title: Option<String>,
    #[serde(default)]
    pub entries: Vec<TocEntry>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TocEntry {
    pub position: usize,
    pub title: String,
}
