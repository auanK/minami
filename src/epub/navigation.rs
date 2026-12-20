use std::collections::{BTreeMap, BTreeSet};

use super::{
    NCX_NS, XHTML, ambiguous,
    archive::{EpubArchive, MAX_XML_BYTES, resolve},
    attribute, child, invalid, missing, parse_xml, unsupported,
    xhtml::xml_char,
    xml_edit::{apply_edits, escaped, replace_text, text, xml_limit},
};
use crate::{MinamiError, NavigationEntry, TocDocument, TocEntry};

mod nav;

fn resolve_target(
    archive: &mut EpubArchive,
    path: &str,
    src: &str,
    by_path: &BTreeMap<&str, &str>,
) -> Result<(String, Option<String>), MinamiError> {
    let (target, fragment) = resolve(path, src)?;
    match by_path.get(target.as_str()) {
        None => {
            return Err(invalid(
                path,
                format!("navigation target is not in manifest: {target}"),
            ));
        }
        Some(&XHTML) => {}
        Some(media_type) => {
            return Err(unsupported(
                path,
                format!("navigation target {target} has media type {media_type}"),
            ));
        }
    }
    archive.verify(&target)?;
    Ok((target, fragment))
}

pub(crate) fn parse(
    archive: &mut EpubArchive,
    package: &super::package::Package,
) -> Result<Vec<NavigationEntry>, MinamiError> {
    let path = &package.navigation_path;
    let resources = &package.resources;
    let text = archive.read_xml(path)?;
    let doc = parse_xml(&text, path)?;
    let root = doc.root_element();
    let by_path: BTreeMap<_, _> = resources
        .iter()
        .map(|r| (r.path.as_str(), r.media_type.as_str()))
        .collect();
    if package.version == "3.0" {
        return nav::parse(root, path, archive, &by_path);
    }
    if !root.has_tag_name((NCX_NS, "ncx")) {
        return Err(invalid(path, "expected NCX root and namespace"));
    }
    if attribute(root, "version", path)? != "2005-1" {
        return Err(unsupported(path, "NCX version other than 2005-1"));
    }
    let nav_map = child(root, NCX_NS, "navMap", path)?;
    let mut ids = BTreeSet::new();
    let mut navigation = Vec::new();
    for node in nav_map.descendants().filter(|n| n.is_element()) {
        if node == nav_map {
            continue;
        }
        if !node.has_tag_name((NCX_NS, "navPoint")) {
            let parent_is_navpoint = node
                .parent()
                .is_some_and(|p| p.has_tag_name((NCX_NS, "navPoint")));
            if node.parent() == Some(nav_map)
                || (parent_is_navpoint
                    && !node.has_tag_name((NCX_NS, "navLabel"))
                    && !node.has_tag_name((NCX_NS, "content")))
            {
                return Err(unsupported(
                    path,
                    format!("navigation element {}", node.tag_name().name()),
                ));
            }
            continue;
        }
        if !node
            .parent()
            .is_some_and(|p| p == nav_map || p.has_tag_name((NCX_NS, "navPoint")))
        {
            return Err(invalid(path, "navPoint outside navigation hierarchy"));
        }
        let depth = node
            .ancestors()
            .skip(1)
            .take_while(|n| *n != nav_map)
            .count();
        if depth > 64 {
            return Err(MinamiError::LimitExceeded {
                resource: path.into(),
                limit: "64 nested NCX levels",
            });
        }
        let id = node.attribute("id");
        if let Some(id) = id {
            if id.trim().is_empty() {
                return Err(invalid(path, "empty navPoint id"));
            }
            if !ids.insert(id) {
                return Err(ambiguous(path, format!("duplicate navPoint id {id}")));
            }
        }
        if let Some(order) = node.attribute("playOrder")
            && !order.parse::<u32>().is_ok_and(|n| n > 0)
        {
            return Err(invalid(path, format!("invalid playOrder {order}")));
        }
        let label = child(node, NCX_NS, "navLabel", path)?;
        let title_node = child(label, NCX_NS, "text", path)?;
        let title: String = title_node
            .descendants()
            .filter(|n| n.is_text())
            .filter_map(|n| n.text())
            .collect();
        if title.trim().is_empty() {
            return Err(missing(path, "navLabel text"));
        }
        let content = child(node, NCX_NS, "content", path)?;
        let src = attribute(content, "src", path)?;
        let (target, fragment) = resolve_target(archive, path, src, &by_path)?;
        navigation.push(NavigationEntry {
            id: id.map(str::to_owned),
            title: title.trim().into(),
            path: target,
            fragment,
            position: navigation.len(),
            depth,
        });
    }
    if navigation.is_empty() {
        return Err(missing(path, "navPoint entries"));
    }
    Ok(navigation)
}

