use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use folio_format::{Fields, Resources};
use folio_package::Folio;
use serde_json::{Value, json};
use sheet_core::Book;
use sheet_format::Package;
use sheet_links::windows::{Windows, WithSheets};
use tempfile::tempdir;

#[test]
fn imports_the_word_fixture_and_exports_the_same_bytes_as_the_libraries() {
    let temp = tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../folio-docx/tests/fixtures/equipment-loan-word.docx");
    let path = temp.path().join("Agreement.folio");
    let import = success(run([
        "import".as_ref(),
        fixture.as_os_str(),
        path.as_os_str(),
    ]));
    let expected = folio_docx::import(&fs::read(fixture).unwrap()).unwrap();
    let package = Folio::open(&path).unwrap();
    assert_eq!(package.main_text().unwrap(), expected.documents[0].source);
    assert_eq!(package.fields(), Some(&expected.fields));
    let tracked = package.tracked().unwrap().unwrap();
    assert_eq!(tracked.label(), "Changes by Fixture Author");
    assert_eq!(
        tracked
            .document_text(package.documents()[0].id())
            .unwrap()
            .unwrap(),
        expected.earlier.unwrap().documents[0].source
    );
    assert!(printed(&import).contains(&loss_report(&expected.losses)));
    for (name, bytes) in expected.assets {
        assert_eq!(package.asset(&name).unwrap(), bytes);
    }

    let document = folio_format::parse(&package.main_text().unwrap());
    let library_docx = folio_docx::export(&document, &package).unwrap();
    let library_pdf = folio_print::layout(&document, &package)
        .unwrap()
        .pdf()
        .unwrap();
    let docx_out = temp.path().join("Agreement.docx");
    let pdf_out = temp.path().join("Agreement.pdf");
    let docx = success(export(&path, &docx_out));
    success(export(&path, &pdf_out));

    let docx_bytes = fs::read(docx_out).unwrap();
    assert_eq!(docx_bytes, library_docx.bytes);
    assert!(printed(&docx).ends_with(&loss_report(&library_docx.losses)));
    assert_eq!(
        folio_docx::import(&docx_bytes).unwrap().documents[0].source,
        expected.documents[0].source
    );
    assert_eq!(fs::read(pdf_out).unwrap(), library_pdf);
}

#[test]
fn imports_docx_images_into_the_package() {
    let temp = tempdir().unwrap();
    let original = temp.path().join("Image.folio");
    let asset = include_bytes!("../../folio-docx/tests/fixtures/pixel.png");
    let mut package = Folio::create(&original, "![Image](assets/source.png)\n").unwrap();
    package.add_asset("assets/source.png", asset).unwrap();
    let word = temp.path().join("Image.docx");
    success(export(&original, &word));

    let imported = temp.path().join("Imported.folio");
    success(run([
        "import".as_ref(),
        word.as_os_str(),
        imported.as_os_str(),
    ]));
    let package = Folio::open(&imported).unwrap();
    assert_eq!(package.asset("assets/image1.png").unwrap(), asset);
    assert!(package.main_text().unwrap().contains("assets/image1.png"));
    success(run(["check".as_ref(), imported.as_os_str()]));
}

#[test]
fn check_reports_the_document_and_the_line_and_exits_one() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("Example.folio");
    let mut package = Folio::create(&dir, "# Draft\n\nCafé [link](#absent)\n").unwrap();
    let output = run(["check".as_ref(), dir.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        printed(&output),
        "Wrong:\n- Document 1, line 3: Undefined cross-reference \"absent\"\n"
    );

    package
        .write_main_text(b"# Draft {#absent}\n\nSee [link](#absent).\n")
        .unwrap();
    let output = success(run(["check".as_ref(), dir.as_os_str()]));
    assert_eq!(printed(&output), "Nothing is wrong.\n");
}

