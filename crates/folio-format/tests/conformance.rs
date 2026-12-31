mod common;

use folio_format::parse;
use std::path::Path;
use std::{fs, str};

#[test]
fn corpus_trees() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    let mut cases = Vec::new();
    for entry in fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("fdoc") => cases.push(path),
            Some("tree") => assert!(path.with_extension("fdoc").is_file(), "{path:?}"),
            _ => {}
        }
    }
    assert!(cases.len() >= 80);
    cases.sort();
    for path in cases {
        let bytes = fs::read(&path).unwrap();
        let source = str::from_utf8(&bytes).unwrap();
        let document = parse(source);
        // `FOLIO_BLESS_CORPUS=1` writes the trees; review every changed tree.
        if std::env::var_os("FOLIO_BLESS_CORPUS").is_some() {
            fs::write(path.with_extension("tree"), document.dump_tree()).unwrap();
        }
        let expected = fs::read_to_string(path.with_extension("tree")).unwrap();
        assert_eq!(document.dump_tree(), expected, "{}", path.display());
        common::check(&document);
        assert_eq!(document.source().as_bytes(), bytes);
    }
}

fn spec() -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/spec.md"))
        .unwrap()
}

/// Every fenced block with the given info string, as its exact text.
fn spec_blocks(spec: &str, info: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<(&str, String)> = None;
    for line in spec.lines() {
        match &mut open {
            Some((fence, text)) => {
                if line == *fence {
                    blocks.push(std::mem::take(text));
                    open = None;
                } else {
                    text.push_str(line);
                    text.push('\n');
                }
            }
            None => {
                let fence = line.trim_end_matches(|c: char| c != '`');
                if fence.len() >= 3 && line[fence.len()..] == *info {
                    open = Some((fence, String::new()));
                }
            }
        }
    }
    assert!(open.is_none(), "unclosed {info} block in the spec");
    blocks
}

#[test]
fn spec_examples_are_corpus_cases() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    let cases: Vec<Vec<u8>> = fs::read_dir(corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "fdoc"))
        .map(|path| fs::read(path).unwrap())
        .collect();
    let blocks = spec_blocks(&spec(), "folio");
    assert!(blocks.len() >= 10);
    for block in blocks {
        assert!(
            cases.iter().any(|case| *case == block.as_bytes()),
            "this spec example is not a corpus case:\n{block}"
        );
    }
}

#[test]
fn spec_names_every_corpus_case() {
    let spec = spec();
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    for entry in fs::read_dir(corpus).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "fdoc") {
            let stem = path.file_stem().unwrap().to_str().unwrap();
            assert!(
                spec.contains(&format!("`{stem}`")),
                "the spec does not name the corpus case {stem}"
            );
        }
    }
}

#[test]
fn spec_field_examples_are_valid() {
    for block in spec_blocks(&spec(), "json") {
        // The others are who made the tracked changes, and the list of a folio with its places.
        let others = ["\"documents\"", "\"com.synckhub.folio\"", "\"places\""];
        if !others.iter().any(|other| block.contains(other)) {
            folio_format::Fields::from_json(block.as_bytes())
                .unwrap_or_else(|error| panic!("{error}:\n{block}"));
        }
    }
}

#[test]
fn spec_worked_example_displays_as_written() {
    use folio_format::{Evaluation, FormulaResult, NumberingStyle, document_clause_numbers};

    let spec = spec();
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/format/corpus/spec-worked-example.fdoc"),
    )
    .unwrap();
    let document = parse(&source);
    let numbers: Vec<_> = document_clause_numbers([&document], &NumberingStyle::default())
        .map(|(_, number)| number.display.into_owned())
        .collect();
    assert_eq!(numbers, ["1.", "1.1", "1.2", "2."]);
    assert_eq!(folio_format::reference_text(&numbers[0]), "1");

    let (_, example) = spec.split_once("## Appendix B").unwrap();
    let files = ["settings.json", "fields/parties.json", "fields/sale.json"].map(|file| {
        let (_, after) = example.split_once(&format!("`{file}`:\n")).unwrap();
        (file, spec_blocks(after, "json").swap_remove(0))
    });
    let files = files.iter().map(|(file, json)| (*file, json.as_bytes()));
    let fields = folio_format::Fields::from_entries(files).unwrap();
    let mut evaluation = Evaluation::new(&fields);
    assert_eq!(
        evaluation.inline(" sale.price | words_and_figures"),
        FormulaResult::Filled("four hundred and fifty thousand pounds (£450,000.00)".into())
    );
    for (name, shown) in [
        ("sale.date", "15 April 2027"),
        ("parties.seller", "Elin Voss"),
        ("sale.shares", "600"),
    ] {
        assert_eq!(fields.value(name), Some(shown));
        assert!(spec.contains(shown));
    }
}

#[test]
fn spec_display_examples_hold() {
    use folio_format::{Evaluation, Fields, FormulaResult};

    let fields = Fields::from_json(
        br#"{
  "number": { "type": "number", "value": "1000.50" },
  "gbp": { "type": "money", "currency": "GBP", "value": "-12.00" },
  "bhd": { "type": "money", "currency": "BHD", "value": "450000.000" },
  "usd": { "type": "money", "currency": "USD", "value": "2.01" },
  "eur": { "type": "money", "currency": "EUR", "value": "1.00" },
  "jpy": { "type": "money", "currency": "JPY", "value": "100" },
  "bhd_small": { "type": "money", "currency": "BHD", "value": "12.500" },
  "yes": { "type": "yesno", "value": true }
}"#,
    )
    .unwrap();
    for (name, shown) in [
        ("number", "1,000.50"),
        ("gbp", "-£12.00"),
        ("bhd", "BHD 450,000.000"),
        ("yes", "Yes"),
    ] {
        assert_eq!(fields.value(name), Some(shown), "{name}");
    }
    let mut evaluation = Evaluation::new(&fields);
    for (body, shown) in [
        ("1234 | words", "one thousand two hundred and thirty-four"),
        ("2.5 | words", "two point five"),
        ("usd | words", "two US dollars and 1 cent"),
        ("eur | words", "one euro"),
        ("jpy | words", "one hundred yen"),
        ("bhd_small | words", "twelve point five BHD"),
        ("0.25 | percent", "25%"),
        ("1000.250 | number", "1,000.25"),
    ] {
        assert_eq!(
            evaluation.inline(body),
            FormulaResult::Filled(shown.into()),
            "{body}"
        );
    }
}
