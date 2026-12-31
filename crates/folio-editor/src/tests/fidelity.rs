use std::{fs, path::Path};

use folio_package::Folio;
use proptest::prelude::*;

use super::Document;
use crate::projection::Projection;

fn project(document: &Document) {
    let source = document.buffer.text();
    let projection = Projection::new(&source);
    for root in 0..=projection.syntax.blocks().len() {
        for markup in [false, true] {
            for block in projection.blocks(root, markup) {
                for block in block.inline_blocks() {
                    for display in block.carets() {
                        let _ = block.display_at(block.source_at(display));
                    }
                }
            }
        }
    }
}

fn projected_bytes(bytes: &[u8]) -> Vec<u8> {
    let document = Document::from_bytes(bytes).unwrap();
    project(&document);
    document.bytes()
}

fn loose_round_trip(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    // Standalone Folio Text uses the same byte reader and writer as plain files.
    if path.extension().is_some_and(|ext| ext == "fdoc") {
        let opened = fs::read(path).unwrap();
        folio_package::write_file(path, &projected_bytes(&opened)).unwrap();
    } else {
        let mut folio = Folio::open(path).unwrap();
        let opened = folio.main_text().unwrap();
        folio
            .write_main_text(&projected_bytes(opened.as_bytes()))
            .unwrap();
    }
    assert_eq!(fs::read(path).unwrap(), bytes);
}

fn package_round_trip(path: &Path) {
    let original = fs::read(path).unwrap();
    let mut folio = Folio::open(path).unwrap();
    let documents = folio.documents().to_vec();
    let texts: Vec<_> = documents
        .iter()
        .map(|doc| {
            let text = folio.document_text(doc.file()).unwrap();
            (doc.file(), projected_bytes(text.as_bytes()))
        })
        .collect();
    let edits: Vec<_> = texts
        .iter()
        .map(|(file, bytes)| (*file, bytes.as_slice()))
        .collect();
    folio.write_documents(&documents, &edits, None).unwrap();
    assert_eq!(fs::read(path).unwrap(), original);
    let copy = path.with_file_name("Copy.folio");
    folio
        .save_copy_with_documents(&copy, &documents, &edits, None)
        .unwrap();
    assert_eq!(fs::read(&copy).unwrap(), original);
    fs::remove_file(copy).unwrap();
}

fn all_file_types(directory: &Path, bytes: &[u8]) {
    for name in ["Source.fdoc", "Source.md", "Source.txt"] {
        loose_round_trip(&directory.join(name), bytes);
    }
    let package = directory.join("Package.folio");
    Folio::create(&package, std::str::from_utf8(bytes).unwrap()).unwrap();
    package_round_trip(&package);
    fs::remove_file(package).unwrap();
}

#[test]
fn all_corpus_and_starter_documents_save_unchanged() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let temp = tempfile::tempdir().unwrap();
    for entry in fs::read_dir(root.join("docs/format/corpus")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "fdoc") {
            all_file_types(temp.path(), &fs::read(path).unwrap());
        }
    }
    for entry in fs::read_dir(root.join("templates")).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&path).unwrap() {
            let file = entry.unwrap().path();
            if file.extension().is_some_and(|ext| ext == "fdoc") {
                for name in ["Source.fdoc", "Source.md", "Source.txt"] {
                    loose_round_trip(&temp.path().join(name), &fs::read(&file).unwrap());
                }
            }
        }
        let package = temp.path().join("Template.folio");
        folio_package::build_template(&path, &package).unwrap();
        package_round_trip(&package);
        fs::remove_file(package).unwrap();
    }
}

#[test]
fn very_long_utf8_lines_save_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let source = format!(
        "\u{feff}{}\r\n{}",
        "a\tאe\u{301}🧑🏽‍⚖️\u{a0}".repeat(8192),
        "end"
    );
    all_file_types(temp.path(), source.as_bytes());
}

fn fragments() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => prop::sample::select(vec![
            "\r\n", "\n", "\r", "\t", " ", "\u{a0}", "\u{feff}", "אב", "e\u{301}", "🧑🏽‍⚖️",
            "# heading", "#. clause {start=4 #label}", "[footnote: note]", "[footnote: a \\ b]",
            "|= **head** |= col |", "| value | {{=1+2}} |", "[text](url)", "[](#label)",
            "```rust", "```", "![a](b \"caption\")", "**", "\0", "\\",
        ]).prop_map(str::to_owned),
        2 => any::<char>().prop_map(|ch| ch.to_string()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]
    #[test]
    fn generated_documents_save_byte_exact_after_projection(
        source in prop::collection::vec(fragments(), 0..64),
        bom in any::<bool>(),
        lines in prop::collection::vec(0..3usize, 1..5),
        final_newline in any::<bool>(),
    ) {
        let temp = tempfile::tempdir().unwrap();
        let mut bytes = if bom { String::from("\u{feff}") } else { String::new() };
        let source = source.concat();
        let pieces: Vec<_> = source.split('\n').collect();
        for (index, piece) in pieces.iter().enumerate() {
            bytes.push_str(piece);
            if index + 1 < pieces.len() || final_newline {
                bytes.push_str(["\n", "\r\n", "\r"][lines[index % lines.len()]]);
            }
        }
        all_file_types(temp.path(), bytes.as_bytes());
    }
}