#[test]
fn all_starter_templates_parse_and_only_report_unfilled_values() {
    let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    let packed = tempdir().unwrap();
    let mut count = 0;
    for entry in fs::read_dir(templates).unwrap() {
        let entry = entry.unwrap();
        if !entry.file_type().unwrap().is_dir() {
            continue;
        }
        count += 1;
        let path = packed
            .path()
            .join(format!("{}.folio", entry.file_name().to_string_lossy()));
        folio_package::build_template(&entry.path(), &path).unwrap();
        let folio = Folio::open(&path).unwrap();
        let fields = folio.fields().unwrap();
        for document in folio.documents() {
            let source = folio.document_text(document.file()).unwrap();
            let parsed = folio_format::parse(&source);
            assert!(
                parsed.blocks().next().is_some(),
                "{:?}",
                path.join(document.file())
            );
        }

        let diagnostics = folio_package::check(&folio);
        let mut unfilled_formulas = 0;
        for diagnostic in &diagnostics {
            match &diagnostic.kind {
                folio_package::DiagnosticKind::UnfilledField(name) => {
                    assert!(
                        fields
                            .get(name)
                            .is_some_and(|field| field.display().is_none())
                    );
                }
                folio_package::DiagnosticKind::UnfilledFormula(expression) => {
                    assert_eq!(expression, "price.total * price.escrow_rate | money");
                    assert_eq!(entry.file_name(), "Share Purchase Agreement");
                    unfilled_formulas += 1;
                }
                other => panic!("{path:?}: {other:?}"),
            }
        }
        assert_eq!(
            unfilled_formulas,
            usize::from(entry.file_name() == "Share Purchase Agreement")
        );
        let output = run(["check".as_ref(), path.as_os_str()]);
        let report = printed(&output);
        assert_eq!(
            output.status.code(),
            Some(i32::from(!diagnostics.is_empty())),
            "{report}"
        );
        assert_eq!(
            report.lines().count(),
            diagnostics.len().max(1) + usize::from(!diagnostics.is_empty()),
            "{report}"
        );
        assert!(
            report
                .lines()
                .filter(|line| line.starts_with("- "))
                .all(|line| line.contains(": Unfilled field ")
                    || line.contains(": Unfilled formula ")),
            "{report}"
        );
    }
    assert!(count >= 7, "expected the seven starter templates");
}

#[test]
fn starter_templates_export_complete_pdfs_in_document_order() {
    let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    let temp = tempdir().unwrap();
    for (name, headings, expected_text) in [
        ("Memo", &["Legal Memorandum"][..], "Short Answer"),
        ("Letter", &["[letter.sender.name]"][..], "Yours sincerely,"),
        (
            "Mutual NDA",
            &["Mutual Non-Disclosure Agreement"][..],
            "9. Entire agreement",
        ),
        (
            "Services Agreement",
            &["Services Agreement", "Schedule 1 · Fees"][..],
            "Invoice trigger",
        ),
        ("Board Minutes", &["Board Minutes"][..], "Niko Verlan"),
        (
            "Tour of Folio",
            &["AN EXAMPLE TO PLAY WITH", "Contents", "Start here"][..],
            "five thousand one hundred pounds (£5,100.00)",
        ),
        (
            "Share Purchase Agreement",
            &[
                "Share Purchase Agreement",
                "Schedule 1 · Warranties",
                "Schedule 2 · Completion Deliverables",
                "Disclosure Letter",
            ][..],
            "Tomas Bellan",
        ),
    ] {
        let input = temp.path().join(format!("{name}.folio"));
        let output = temp.path().join(format!("{name}.pdf"));
        folio_package::build_template(&templates.join(name), &input).unwrap();
        let folio = Folio::open(&input).unwrap();
        let documents: Vec<_> = folio
            .documents()
            .iter()
            .map(|entry| {
                let path = entry.file();
                (
                    path,
                    folio_format::parse(&folio.document_text(path).unwrap()),
                )
            })
            .collect();
        let parts: Vec<_> = documents
            .iter()
            .map(|&(path, ref doc)| (Some(path), doc))
            .collect();
        let book = Book::open_package(&Package::open(&input).unwrap());
        let resources = WithSheets {
            from: &folio,
            windows: &Windows::new(),
            lists: &sheet_links::links::lists(
                &book,
                documents.iter().map(|(_, document)| document),
            ),
            alone: None,
        };
        let layout = folio_print::layout_documents(&parts, &resources).unwrap();
        assert_eq!(documents.len(), headings.len(), "{name}");
        let mut pages = (0..layout.page_count()).map(|page| layout.lines(page));
        for (index, ((path, _), heading)) in documents.iter().zip(headings).enumerate() {
            let first = pages
                .find_map(|lines| {
                    lines
                        .iter()
                        .find(|line| !line.text.is_empty())
                        .filter(|line| line.source.part.as_deref() == Some(path))
                })
                .unwrap_or_else(|| panic!("{name}: missing page start for {path}"));
            assert_eq!(first.text, *heading, "{name}");
            if index != 0 {
                assert_eq!(first.bounds.top, 72., "{name}/{path}");
            }
        }
        assert!(
            (0..layout.page_count())
                .flat_map(|page| layout.lines(page))
                .any(|line| line.text.contains(expected_text)),
            "{name}: missing {expected_text}"
        );
        assert!(
            layout.diagnostics().iter().all(|diagnostic| matches!(
                diagnostic.kind,
                folio_print::DiagnosticKind::UnfilledField(_)
                    | folio_print::DiagnosticKind::UnfilledFormula(_)
            )),
            "{name}: {:?}",
            layout.diagnostics()
        );
        success(export(&input, &output));
        assert_eq!(fs::read(&output).unwrap(), layout.pdf().unwrap(), "{name}");
    }
}