pub(crate) fn read_toc(
    archive: &mut EpubArchive,
    package: &super::package::Package,
) -> Result<TocDocument, MinamiError> {
    let path = &package.navigation_path;
    let navigation = parse(archive, package)?;
    let source = archive.read_xml(path)?;
    let doc = parse_xml(&source, path)?;
    let root = doc.root_element();
    let doc_title = if package.version == "3.0" {
        nav::title(root).map(nav::label).filter(|s| !s.is_empty())
    } else {
        root.children()
            .find(|n| n.has_tag_name((NCX_NS, "docTitle")))
            .and_then(|dt| dt.children().find(|n| n.has_tag_name((NCX_NS, "text"))))
            .map(|node| {
                let value: String = node
                    .descendants()
                    .filter(|n| n.is_text())
                    .filter_map(|n| n.text())
                    .collect();
                value.trim().to_owned()
            })
            .filter(|value| !value.is_empty())
    };
    let entries = navigation
        .into_iter()
        .map(|entry| TocEntry {
            position: entry.position,
            title: entry.title,
        })
        .collect();
    Ok(TocDocument { doc_title, entries })
}

fn validate_title(value: &str, key: &str, path: &str) -> Result<(), MinamiError> {
    if value.len() as u64 > MAX_XML_BYTES {
        return Err(xml_limit(path));
    }
    if value.trim().is_empty() || !value.chars().all(xml_char) {
        return Err(invalid(
            path,
            format!("{key} must contain nonblank XML text"),
        ));
    }
    Ok(())
}

