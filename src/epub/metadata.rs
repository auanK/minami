use std::{collections::BTreeSet, ops::Range};

use roxmltree::Node;
use xmlparser::{Token, Tokenizer};

use super::{
    OPF_NS, ambiguous, archive::MAX_XML_BYTES, child, invalid, parse_xml, unsupported,
    xhtml::xml_char,
};
use crate::{BookMetadata, Contributor, MetadataEdits, MinamiError};

const DC: &str = "http://purl.org/dc/elements/1.1/";
const CREDIT: &str = "minami:credit";
const LEGACY_CREDIT: &str = "minami:review-credit";

fn opf_child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name((OPF_NS, name)))
}

fn text(node: Node<'_, '_>) -> String {
    node.children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

fn credit_values<'a>(metadata: Node<'a, '_>) -> impl Iterator<Item = &'a str> {
    opf_child(metadata, "x-metadata")
        .unwrap_or(metadata)
        .children()
        .filter(|n| {
            n.has_tag_name((OPF_NS, "meta"))
                && matches!(n.attribute("name"), Some(CREDIT | LEGACY_CREDIT))
        })
        .filter_map(|n| n.attribute("content"))
}

pub(super) fn read(root: Node<'_, '_>) -> BookMetadata {
    let mut result = BookMetadata::default();
    if let Some(metadata) = opf_child(root, "metadata") {
        let dc = opf_child(metadata, "dc-metadata").unwrap_or(metadata);
        for field in dc.children().filter(Node::is_element) {
            if field.has_tag_name((DC, "title")) {
                result.titles.push(text(field));
            } else if field.has_tag_name((DC, "language")) {
                result.languages.push(text(field));
            } else if field.has_tag_name((DC, "contributor")) {
                let name = text(field);
                let role = field.attribute((OPF_NS, "role"));
                if role == Some("edt") {
                    result.editors.push(name.clone());
                }
                result.contributors.push(Contributor {
                    name,
                    role: role.map(str::to_owned),
                });
            } else if field.has_tag_name((DC, "creator"))
                && field.attribute((OPF_NS, "role")) == Some("edt")
            {
                result.editors.push(text(field));
            }
        }
        result.credits = credit_values(metadata).map(str::to_owned).collect();
    }
    result
}

fn escaped(value: &str) -> String {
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

type Edit = (Range<usize>, String);

// Only splice at parsed element boundaries, retaining the original qualified name and attributes.
fn append(source: &str, node: Node<'_, '_>, content: String, edits: &mut Vec<Edit>) {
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

fn replace_text(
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

fn validate_edits(options: &MetadataEdits, path: &str) -> Result<(), MinamiError> {
    let title = options.title.as_deref();
    let language = options.language.as_deref();
    if title.is_none()
        && language.is_none()
        && options.contributor.is_none()
        && options.credits.is_empty()
    {
        return Err(invalid(
            path,
            "supply a title, language, contributor or credit",
        ));
    }
    for (key, value) in [("title", title), ("language", language)] {
        if let Some(value) = value {
            validate_value(value, key, path)?;
        }
    }
    if let Some(person) = &options.contributor {
        validate_value(&person.name, "contributor", path)?;
        if let Some(role) = &person.role {
            validate_role(role, path)?;
        }
    }
    for credit in &options.credits {
        validate_value(credit, "credit", path)?;
    }
    if let Some(tag) = language {
        let valid = tag.split('-').enumerate().all(|(i, part)| {
            (1..=8).contains(&part.len())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
        });
        if !valid {
            return Err(invalid(path, "expected a language tag such as pt-BR"));
        }
    }
    Ok(())
}

fn validate_value(value: &str, key: &str, path: &str) -> Result<(), MinamiError> {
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

fn validate_role(role: &str, path: &str) -> Result<(), MinamiError> {
    validate_value(role, "role", path)?;
    let code = role.len() == 3 && role.bytes().all(|b| b.is_ascii_lowercase());
    let custom = role
        .strip_prefix("oth.")
        .is_some_and(|suffix| !suffix.trim().is_empty() && !suffix.chars().any(char::is_uppercase));
    if code || custom {
        Ok(())
    } else {
        Err(invalid(
            path,
            "expected a lowercase OPF role code such as trl or an oth. extension",
        ))
    }
}

pub(crate) fn edit(
    source: &str,
    path: &str,
    options: &MetadataEdits,
) -> Result<String, MinamiError> {
    validate_edits(options, path)?;
    let doc = parse_xml(source, path)?;
    let root = doc.root_element();
    if !root.has_tag_name((OPF_NS, "package")) || root.attribute("version") != Some("2.0") {
        return Err(unsupported(path, "expected an EPUB 2.0 package"));
    }
    let mut blocks = root
        .children()
        .filter(|n| n.has_tag_name((OPF_NS, "metadata")));
    let metadata = blocks.next();
    if blocks.next().is_some() {
        return Err(ambiguous(path, "multiple metadata elements"));
    }
    let dc_wrapper = metadata.and_then(|m| opf_child(m, "dc-metadata"));
    let dc_parent = dc_wrapper.or(metadata);
    let mut edits = Vec::new();
    let mut dc = String::new();
    for (name, value) in [("title", &options.title), ("language", &options.language)] {
        let Some(value) = value else { continue };
        if let Some(field) =
            dc_parent.and_then(|m| m.children().find(|n| n.has_tag_name((DC, name))))
        {
            replace_text(source, field, value, path, &mut edits)?;
        } else {
            dc.push_str(&format!(
                "<dc:{name} xmlns:dc=\"{DC}\">{}</dc:{name}>",
                escaped(value)
            ));
        }
    }
    if let Some(person) = &options.contributor {
        let name = person.name.trim();
        let exists = dc_parent.is_some_and(|parent| {
            parent.children().any(|field| {
                field.has_tag_name((DC, "contributor"))
                    && field.attribute((OPF_NS, "role")) == person.role.as_deref()
                    && text(field).trim() == name
            })
        });
        if !exists {
            let role = person
                .role
                .as_deref()
                .map(|r| format!(" xmlns:opf=\"{OPF_NS}\" opf:role=\"{}\"", escaped(r)))
                .unwrap_or_default();
            dc.push_str(&format!(
                "<dc:contributor xmlns:dc=\"{DC}\"{role}>{}</dc:contributor>",
                escaped(name)
            ));
        }
    }
    let mut extra = String::new();
    let mut known: BTreeSet<&str> = metadata.into_iter().flat_map(credit_values).collect();
    for credit in &options.credits {
        if known.insert(credit) {
            let element = format!(
                "<meta xmlns=\"{OPF_NS}\" name=\"{CREDIT}\" content=\"{}\"/>",
                escaped(credit)
            );
            if (extra.len() + element.len()) as u64 > MAX_XML_BYTES {
                return Err(xml_limit(path));
            }
            extra.push_str(&element);
        }
    }
    if let Some(parent) = metadata {
        if let Some(wrapper) = dc_wrapper {
            append(source, wrapper, dc, &mut edits);
            if let Some(x) = opf_child(parent, "x-metadata") {
                append(source, x, extra, &mut edits);
            } else if !extra.is_empty() {
                append(
                    source,
                    parent,
                    format!("<x-metadata xmlns=\"{OPF_NS}\">{extra}</x-metadata>"),
                    &mut edits,
                );
            }
        } else {
            dc.push_str(&extra);
            append(source, parent, dc, &mut edits);
        }
    } else {
        let offset = child(root, OPF_NS, "manifest", path)?.range().start;
        edits.push((
            offset..offset,
            format!("<metadata xmlns=\"{OPF_NS}\">{dc}{extra}</metadata>"),
        ));
    }
    apply_edits(source, edits, path)
}

fn apply_edits(source: &str, mut edits: Vec<Edit>, path: &str) -> Result<String, MinamiError> {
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

fn xml_limit(path: &str) -> MinamiError {
    MinamiError::LimitExceeded {
        resource: path.into(),
        limit: "4 MiB per structural XML",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(metadata: &str) -> String {
        format!(
            r#"<p:package xmlns:p="{OPF_NS}" version="2.0">{metadata}<p:manifest/></p:package>"#
        )
    }

    #[test]
    fn creates_missing_fields_in_the_correct_namespaces() {
        let name = "Studio & Co.";
        let credit = "  Arte de \"A & B\" <挿絵>  ";
        let options = MetadataEdits {
            contributor: Some(Contributor {
                name: name.into(),
                role: Some("ill".into()),
            }),
            credits: vec![credit.into(), credit.into()],
            title: Some("Título".into()),
            language: Some("pt-BR".into()),
        };
        for block in [
            "",
            "<p:metadata/>",
            "<p:metadata><p:dc-metadata/></p:metadata>",
            "<p:metadata><p:dc-metadata/><p:x-metadata/></p:metadata>",
        ] {
            let edited = edit(&package(block), "book.opf", &options).unwrap();
            let doc = parse_xml(&edited, "book.opf").unwrap();
            let fields = read(doc.root_element());
            assert_eq!(fields.titles, ["Título"]);
            assert_eq!(fields.languages, ["pt-BR"]);
            assert!(fields.editors.is_empty());
            assert_eq!(
                fields.contributors.as_slice(),
                std::slice::from_ref(options.contributor.as_ref().unwrap())
            );
            assert_eq!(fields.credits, [credit]);
            assert_eq!(edit(&edited, "book.opf", &options).unwrap(), edited);
        }
    }

    #[test]
    fn free_text_credits_preserve_prior_metadata_and_do_not_create_contributors() {
        let legacy =
            "<p:meta id='keep' name='minami:review-credit' content='Edited MTL by A &amp; B'/>";
        let source = package(&format!(
            "<p:metadata><p:dc-metadata/><p:x-metadata>{legacy}</p:x-metadata></p:metadata>"
        ));
        let options = MetadataEdits {
            credits: vec!["Edited MTL by A & B".into(), "Digital edition".into()],
            ..Default::default()
        };
        let edited = edit(&source, "book.opf", &options).unwrap();
        assert!(edited.contains(legacy));
        let doc = parse_xml(&edited, "book.opf").unwrap();
        let fields = read(doc.root_element());
        assert_eq!(fields.credits, ["Edited MTL by A & B", "Digital edition"]);
        assert!(fields.contributors.is_empty());
    }

    #[test]
    fn contributors_can_have_an_optional_role_without_a_credit_line() {
        let mut source = package("<p:metadata/>");
        for role in [None, Some("trl"), Some("oth.lettering"), Some("trl")] {
            let options = MetadataEdits {
                contributor: Some(Contributor {
                    name: "Team".into(),
                    role: role.map(str::to_owned),
                }),
                ..Default::default()
            };
            source = edit(&source, "book.opf", &options).unwrap();
        }
        let doc = parse_xml(&source, "book.opf").unwrap();
        let fields = read(doc.root_element());
        assert!(fields.credits.is_empty());
        assert_eq!(
            fields
                .contributors
                .iter()
                .map(|c| c.role.as_deref())
                .collect::<Vec<_>>(),
            [None, Some("trl"), Some("oth.lettering")]
        );
    }

    #[test]
    fn rejects_invalid_edits() {
        let source = package("<p:metadata/>");
        for options in [
            MetadataEdits::default(),
            MetadataEdits {
                contributor: Some(Contributor {
                    name: "Team".into(),
                    role: Some("123".into()),
                }),
                ..Default::default()
            },
            MetadataEdits {
                credits: vec![" \t ".into()],
                ..Default::default()
            },
            MetadataEdits {
                title: Some("bad\u{1}title".into()),
                ..Default::default()
            },
            MetadataEdits {
                language: Some("pt_BR".into()),
                ..Default::default()
            },
        ] {
            assert!(edit(&source, "book.opf", &options).is_err());
        }
    }
}