#[test]
fn check_prints_formula_errors_and_unfilled_results_with_locations() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("Formulas.folio");
    let fields = folio_format::Fields::from_json(
        br#"{
        "sums.input":{"type":"number"},
        "sums.unfilled":{"type":"number","formula":"sums.input * 2"},
        "sums.cycle":{"type":"number","formula":"sums.cycle"}
    }"#,
    )
    .unwrap();
    Folio::create_with_fields(
        &path,
        "Café {{= 1 / 0}}.\n{{= sums.input}} {{sums.unfilled}}.\n",
        &fields,
        &[],
    )
    .unwrap();
    let output = run(["check".as_ref(), path.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    let report = printed(&output);
    assert_eq!(report.lines().count(), 5, "{report}");
    for expected in [
        "fields/sums.json, line 5: Unfilled formula",
        "fields/sums.json, line 9: Formula error",
        "Calculated field cycle through sums.cycle",
        "Document 1, line 1: Formula error",
        "Division by zero",
        "Document 1, line 2: Unfilled formula",
    ] {
        assert!(report.contains(expected), "{expected}: {report}");
    }
}

#[test]
fn new_and_tree_use_one_folio_file() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("Draft.folio");
    success(run([
        "new".as_ref(),
        dir.as_os_str(),
        "--title".as_ref(),
        "Loan & security".as_ref(),
    ]));

    let folio = Folio::open(&dir).unwrap();
    let expected = "";
    assert_eq!(folio.main_text().unwrap(), expected);
    assert_eq!(
        folio.fields().unwrap().value("title"),
        Some("Loan & security")
    );
    let tree = success(run(["tree".as_ref(), dir.as_os_str()]));
    assert_eq!(
        tree.stdout,
        folio_format::parse(expected).dump_tree().as_bytes()
    );
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn text_renders_a_folio_and_git_diffs_only_the_changed_clause_and_field() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Agreement.folio");
    let source = "# Agreement\n#. Pay within 30 days.\n";
    let mut fields = Fields::from_json(
        br#"{"seller":"Briar Ltd","price":{"value":"150.00","type":"money","currency":"GBP"},"buyer":"Alder Ltd"}"#,
    )
    .unwrap();
    let mut folio = Folio::create_with_fields(
        &path,
        source,
        &fields,
        &[("assets/exhibits/sample.bin".into(), b"abc".to_vec())],
    )
    .unwrap();
    folio.add_document("Schedule", b"Terms apply.").unwrap();

    let original = fs::read(&path).unwrap();
    let output = success(run(["text".as_ref(), path.as_os_str()]));
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        concat!(
            "=== Document 1 (text.fdoc) ===\n",
            "# Agreement\n#. Pay within 30 days.\n",
            "=== Schedule (Schedule.fdoc) ===\n",
            "Terms apply.\n",
            "=== settings.json ===\n",
            "{\n",
            "  \"buyer\": \"Alder Ltd\",\n",
            "  \"price\": {\n",
            "    \"currency\": \"GBP\",\n",
            "    \"type\": \"money\",\n",
            "    \"value\": \"150.00\"\n",
            "  },\n",
            "  \"seller\": \"Briar Ltd\"\n",
            "}\n",
            "=== assets ===\n",
            "assets/exhibits/sample.bin 3 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
        )
        .as_bytes()
    );
    assert_eq!(fs::read(&path).unwrap(), original);

    let git = |args: &[&str]| {
        success(
            Command::new("git")
                .current_dir(temp.path())
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", temp.path().join("gitconfig"))
                .env("FOLIO_TEST_CLI", env!("CARGO_BIN_EXE_folio-cli"))
                .args(args)
                .output()
                .unwrap(),
        )
    };
    git(&["init", "-q", "--template="]);
    fs::write(temp.path().join(".gitattributes"), "*.folio diff=folio\n").unwrap();
    git(&[
        "config",
        "--local",
        "diff.folio.textconv",
        "\"$FOLIO_TEST_CLI\" text",
    ]);
    git(&["add", "--", "Agreement.folio"]);

    fields.set("buyer", "Cedar Ltd").unwrap();
    folio
        .write_document(
            None,
            Some(source.replace("30", "45").as_bytes()),
            Some(&fields),
        )
        .unwrap();
    let updated = fs::read(&path).unwrap();
    let output = git(&[
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--",
        "Agreement.folio",
    ]);
    assert!(output.stderr.is_empty());
    let diff = std::str::from_utf8(&output.stdout).unwrap();
    let changes: Vec<_> = diff
        .split('\n')
        .skip_while(|line| !line.starts_with("@@ "))
        .filter(|line| line.starts_with(['+', '-']))
        .collect();
    assert_eq!(
        changes,
        [
            "-#. Pay within 30 days.",
            "+#. Pay within 45 days.",
            "-  \"buyer\": \"Alder Ltd\",",
            "+  \"buyer\": \"Cedar Ltd\",",
        ],
        "{diff}"
    );
    assert_eq!(fs::read(&path).unwrap(), updated);
}

