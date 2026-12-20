# Minami

Minami is an offline Rust CLI and library for inspecting, extracting, validating, and rebuilding EPUB 2 and 3 books using the X 1.0 XHTML rules. It prepares translation files for external tools and checks their structure before rebuilding the book.

Minami does not translate text automatically, translate metadata or attributes, or guarantee translation quality. It rejects XHTML and ZIP features outside its documented supported subset; it does not promise compatibility with every EPUB.

EPUB 3 packages use OPF version `3.0` and one XHTML manifest item with the `nav` property. Minami reads links from its `nav epub:type="toc"` list. Extraction includes the navigation XHTML. A legacy NCX in the same book is preserved unchanged. Reading documents must be local XHTML. MathML, ruby and multimedia elements remain unsupported.

Install Rust 1.88 or newer, then build with:

```bash
cargo build --release --locked
```

Complete workflow:

```bash
minami inspect book.epub
minami extract book.epub --output work/
# Translate work/source.json externally into translated.json.
minami validate book.epub --control work/control.json --translation translated.json
minami build book.epub --control work/control.json --translation translated.json --output translated.epub
```

Use `metadata` to edit the book title or language, add contributors, or save credits in your own words.

```bash
minami metadata book.epub --credit "Cover design by the art team" --output credited.epub
minami inspect credited.epub
```

Each `--credit` stores the text exactly as supplied. To list a person or team in the book metadata, use `--contributor "Team name"`. Add `--role trl` for a translator or `--role ill` for an illustrator when applicable.

Use `toc` to export or edit the table of contents (NCX for EPUB 2, XHTML for EPUB 3) from JSON or CLI flags:

```bash
minami toc book.epub --export --output toc.json
# Edit toc.json, then apply it (optionally overriding entries or docTitle):
minami toc book.epub --from-json toc.json --set 0="Sumário" --title "Título do livro" --output translated-toc.epub
```

Extraction translates supported XHTML inline content and preserves its original markup and attributes during reconstruction. Unknown XHTML elements are rejected.

For section batches and detailed usage, limits, and supported features, see [docs/development.md](docs/development.md). The [architecture](docs/architecture.md) and [X 1.0 contract](docs/x-format.md) describe the implementation and file format.
