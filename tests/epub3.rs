#[allow(dead_code)]
mod support;
use minami::*;
use std::{fs, io::Read};
use support::*;

const PACKAGE: &str = r##"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="book">test</dc:identifier><dc:title>Book</dc:title><dc:language>en</dc:language>
<dc:creator id="ed">Editor</dc:creator><meta refines="#ed" property="role" scheme="marc:relators">edt</meta>
<meta property="dcterms:modified">2025-01-01T00:00:00Z</meta></metadata>
<manifest>
<item id="nav" properties="nav" href="Index/nav.xhtml" media-type="application/xhtml+xml"/>
<item id="body" href="Text/Body.xhtml" media-type="application/xhtml+xml"/>
</manifest><spine><itemref idref="body"/></spine></package>"##;
const NAV: &str = r#"<!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml" xmlns:e="http://www.idpf.org/2007/ops">
<head><title>Contents</title></head><body>
<nav e:type="toc"><h1>Contents</h1><ol>
<li id="top"><a href="../Text/Body.xhtml#one"><span>First</span></a>
<ol><li><a href="../Text/Body.xhtml#two">Second</a></li></ol></li>
</ol></nav>
<nav e:type="landmarks"><ol><li><a e:type="bodymatter" href="../Text/Body.xhtml">Start</a></li></ol></nav>
</body></html>"#;
const BODY: &str = r#"<!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Book</title></head><body><main><section epub:type="chapter" id="one"><header><h1>One</h1></header>
<p>Hello <mark>world</mark>!</p><section id="two"><figure><figcaption>Caption</figcaption></figure></section></section></main></body></html>"#;

fn files(opf: &str, nav: &str) -> Vec<Entry> {
    vec![
        entry("mimetype", "application/epub+zip"),
        entry("META-INF/container.xml", CONTAINER),
        entry("OEBPS/content.opf", opf),
        entry("OEBPS/Index/nav.xhtml", nav),
        entry("OEBPS/Text/Body.xhtml", BODY),
    ]
}

#[test]
fn translate_without_ncx() {
    let book = Fixture::new(files(PACKAGE, NAV));
    let r = inspect_epub(&book.path).unwrap();
    assert_eq!(r.epub_version, "3.0");
    assert_eq!(r.navigation.len(), 2);
    assert_eq!(r.navigation[0].id.as_deref(), Some("top"));
    assert_eq!(r.navigation[1].depth, 1);
    assert_eq!(r.navigation[1].fragment.as_deref(), Some("two"));
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("work");
    extract_epub(&book.path, &work).unwrap();
    let control = work.join("control.json");
    let response = work.join("source.json");
    let translated = fs::read_to_string(&response)
        .unwrap()
        .replace("Hello", "Olá")
        .replace("First", "Primeiro");
    fs::write(&response, translated).unwrap();
    let responses = [response];
    validate_epub(&book.path, &control, &responses, None).unwrap();
    let out = tmp.path().join("out.epub");
    build_epub(&book.path, &control, &responses, &out).unwrap();
    let report = inspect_epub(&out).unwrap();
    assert_eq!(report.navigation[0].title, "Primeiro");
    assert_eq!(report.navigation[1], r.navigation[1]);
    let mut zip = zip::ZipArchive::new(fs::File::open(out).unwrap()).unwrap();
    let mut body = String::new();
    zip.by_name("OEBPS/Text/Body.xhtml")
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    assert_eq!(body, BODY.replace("Hello", "Olá"));
}

#[test]
fn edit_navigation_and_metadata() {
    let book = Fixture::new(files(PACKAGE, NAV));
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out.epub");
    let mut toc = read_toc(&book.path).unwrap();
    assert_eq!(toc.doc_title.as_deref(), Some("Contents"));
    toc.doc_title = Some("Sumário".into());
    toc.entries[0].title = "Um & dois".into();
    edit_toc(&book.path, &toc, &out).unwrap();
    assert_eq!(read_toc(&out).unwrap(), toc);
    let updated = tmp.path().join("updated.epub");
    edit_metadata(
        &out,
        &MetadataEdits {
            title: Some("Livro".into()),
            contributor: Some(Contributor {
                name: "Ana".into(),
                role: Some("trl".into()),
            }),
            ..Default::default()
        },
        &updated,
    )
    .unwrap();
    let metadata = inspect_epub(&updated).unwrap().metadata;
    assert_eq!(metadata.titles, ["Livro"]);
    assert_eq!(metadata.contributors[0].role.as_deref(), Some("trl"));
    assert_eq!(metadata.editors, ["Editor"]);
}

#[test]
fn rejects_bad_navigation() {
    for (opf, nav) in [
        (PACKAGE.replace("properties=\"nav\"", ""), NAV.into()),
        (
            PACKAGE.replace("id=\"body\"", "id=\"body\" properties=\"nav\""),
            NAV.into(),
        ),
        (PACKAGE.into(), NAV.replace("landmarks", "toc")),
        (PACKAGE.into(), NAV.replace("toc", "page-list")),
        (PACKAGE.into(), NAV.replace("../Text/", "../../../Text/")),
        (PACKAGE.into(), NAV.replace("Body.xhtml", "missing.xhtml")),
    ] {
        assert!(inspect_epub(&Fixture::new(files(&opf, &nav)).path).is_err());
    }
}

#[test]
fn nav_takes_priority_over_legacy_ncx() {
    let opf = PACKAGE
        .replace(
            "<manifest>",
            r#"<manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#,
        )
        .replace("<spine>", r#"<spine toc="ncx"><itemref idref="nav"/>"#)
        .replace("properties=\"nav\"", "properties=\"scripted nav\"");
    let mut data = files(&opf, NAV);
    data.push(entry("OEBPS/toc.ncx", NCX));
    let book = Fixture::new(data);
    let r = inspect_epub(&book.path).unwrap();
    assert_eq!(r.navigation.len(), 2);
    assert_eq!(r.navigation[0].id.as_deref(), Some("top"));
    let dir = tempfile::tempdir().unwrap();
    extract_epub(&book.path, &dir.path().join("work")).unwrap();
}