#[test]
fn package_fields_drive_check_pdf_and_word_exports() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("Deal.folio");
    let source = "Dear {{buyer}} and {{seller}}.\n";
    let fields = Fields::from_json(
        br#"{"title":"New title","buyer":"Rowan LLC","seller":"","Bad":"wrong"}"#,
    )
    .unwrap();
    let mut folio = Folio::create_with_fields(&input, source, &fields, &[]).unwrap();
    let mut documents = folio.documents().to_vec();
    documents.push(folio_package::FolioDocument::new("Annex.fdoc".into()).unwrap());
    folio
        .write_documents(
            &documents,
            &[("Annex.fdoc", b"Annex for {{buyer}}.\n")],
            None,
        )
        .unwrap();
    let result = run(["check".as_ref(), input.as_os_str()]);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        printed(&result),
        "Wrong:\n- settings.json, line 1: Invalid field name \"Bad\"\n- Document 1, line 1: Unfilled field \"seller\"\n"
    );

    let pdf = temp.path().join("Deal.pdf");
    let result = success(export(&input, &pdf));
    assert_eq!(
        printed(&result),
        format!(
            "Created {}.\nDocument 1, line 1: Unfilled field: seller\n",
            pdf.display()
        )
    );
    let package = Folio::open(&input).unwrap();
    let agreement = folio_format::parse(source);
    let annex = folio_format::parse(&package.document_text("Annex.fdoc").unwrap());
    let layout = folio_print::layout_documents(
        &[
            (Some("text.fdoc"), &agreement),
            (Some("Annex.fdoc"), &annex),
        ],
        &package,
    )
    .unwrap();
    assert_eq!(layout.page_count(), 2);
    assert_eq!(layout.lines(1)[0].text, "Annex for Rowan LLC.");
    assert_eq!(
        layout
            .lines(0)
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["Dear Rowan LLC and [seller]."]
    );
    let pdf_bytes = fs::read(&pdf).unwrap();
    assert_eq!(pdf_bytes, layout.pdf().unwrap());
    let title = b"/Title(New title)";
    assert!(pdf_bytes.windows(title.len()).any(|bytes| bytes == title));

    let word = temp.path().join("Deal.docx");
    success(export(&input, &word));
    let exported = folio_docx::import(&fs::read(word).unwrap()).unwrap();
    assert_eq!(exported.fields.value("title"), Some("New title"));
    assert_eq!(
        exported.texts().collect::<Vec<_>>(),
        [
            "Dear Rowan LLC and ==\\[seller]==.\n",
            "Annex for Rowan LLC.\n"
        ]
    );
}

