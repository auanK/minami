use std::ops::Range;

use roxmltree::Node;
use xmlparser::{Token, Tokenizer};

use super::{archive::MAX_XML_BYTES, invalid, unsupported};
use crate::MinamiError;

pub(super) type Edit = (Range<usize>, String);

pub(super) fn text(node: Node<'_, '_>) -> String {
    node.children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

pub(super) fn escaped(value: &str) -> String {
    let mut xml = String::new();
    for c in value.chars() {
        match c {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\t' => xml.push_str("&#9;"),
            '\n' => xml.push_str("&#10;"),
            '\r' => xml.push_str("&#13;"),
            _ => xml.push(c),
        }
    }
    xml
}

// Only splice at parsed element boundaries, retaining the original qualified name and attributes.
pub(super) fn append(source: &str, node: Node<'_, '_>, content: String, edits: &mut Vec<Edit>) {
    if content.is_empty() {
        return;
    }
    let range = node.range();
    let element = &source[range.clone()];
    if element.ends_with("/>") {
        let name = element[1..]
            .split([' ', '\t', '\r', '\n', '/'])
            .next()
            .unwrap();
        edits.push((range.end - 2..range.end, format!(">{content}</{name}>")));
    } else {
        let close = range.start
            + element
                .rfind("</")
                .expect("parsed element has a closing tag");
        edits.push((close..close, content));
    }
}

pub(super) fn replace_text(
    source: &str,
    field: Node<'_, '_>,
    value: &str,
    path: &str,
    edits: &mut Vec<Edit>,
) -> Result<(), MinamiError> {
    if field.children().any(|n| n.is_element()) {
        return Err(unsupported(
            path,
            format!("nested elements in {}", field.tag_name().name()),
        ));
    }
    if text(field) == value {
        return Ok(());
    }
    // The XML tree merges adjacent text and CDATA. Lexical tokens preserve comments and PIs.
    let mut replacement = Some(escaped(value));
    for token in Tokenizer::from_fragment(source, field.range()) {
        let token = token.map_err(|e| invalid(path, e.to_string()))?;
        if matches!(token, Token::Text { .. } | Token::Cdata { .. }) {
            edits.push((token.span().range(), replacement.take().unwrap_or_default()));
        }
    }
    if let Some(value) = replacement {
        append(source, field, value, edits);
    }
    Ok(())
}

pub(super) fn apply_edits(
    source: &str,
    mut edits: Vec<Edit>,
    path: &str,
) -> Result<String, MinamiError> {
    edits.sort_by_key(|(range, _)| range.start);
    let length = edits.iter().fold(source.len(), |size, (range, contents)| {
        size - range.len() + contents.len()
    });
    if length as u64 > MAX_XML_BYTES {
        return Err(xml_limit(path));
    }
    let mut output = String::with_capacity(length);
    let mut offset = 0;
    for (range, contents) in edits {
        output.push_str(&source[offset..range.start]);
        output.push_str(&contents);
        offset = range.end;
    }
    output.push_str(&source[offset..]);
    Ok(output)
}

pub(super) fn xml_limit(path: &str) -> MinamiError {
    MinamiError::LimitExceeded {
        resource: path.into(),
        limit: "4 MiB per structural XML",
    }
}