pub(crate) fn edit(source: &str, path: &str, edits: &TocDocument) -> Result<String, MinamiError> {
    if edits.doc_title.is_none() && edits.entries.is_empty() {
        return Err(invalid(
            path,
            "supply at least one TOC entry or a doc_title to edit",
        ));
    }
    if let Some(title) = edits.doc_title.as_deref() {
        validate_title(title, "doc_title", path)?;
    }
    let mut by_position = BTreeMap::new();
    for entry in &edits.entries {
        validate_title(&entry.title, "TOC entry title", path)?;
        if by_position
            .insert(entry.position, entry.title.trim())
            .is_some()
        {
            return Err(invalid(
                path,
                format!("duplicate TOC position {}", entry.position),
            ));
        }
    }

    let doc = parse_xml(source, path)?;
    let root = doc.root_element();
    if root.has_tag_name((super::xhtml::XHTML_NS, "html")) {
        return nav::edit(source, root, path, edits.doc_title.as_deref(), by_position);
    }
    if !root.has_tag_name((NCX_NS, "ncx")) {
        return Err(invalid(path, "expected NCX root and namespace"));
    }
    if attribute(root, "version", path)? != "2005-1" {
        return Err(unsupported(path, "NCX version other than 2005-1"));
    }
    let nav_map = child(root, NCX_NS, "navMap", path)?;
    let nav_points: Vec<_> = nav_map
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name((NCX_NS, "navPoint")))
        .collect();
    if nav_points.is_empty() {
        return Err(missing(path, "navPoint entries"));
    }

    let mut xml_edits = Vec::new();
    for (&position, &new_title) in &by_position {
        let Some(&nav_point) = nav_points.get(position) else {
            return Err(invalid(
                path,
                format!(
                    "TOC position {position} is out of range (expected 0..{})",
                    nav_points.len()
                ),
            ));
        };
        let label = child(nav_point, NCX_NS, "navLabel", path)?;
        let title_node = child(label, NCX_NS, "text", path)?;
        if title_node.children().any(|n| n.is_element()) {
            return Err(unsupported(path, "nested elements in text"));
        }
        if text(title_node).trim() != new_title {
            replace_text(source, title_node, new_title, path, &mut xml_edits)?;
        }
    }

    if let Some(doc_title) = edits.doc_title.as_deref().map(str::trim) {
        let mut doc_titles = root
            .children()
            .filter(|n| n.has_tag_name((NCX_NS, "docTitle")));
        let existing = doc_titles.next();
        if doc_titles.next().is_some() {
            return Err(ambiguous(path, "multiple docTitle elements"));
        }
        if let Some(doc_title_node) = existing {
            let title_node = child(doc_title_node, NCX_NS, "text", path)?;
            if title_node.children().any(|n| n.is_element()) {
                return Err(unsupported(path, "nested elements in text"));
            }
            if text(title_node).trim() != doc_title {
                replace_text(source, title_node, doc_title, path, &mut xml_edits)?;
            }
        } else {
            let offset = nav_map.range().start;
            xml_edits.push((
                offset..offset,
                format!(
                    "<docTitle xmlns=\"{NCX_NS}\"><text>{}</text></docTitle>",
                    escaped(doc_title)
                ),
            ));
        }
    }

    apply_edits(source, xml_edits, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <docTitle><text>Original Title</text></docTitle>
  <navMap>
    <navPoint id="n1" playOrder="1">
      <navLabel><text>First<!--keep--></text></navLabel>
      <content src="Text/Body.xhtml#one"/>
      <navPoint id="n2" playOrder="2">
        <navLabel><text><![CDATA[Second]]></text></navLabel>
        <content src="Text/Body.xhtml#two"/>
      </navPoint>
    </navPoint>
    <navPoint id="n3" playOrder="3">
      <navLabel><text>Third</text></navLabel>
      <content src="Text/Body.xhtml#three"/>
    </navPoint>
  </navMap>
</ncx>"#;

    #[test]
    fn edits_nested_navpoints_and_doctitle_preserving_structure_and_comments() {
        let edits = TocDocument {
            doc_title: Some("Título & <1>".into()),
            entries: vec![
                TocEntry {
                    position: 0,
                    title: "Primeiro".into(),
                },
                TocEntry {
                    position: 1,
                    title: "Segundo & Sub".into(),
                },
            ],
        };
        let edited = edit(SAMPLE, "OEBPS/toc.ncx", &edits).unwrap();
        assert!(edited.contains("<docTitle><text>Título &amp; &lt;1&gt;</text></docTitle>"));
        assert!(edited.contains("<navLabel><text>Primeiro<!--keep--></text></navLabel>"));
        assert!(edited.contains("<navLabel><text>Segundo &amp; Sub</text></navLabel>"));
        assert!(edited.contains("<navLabel><text>Third</text></navLabel>"));
        assert!(edited.contains("<!DOCTYPE ncx"));
        // Idempotent when applied again with the same values.
        assert_eq!(edit(&edited, "OEBPS/toc.ncx", &edits).unwrap(), edited);
    }

    #[test]
    fn inserts_missing_doctitle_before_navmap() {
        let without_title =
            SAMPLE.replace("  <docTitle><text>Original Title</text></docTitle>\n", "");
        let edits = TocDocument {
            doc_title: Some("Novo Título".into()),
            entries: Vec::new(),
        };
        let edited = edit(&without_title, "OEBPS/toc.ncx", &edits).unwrap();
        let doc = parse_xml(&edited, "OEBPS/toc.ncx").unwrap();
        let dt = child(doc.root_element(), NCX_NS, "docTitle", "OEBPS/toc.ncx").unwrap();
        let t = child(dt, NCX_NS, "text", "OEBPS/toc.ncx").unwrap();
        assert_eq!(text(t), "Novo Título");
    }

    #[test]
    fn rejects_invalid_toc_edits() {
        for bad in [
            TocDocument::default(),
            TocDocument {
                doc_title: Some("   ".into()),
                entries: Vec::new(),
            },
            TocDocument {
                doc_title: Some("bad\u{1}".into()),
                entries: Vec::new(),
            },
            TocDocument {
                doc_title: None,
                entries: vec![TocEntry {
                    position: 3,
                    title: "Out of range".into(),
                }],
            },
            TocDocument {
                doc_title: None,
                entries: vec![
                    TocEntry {
                        position: 0,
                        title: "A".into(),
                    },
                    TocEntry {
                        position: 0,
                        title: "B".into(),
                    },
                ],
            },
        ] {
            assert!(edit(SAMPLE, "OEBPS/toc.ncx", &bad).is_err(), "{bad:?}");
        }
        let nested = SAMPLE.replace("<text>Third</text>", "<text><span>Third</span></text>");
        assert!(
            edit(
                &nested,
                "OEBPS/toc.ncx",
                &TocDocument {
                    doc_title: None,
                    entries: vec![TocEntry {
                        position: 2,
                        title: "Terceiro".into(),
                    }],
                },
            )
            .is_err()
        );
    }
}