#[test]
fn export_says_what_is_open_and_replaces_only_when_told() {
    let temp = tempdir().unwrap();
    let plain = temp.path().join("Draft.md");
    fs::write(&plain, "Dear {{buyer}}\n").unwrap();
    let output = temp.path().join("Draft.pdf");
    assert!(!export(&plain, &output).status.success());
    assert!(!output.exists());

    let input = temp.path().join("Draft.folio");
    let mut folio = Folio::create(&input, "# Draft\n\nDear {{buyer}}\n").unwrap();
    let result = success(export(&input, &output));
    assert!(printed(&result).ends_with("Document 1, line 3: Unfilled field: buyer\n"));
    let made = fs::read(&output).unwrap();
    assert!(made.starts_with(b"%PDF-"));

    let mut fields = Fields::default();
    fields.set("buyer", "Rowan LLC").unwrap();
    folio.write_fields(&fields).unwrap();
    assert!(!export(&input, &output).status.success());
    assert_eq!(fs::read(&output).unwrap(), made);
    success(run([
        "export".as_ref(),
        input.as_os_str(),
        output.as_os_str(),
        "--replace".as_ref(),
    ]));
    assert_ne!(fs::read(&output).unwrap(), made);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = fs::metadata(temp.path()).unwrap().permissions().mode() & 0o666;
        let file = fs::metadata(&output).unwrap().permissions().mode() & 0o777;
        assert_eq!(file, folder);
    }
}

fn export(input: &Path, output: &Path) -> Output {
    run(["export".as_ref(), input.as_os_str(), output.as_os_str()])
}

