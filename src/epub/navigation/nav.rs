use super::*;
use crate::epub::xhtml::XHTML_NS as HTML;
use roxmltree::Node;

const EPUB: &str = "http://www.idpf.org/2007/ops";

pub(super) fn title<'a, 'i>(root: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    root.children()
        .find(|n| n.has_tag_name((HTML, "head")))?
        .children()
        .find(|n| n.has_tag_name((HTML, "title")))
}

pub(super) fn label(node: Node<'_, '_>) -> String {
    let value: String = node
        .descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect();
    value.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

type Link<'a, 'i> = (Node<'a, 'i>, usize);

fn links<'a, 'i>(root: Node<'a, 'i>, path: &str) -> Result<Vec<Link<'a, 'i>>, MinamiError> {
    if !root.has_tag_name((HTML, "html")) {
        return Err(invalid(path, "expected XHTML navigation document"));
    }
    if root.descendants().any(|n| n.has_tag_name((HTML, "base"))) {
        return Err(unsupported(path, "navigation base URL"));
    }
    let mut tables = child(root, HTML, "body", path)?.descendants().filter(|n| {
        n.has_tag_name((HTML, "nav"))
            && n.attribute((EPUB, "type"))
                .is_some_and(|v| v.split_ascii_whitespace().any(|t| t == "toc"))
    });
    let toc = tables
        .next()
        .ok_or_else(|| missing(path, "nav with epub:type toc"))?;
    if tables.next().is_some() {
        return Err(ambiguous(path, "multiple toc navigation elements"));
    }
    let mut result = Vec::new();
    collect(child(toc, HTML, "ol", path)?, path, 0, &mut result)?;
    Ok(result)
}

fn collect<'a, 'i>(
    list: Node<'a, 'i>,
    path: &str,
    depth: usize,
    result: &mut Vec<Link<'a, 'i>>,
) -> Result<(), MinamiError> {
    if depth > 64 {
        return Err(MinamiError::LimitExceeded {
            resource: path.into(),
            limit: "64 nested navigation levels",
        });
    }
    let start = result.len();
    for item in list.children().filter(Node::is_element) {
        if !item.has_tag_name((HTML, "li")) {
            return Err(invalid(path, "expected li in navigation list"));
        }
        let mut children = item.children().filter(Node::is_element);
        let heading = children
            .next()
            .ok_or_else(|| missing(path, "navigation label"))?;
        let nested = children.next();
        if heading.has_tag_name((HTML, "a")) {
            result.push((heading, depth));
        } else if !heading.has_tag_name((HTML, "span")) || nested.is_none() {
            return Err(invalid(path, "expected navigation link or group heading"));
        }
        if let Some(sublist) = nested {
            if !sublist.has_tag_name((HTML, "ol")) || children.next().is_some() {
                return Err(invalid(path, "expected one nested navigation list"));
            }
            collect(sublist, path, depth + 1, result)?;
        }
    }
    if result.len() == start {
        return Err(missing(path, "navigation links"));
    }
    Ok(())
}

pub(super) fn parse(
    root: Node<'_, '_>,
    path: &str,
    archive: &mut EpubArchive,
    resources: &BTreeMap<&str, &str>,
) -> Result<Vec<NavigationEntry>, MinamiError> {
    let mut entries = Vec::new();
    let mut ids = BTreeSet::new();
    for (link, depth) in links(root, path)? {
        let title = label(link);
        if title.is_empty() {
            return Err(missing(path, "navigation link text"));
        }
        let id = link
            .attribute("id")
            .or_else(|| link.parent_element()?.attribute("id"));
        if let Some(id) = id
            && (id.trim().is_empty() || !ids.insert(id))
        {
            return Err(invalid(path, "empty or duplicate navigation id"));
        }
        let (target, fragment) =
            resolve_target(archive, path, attribute(link, "href", path)?, resources)?;
        entries.push(NavigationEntry {
            id: id.map(str::to_owned),
            title,
            path: target,
            fragment,
            position: entries.len(),
            depth,
        });
    }
    Ok(entries)
}

pub(super) fn edit(
    source: &str,
    root: Node<'_, '_>,
    path: &str,
    doc_title: Option<&str>,
    entries: BTreeMap<usize, &str>,
) -> Result<String, MinamiError> {
    let nodes = links(root, path)?;
    let mut changes = Vec::new();
    if let Some(value) = doc_title {
        let field = title(root).ok_or_else(|| missing(path, "navigation head/title"))?;
        if label(field) != value.trim() {
            replace_text(source, field, value.trim(), path, &mut changes)?;
        }
    }
    for (position, value) in entries {
        let &(mut field, _) = nodes
            .get(position)
            .ok_or_else(|| invalid(path, format!("TOC position {position} is out of range")))?;
        if label(field) == value {
            continue;
        }
        // Preserve wrappers around a single text run.
        while field.children().any(|n| n.is_element()) {
            let mut elements = field.children().filter(Node::is_element);
            let inner = elements.next().unwrap();
            if elements.next().is_some() || !text(field).trim().is_empty() {
                return Err(unsupported(path, "mixed markup in navigation label"));
            }
            field = inner;
        }
        replace_text(source, field, value, path, &mut changes)?;
    }
    apply_edits(source, changes, path)
}
