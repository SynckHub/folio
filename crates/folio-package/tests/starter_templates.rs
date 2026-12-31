use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use folio_format::{
    Document, Evaluation, FieldValue, FormulaResult, formula_references, parse, terms,
};
use folio_package::{DiagnosticKind, Folio, build_template, check};

#[test]
fn starter_templates_open_and_have_only_unfilled_diagnostics() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    let packed = tempfile::tempdir().unwrap();
    for (name, expected_names) in [
        ("Memo", &["Memo"][..]),
        ("Letter", &["Letter"][..]),
        ("Mutual NDA", &["Mutual NDA"][..]),
        (
            "Services Agreement",
            &["Agreement", "Schedule 1 · Fees"][..],
        ),
        ("Board Minutes", &["Minutes"][..]),
        (
            "Tour of Folio",
            &["Cover Page", "Contents", "Start Here"][..],
        ),
        (
            "Share Purchase Agreement",
            &[
                "Agreement",
                "Schedule 1 · Warranties",
                "Schedule 2 · Completion Deliverables",
                "Disclosure Letter",
            ][..],
        ),
    ] {
        let dir = root.join(name);
        let path = packed.path().join(format!("{name}.folio"));
        build_template(&dir, &path).unwrap();
        let package = Folio::open(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
        let names: Vec<_> = package
            .documents()
            .iter()
            .map(|entry| entry.name())
            .collect();
        assert_eq!(names, expected_names, "{name}");
        let parts: Vec<_> = package
            .documents()
            .iter()
            .map(|entry| {
                let path = entry.file();
                (
                    path,
                    parse_part(&dir, path, &package.document_text(path).unwrap()),
                )
            })
            .collect();

        let labels: BTreeMap<_, _> = parts
            .iter()
            .flat_map(|(_, document)| document.labels())
            .collect();
        let mut expected = BTreeSet::new();
        for (path, document) in &parts {
            for reference in document.cross_references() {
                let target = labels
                    .get(reference.target)
                    .unwrap_or_else(|| panic!("{name}/{path}: missing label {}", reference.target));
                if reference.text.is_none_or(|text| text.text().is_empty()) {
                    assert!(
                        target.number().is_some(),
                        "{name}/{path}: unnumbered target {}",
                        reference.target
                    );
                }
            }
            for field in document.fields() {
                let span = field.node.span();
                expected.insert((Path::new(path), span.start, span.end, field.name));
            }
        }
        assert!(!expected.is_empty(), "{name}: no fields");

        let fields = package.fields().unwrap();
        let terms = terms(parts.iter().map(|(_, document)| document), fields);
        for term in &terms.terms {
            assert_eq!(term.definitions.len(), 1, "{name}: {}", term.name);
            assert!(!term.uses.is_empty(), "{name}: unused {}", term.name);
        }
        let undefined: Vec<_> = terms.undefined.iter().map(|phrase| &phrase.name).collect();
        assert!(undefined.is_empty(), "{name}: {undefined:?}");
        let declared: BTreeSet<_> = fields
            .iter()
            .map(|(key, value)| {
                if key == "title" {
                    assert!(value.display().is_some(), "{name}: title must be set");
                } else if !matches!(
                    name,
                    "Board Minutes" | "Share Purchase Agreement" | "Tour of Folio"
                ) {
                    assert!(value.display().is_none(), "{name}: {key} must start empty");
                }
                key
            })
            .collect();
        let used: BTreeSet<_> = expected
            .iter()
            .map(|&(_, _, _, key)| key)
            .chain(parts.iter().flat_map(|(_, document)| {
                document
                    .formulas()
                    .flat_map(|formula| formula.references().map(|(key, _)| key))
            }))
            .chain(
                fields
                    .iter()
                    .filter_map(|(_, field)| field.formula())
                    .flat_map(|formula| formula_references(formula).map(|(key, _)| key)),
            )
            .chain(["title"])
            // The sheet of the sellers uses it.
            .chain((name == "Share Purchase Agreement").then_some("price.per_share"))
            // A setting has no file before its name.
            .chain(
                fields
                    .iter()
                    .map(|(key, _)| key)
                    .filter(|key| !key.contains('.')),
            )
            .collect();
        assert_eq!(declared, used, "{name}");

        let diagnostics = check(&package);
        let actual: BTreeSet<_> = diagnostics
            .iter()
            .map(|diagnostic| match &diagnostic.kind {
                DiagnosticKind::UnfilledField(field) | DiagnosticKind::UnfilledFormula(field) => (
                    diagnostic.part.as_path(),
                    diagnostic.span.start,
                    diagnostic.span.end,
                    field.as_str(),
                ),
                _ => panic!("{name}: unexpected diagnostic: {diagnostic:?}"),
            })
            .collect();
        assert_eq!(actual.len(), diagnostics.len(), "{name}");
        let mut evaluation = Evaluation::new(fields);
        expected.retain(|&(_, _, _, key)| evaluation.field(key) == FormulaResult::Unfilled);
        if name == "Share Purchase Agreement" {
            let formula = parts[0].1.formulas().next().unwrap();
            let span = formula.node.span();
            let escrow = "price.total * price.escrow_rate | money";
            assert_eq!(formula.body.trim(), escrow);
            assert_eq!(parts[0].1.formulas().count(), 1);
            assert_eq!(
                evaluation.field("price.total").display(),
                Some("£750,000.00")
            );
            assert_eq!(
                fields
                    .get("price.escrow_rate")
                    .and_then(FieldValue::canonical),
                None
            );
            expected.insert((Path::new(parts[0].0), span.start, span.end, escrow));
        }
        assert_eq!(actual, expected, "{name}");
    }
}

fn parse_part(dir: &Path, path: &str, source: &str) -> Document {
    let file = dir.join(path);
    let original = fs::read(&file).unwrap();
    assert!(!original.contains(&b'\r'), "{}", file.display());
    let document = parse(source);
    let reconstructed: String = document
        .blocks()
        .flat_map(|block| std::iter::once(block).chain(block.descendants()))
        .filter(|node| node.children().next().is_none())
        .map(|leaf| leaf.text())
        .collect();
    assert_eq!(reconstructed.as_bytes(), original, "{}", file.display());
    document
}