#[test]
fn brings_two_versions_together_and_says_what_both_changed() {
    let temp = tempdir().unwrap();
    let path = |name: &str| temp.path().join(name);
    let sheet = |food: &str, last: &str| {
        format!(
            "::: grid Plan {{rows=3 columns=2}}\n| Rent | 10\n| Food | {food}\n| Total | {last}\n:::\n"
        )
    };
    let versions = [
        ("base.fsheet", sheet("20", "=SUM(B1:B2)")),
        ("mine.fsheet", sheet("21", "=SUM(B1:B2)")),
        ("theirs.fsheet", sheet("22", "=SUM(B1:B2)*2")),
    ];
    for (name, text) in &versions {
        fs::write(path(name), text).unwrap();
    }
    let merge = |more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_folio-cli"))
            .current_dir(temp.path())
            .args(["merge", "base.fsheet", "mine.fsheet", "theirs.fsheet"])
            .args(more)
            .output()
            .unwrap()
    };
    let report = |output: &Output| -> Value { serde_json::from_slice(&output.stdout).unwrap() };

    // Without a file to make it only says it.
    let output = merge(&[]);
    assert_eq!(output.status.code(), Some(1));
    let said = report(&output);
    let id = said["cases"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        said["cases"],
        json!([{
            "id": id,
            "part": {"id": "00000000000000000000000000000001", "name": "Sheet", "kind": "sheet"},
            "where": "Plan!B2",
            "what": "cell",
            "kind": "both_changed",
            "base": "20",
            "mine": "21",
            "theirs": "22",
            "in_result": "mine",
            "chosen": false,
        }])
    );
    assert_eq!(said["version"], 1);
    assert_eq!(said["changes"]["mine"].as_array().unwrap().len(), 1);
    assert_eq!(said["changes"]["theirs"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 3);

    // With a case that nobody chose it is made all the same.
    let output = merge(&["--output", "open.fsheet"]);
    assert_eq!(output.status.code(), Some(1));
    let made = fs::read_to_string(path("open.fsheet")).unwrap();
    assert_eq!(made, sheet("21", "=SUM(B1:B2)*2"));

    let take = format!("{id}=theirs");
    let output = merge(&["--take", &take, "--output", "chosen.fsheet"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(report(&output)["cases"][0]["chosen"], true);
    let made = fs::read_to_string(path("chosen.fsheet")).unwrap();
    assert_eq!(made, sheet("22", "=SUM(B1:B2)*2"));

    // What cannot be done writes nothing, and no file is replaced.
    fs::write(path("broken.folio"), "no folio").unwrap();
    for (more, said) in [
        (vec!["--output", "open.fsheet"], "already"),
        (vec!["--output", "mine.fsheet"], "already"),
        (vec!["--output", "new.folio"], "not the same kind"),
        (
            vec!["--take", "other=mine", "--output", "new.fsheet"],
            "no case `other`",
        ),
        (
            vec!["--take", &id, "--output", "new.fsheet"],
            "does not say what to take",
        ),
    ] {
        let output = merge(&more);
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(2), "{more:?} {error}");
        assert!(error.contains(said), "{error}");
        assert!(output.stdout.is_empty());
    }
    let broken = path("broken.folio");
    let output = run(["merge", "", "", ""].map(|word| match word {
        "" => broken.as_os_str(),
        word => word.as_ref(),
    }));
    assert_eq!(output.status.code(), Some(2));
    assert!(!path("new.fsheet").exists() && !path("new.folio").exists());
    assert_eq!(
        fs::read_to_string(path("open.fsheet")).unwrap(),
        sheet("21", "=SUM(B1:B2)*2")
    );
    for (name, text) in versions {
        assert_eq!(fs::read_to_string(path(name)).unwrap(), text);
    }
}

fn run<const N: usize>(args: [&OsStr; N]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_folio-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn printed(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "status: {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn loss_report(losses: &[folio_docx::Loss]) -> String {
    losses
        .iter()
        .map(|loss| format!("{}: {}\n", loss.location(), loss.kind))
        .collect()
}

#[test]
fn export_reads_the_reordered_three_document_list() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("Deal.folio");
    let mut folio = Folio::create(&input, "#. Agreement").unwrap();
    let mut documents = folio.documents().to_vec();
    for file in ["fees.fdoc", "annex.fdoc"] {
        documents.push(folio_package::FolioDocument::new(file.into()).unwrap());
    }
    folio
        .write_documents(
            &documents,
            &[("fees.fdoc", b"#. Fees"), ("annex.fdoc", b"#. Annex")],
            None,
        )
        .unwrap();
    documents.rotate_right(1);
    folio.write_documents(&documents, &[], None).unwrap();

    let word = temp.path().join("Deal.docx");
    success(export(&input, &word));
    let imported = folio_docx::import(&fs::read(word).unwrap()).unwrap();
    assert_eq!(
        imported.texts().collect::<Vec<_>>(),
        ["#. Annex\n", "#. Agreement\n", "#. Fees\n"],
    );

    let pdf = temp.path().join("Deal.pdf");
    success(export(&input, &pdf));
    let annex = folio_format::parse("#. Annex");
    let agreement = folio_format::parse("#. Agreement");
    let fees = folio_format::parse("#. Fees");
    let expected = folio_print::layout_documents(
        &[
            (Some("annex.fdoc"), &annex),
            (Some("text.fdoc"), &agreement),
            (Some("fees.fdoc"), &fees),
        ],
        &folio,
    )
    .unwrap();
    assert_eq!(expected.page_count(), 3);
    for (page, text) in ["1. Annex", "2. Agreement", "3. Fees"]
        .into_iter()
        .enumerate()
    {
        let line = &expected.lines(page)[0];
        assert_eq!(line.text, text);
        assert_eq!(line.bounds.top, 72.);
    }
    assert_eq!(fs::read(pdf).unwrap(), expected.pdf().unwrap());
}

#[test]
fn text_lists_each_documents_comment_threads() {
    use folio_package::{Comment, CommentAnchor, CommentThread};

    let temp = tempdir().unwrap();
    let path = temp.path().join("Agreement.folio");
    let source = "The price is £50.\n";
    let at = source.find("price").unwrap();
    let anchor = CommentAnchor::at(source, at..at + 5).unwrap();
    let comment = |author: &str, text: &str| {
        Comment::at(author.into(), "2026-12-02T09:00:00Z".into(), text.into()).unwrap()
    };
    let mut shared = CommentThread::new(anchor.clone(), comment("Alex", "Too high?")).unwrap();
    shared.shared = true;
    shared.comments.push(comment("Sam", "Agreed.\nLower it."));
    let mut internal = CommentThread::new(anchor, comment("Alex", "Check the cap.")).unwrap();
    internal.resolved = true;
    Folio::create_with_comments(&path, source, &Fields::default(), &[], &[shared, internal])
        .unwrap();

    let output = success(run(["text".as_ref(), path.as_os_str()]));
    let text = String::from_utf8(output.stdout).unwrap();
    let start = text.find("=== comments").unwrap();
    let end = text.find("=== settings.json").unwrap();
    assert_eq!(
        &text[start..end],
        concat!(
            "=== comments (text.fdoc) ===\n",
            "[Shared] 4..9 \"price\"\n",
            "  Alex (2026-12-02T09:00:00Z): Too high?\n",
            "  Sam (2026-12-02T09:00:00Z): Agreed.\\nLower it.\n",
            "[Internal, resolved] 4..9 \"price\"\n",
            "  Alex (2026-12-02T09:00:00Z): Check the cap.\n",
        )
    );
}

#[test]
fn word_exchange_carries_only_shared_open_comments_and_pdf_stays_identical() {
    use folio_package::{Comment, CommentAnchor, CommentThread};

    let scratch = tempdir().unwrap();
    let source = "The price is £50.\n";
    let at = source.find("price").unwrap();
    let anchor = CommentAnchor::at(source, at..at + 5).unwrap();
    let make = |text: &str| {
        CommentThread::new(
            anchor.clone(),
            Comment::new("Alex".into(), text.into()).unwrap(),
        )
        .unwrap()
    };
    let internal = make("PRIVATE COMMENT");
    let mut shared = make("SHARED COMMENT");
    shared.shared = true;
    let mut resolved = make("RESOLVED SHARED COMMENT");
    resolved.shared = true;
    resolved.resolved = true;
    let plain = scratch.path().join("plain.folio");
    let annotated = scratch.path().join("annotated.folio");
    Folio::create(&plain, source).unwrap();
    Folio::create_with_comments(
        &annotated,
        source,
        &Fields::default(),
        &[],
        &[internal, shared, resolved],
    )
    .unwrap();
    let plain_pdf = scratch.path().join("plain.pdf");
    let annotated_pdf = scratch.path().join("annotated.pdf");
    success(export(&plain, &plain_pdf));
    success(export(&annotated, &annotated_pdf));
    assert_eq!(
        fs::read(plain_pdf).unwrap(),
        fs::read(annotated_pdf).unwrap()
    );

    let word = scratch.path().join("annotated.docx");
    let round_trip = scratch.path().join("round-trip.folio");
    success(export(&annotated, &word));
    success(run([
        "import".as_ref(),
        word.as_os_str(),
        round_trip.as_os_str(),
    ]));
    let folio = Folio::open(&round_trip).unwrap();
    assert_eq!(folio.main_text().unwrap(), source);
    let comments = folio.comments(folio.documents()[0].id()).unwrap();
    assert_eq!(comments.len(), 1);
    assert!(comments[0].shared && !comments[0].resolved);
    assert_eq!(comments[0].anchor.quote, "price");
    assert_eq!(comments[0].comments[0].text, "SHARED COMMENT");
}
