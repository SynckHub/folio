use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use folio_format::{Fields, Resources};
use folio_package::{
    Comment, CommentAnchor, CommentThread, Container, DiagnosticKind, Entries, Folio,
    FolioDocument, PartKind, Place, Source, check,
};
use tempfile::tempdir;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter, write::SimpleFileOptions};

const CUSTOM_INFO: &[u8] = br#"{
  "foreign.app": {"order":[2,1], "enabled":true},
  "com.synckhub.folio": {"extra": "keep me", "version": 1, "parts": [{"id":"00000000000000000000000000000001","file":"text.fdoc"}]}
}"#;

#[test]
fn creates_and_opens_one_archive_with_exact_text() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Agreement.folio");
    let source = "# Agreement\n\nTerms\n";
    Folio::create(&path, source).unwrap();
    let folio = Folio::open(&path).unwrap();
    assert!(matches!(folio.source(), Source::Folio(_)));
    assert_eq!(folio.documents()[0].name(), "Document 1");
    assert_eq!(folio.main_text().unwrap(), source);
    let entries = entries(&path);
    let info: serde_json::Value = serde_json::from_slice(&entries[0].1).unwrap();
    assert_eq!(info["com.synckhub.folio"]["parts"][0]["name"], "Document 1");
    assert_eq!(info.as_object().unwrap().len(), 1);
    assert_eq!(entries[1], ("text.fdoc".into(), source.as_bytes().into()));
    assert_eq!(entries[2], ("settings.json".into(), b"{}\n".to_vec()));
    assert_eq!(temp.path().read_dir().unwrap().count(), 1);
    assert!(Folio::create(&path, "Replacement").is_err());
    assert_eq!(Folio::open(&path).unwrap().main_text().unwrap(), source);
}

#[test]
fn deterministic_round_trip_and_edit_preserve_untouched_entries() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Agreement.folio");
    make_zip(&path, |zip, options| {
        for (name, bytes) in [
            ("notes.txt", &b"kept\r\n"[..]),
            ("assets/z.png", b"\x00\x80\xff"),
            ("assets/a/names.csv", b"name\r\n"),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
    });
    let mut folio = Folio::open(&path).unwrap();
    let imported_copy = temp.path().join("Imported copy.folio");
    folio.save_copy(&imported_copy, None).unwrap();
    assert_eq!(fs::read(&imported_copy).unwrap(), fs::read(&path).unwrap());
    let mut list = folio.documents().to_vec();
    list.push(FolioDocument::new("fees.fdoc".into()).unwrap());
    list.push(FolioDocument::new("annex.fdoc".into()).unwrap());
    let fields = Fields::from_json(b"{ \"z\": \"\\u00e9\", \"a\": \"\" }\r\n").unwrap();
    folio
        .write_documents(
            &list,
            &[
                ("text.fdoc", b"# Edited\n"),
                ("fees.fdoc", b"Fees"),
                ("annex.fdoc", b"Annex"),
            ],
            Some(&fields),
        )
        .unwrap();
    let before = fs::read(&path).unwrap();
    let mut reopened = Folio::open(&path).unwrap();
    reopened
        .write_document(Some("text.fdoc"), Some(b"# Edited\n"), Some(&fields))
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    let copy = temp.path().join("Copy.folio");
    reopened.save_copy(&copy, None).unwrap();
    assert_eq!(fs::read(&copy).unwrap(), before);

    let mut zip = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
    let names = (0..zip.len())
        .map(|index| {
            let entry = zip.by_index(index).unwrap();
            assert_eq!(entry.last_modified(), Some(DateTime::default()));
            assert_eq!(entry.compression(), CompressionMethod::Stored);
            entry.name().unwrap().into_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "info.json",
            "text.fdoc",
            "fees.fdoc",
            "annex.fdoc",
            "settings.json",
            "notes.txt",
            "assets/a/names.csv",
            "assets/z.png"
        ]
    );

    let mut expected = entries(&path);
    expected[2].1 = b"Revised fees\n".to_vec();
    reopened
        .write_document(Some("fees.fdoc"), Some(b"Revised fees\n"), None)
        .unwrap();
    assert_eq!(entries(&path), expected);
}

#[test]
fn saves_fields_and_text_together_and_rejects_invalid_fields_on_open() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Draft.folio");
    let mut folio = Folio::create(&path, "Before").unwrap();
    let mut fields = Fields::default();
    fields.set("buyer", "Rowan LLC").unwrap();
    folio
        .write_document(None, Some(b"{{buyer}}\n"), Some(&fields))
        .unwrap();
    let folio = Folio::open(&path).unwrap();
    assert_eq!(folio.main_text().unwrap(), "{{buyer}}\n");
    assert_eq!(folio.fields().unwrap().value("buyer"), Some("Rowan LLC"));
    let invalid = temp.path().join("Invalid.folio");
    write_zip(
        &invalid,
        &[
            ("info.json", CUSTOM_INFO),
            ("text.fdoc", b""),
            ("settings.json", br#"{"buyer":12}"#),
        ],
    );
    assert_archive_error(&invalid, "Invalid settings.json");
}

#[test]
fn failed_changes_preserve_the_archive_and_successful_edits_keep_metadata() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Draft.folio");
    make_zip(&path, |_, _| {});
    let mut folio = Folio::open(&path).unwrap();
    folio.write_main_text(b"After\n").unwrap();
    folio.add_asset("assets/nested/sample", b"asset").unwrap();
    let saved = fs::read(&path).unwrap();
    assert!(folio.add_asset("assets/nested", b"directory").is_err());
    assert!(folio.write_main_text(b"\xff").is_err());
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(entries(&path)[0].1, CUSTOM_INFO);
    assert_eq!(folio.main_text().unwrap(), "After\n");
    assert_eq!(folio.asset("assets/nested/sample").unwrap(), b"asset");
}

#[test]
fn a_stale_open_archive_cannot_overwrite_another_save() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Contract.folio");
    let mut first = Folio::create(&path, "original").unwrap();
    let mut second = Folio::open(&path).unwrap();
    first.write_main_text(b"revised").unwrap();
    let saved = fs::read(&path).unwrap();
    assert!(second.add_asset("assets/new.csv", b"asset").is_err());
    assert_eq!(fs::read(&path).unwrap(), saved);
}

#[test]
fn a_stale_open_plain_file_cannot_overwrite_another_save() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Contract.txt");
    fs::write(&path, b"original").unwrap();
    let mut first = Folio::open(&path).unwrap();
    let mut second = Folio::open(&path).unwrap();
    first.write_main_text(b"revised").unwrap();
    assert!(second.write_main_text(b"stale edit").is_err());
    assert_eq!(fs::read(&path).unwrap(), b"revised");
}
#[test]
fn plain_text_saves_byte_for_byte_with_no_package_resources() {
    let temp = tempdir().unwrap();
    let source = "\u{feff}# Plain\r\n\r\nCafé\nEnd";
    for extension in ["md", "txt"] {
        let path = temp.path().join(format!("document.{extension}"));
        fs::write(&path, source.as_bytes()).unwrap();
        let mut package = Folio::open(&path).unwrap();
        assert!(matches!(package.source(), Source::Plain(_)));
        let opened = package.main_text().unwrap();
        assert_eq!(opened, source);
        package.write_main_text(opened.as_bytes()).unwrap();
        assert_eq!(fs::read(path).unwrap(), source.as_bytes());
        assert!(package.document_text("other.fdoc").is_err());
        assert!(package.asset("assets/background.png").is_err());
        assert!(package.add_asset("assets/background.png", b"").is_err());
    }
}

#[test]
fn package_resources_and_asset_writes_reject_unsafe_paths() {
    let temp = tempdir().unwrap();
    fs::write(temp.path().join("x.fdoc"), "Outside").unwrap();
    let mut package = Folio::create(&temp.path().join("Test.folio"), "").unwrap();
    for path in [
        "../x",
        "../x.fdoc",
        "/x.fdoc",
        "assets/../../x.fdoc",
        "C:/x.fdoc",
        "assets\\x.fdoc",
    ] {
        assert!(package.document_text(path).is_err(), "{path}");
        assert!(package.asset(path).is_err(), "{path}");
        assert!(package.add_asset(path, b"change").is_err(), "{path}");
    }
    assert_eq!(fs::read(temp.path().join("x.fdoc")).unwrap(), b"Outside");
}

#[test]
fn zip_slip_paths_and_symlink_entries_are_rejected_on_open() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Rejected.folio");
    let invalid = [
        "../outside",
        "assets/../escape",
        "/absolute",
        "C:/absolute",
        "assets/..\\outside",
        "assets/picture.png:stream",
        "assets/CON.txt",
        "assets/nested//file",
    ];
    for name in invalid {
        make_zip(&path, |zip, options| {
            zip.start_file(name, options).unwrap();
            zip.write_all(b"archive content").unwrap();
        });
        let error = Folio::open(&path).unwrap_err();
        assert!(
            error.to_string().contains("Invalid package path"),
            "{name}: {error}"
        );
    }
    make_zip(&path, |zip, options| {
        zip.add_symlink("assets/linked", "../text.fdoc", options)
            .unwrap();
    });
    let error = Folio::open(&path).unwrap_err();
    assert!(error.to_string().contains("symbolic link"), "{error}");
    assert!(!temp.path().join("outside").exists());
}

#[cfg(unix)]
#[test]
fn replacing_the_package_path_with_a_link_cannot_redirect_an_open_package() {
    use std::os::unix::fs::symlink;

    let temp = tempdir().unwrap();
    let original = temp.path().join("Original.folio");
    let moved = temp.path().join("Moved.folio");
    let outside = temp.path().join("Outside.folio");
    let mut package = Folio::create(&original, "Original").unwrap();
    Folio::create(&outside, "Outside").unwrap();
    fs::rename(&original, &moved).unwrap();
    symlink(&outside, &original).unwrap();

    assert_eq!(package.main_text().unwrap(), "Original");
    assert!(package.add_asset("assets/new", b"asset").is_err());
    assert!(Folio::open(&moved).unwrap().asset("assets/new").is_err());
    assert!(Folio::open(&outside).unwrap().asset("assets/new").is_err());
}

#[test]
fn accepts_implicit_zip_directories_and_rejects_file_directory_collisions() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Input.folio");
    make_zip(&path, |zip, options| {
        zip.start_file("assets/nested/figure.png", options).unwrap();
        zip.write_all(b"content").unwrap();
    });
    let folio = Folio::open(&path).unwrap();
    assert_eq!(folio.asset("assets/nested/figure.png").unwrap(), b"content");

    make_zip(&path, |zip, options| {
        zip.start_file("assets", options).unwrap();
        zip.start_file("assets/content", options).unwrap();
    });
    assert!(Folio::open(&path).is_err());
}

#[test]
fn archive_rejects_duplicate_entries_and_case_colliding_implicit_directories() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Rejected.folio");
    for (first, second) in [
        ("assets/Figure", "assets/figure"),
        ("assets/A/figure", "assets/a/other"),
        ("assets/Σ", "assets/ς"),
    ] {
        make_zip(&path, |zip, options| {
            zip.start_file(first, options).unwrap();
            zip.start_file(second, options).unwrap();
        });
        assert_archive_error(&path, "Duplicate archive entry");
    }

    make_zip(&path, |zip, options| {
        zip.start_file("assets/a", options).unwrap();
        zip.start_file("assets/b", options).unwrap();
    });
    change_zip_entry(&path, "assets/b", 30, 46, b"assets/a");
    assert_archive_error(&path, "Duplicate archive entry");
}

#[test]
fn archive_limits_entry_count_before_decompressing() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Rejected.folio");
    make_zip(&path, |zip, options| {
        let options = options.compression_method(CompressionMethod::Stored);
        for index in 0..8191 {
            zip.start_file(format!("assets/{index}"), options).unwrap();
        }
    });
    assert_archive_error(&path, "too many entries");
}

#[test]
fn archive_rejects_oversized_declarations_and_actual_size_mismatches() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Rejected.folio");
    let mib = 1024 * 1024u32;
    for (sizes, offender) in [
        (vec![129 * mib], "assets/0"),
        (vec![100 * mib, 100 * mib, 100 * mib], "assets/2"),
    ] {
        make_zip(&path, |zip, options| {
            let options = options.compression_method(CompressionMethod::Deflated);
            for index in 0..sizes.len() {
                zip.start_file(format!("assets/{index}"), options).unwrap();
                zip.write_all(b"small").unwrap();
            }
        });
        for (index, size) in sizes.into_iter().enumerate() {
            change_zip_entry(
                &path,
                &format!("assets/{index}"),
                22,
                24,
                &size.to_le_bytes(),
            );
        }
        assert_archive_error(&path, &format!("size limit exceeded at {offender:?}"));
    }

    make_zip(&path, |zip, options| {
        zip.start_file(
            "assets/content",
            options.compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(b"more than the header says").unwrap();
    });
    change_zip_entry(&path, "assets/content", 22, 24, &1u32.to_le_bytes());
    assert_archive_error(&path, "larger than its declared uncompressed size");
}

#[test]
fn archive_rejects_encryption_unsupported_compression_and_truncation() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Rejected.folio");
    let fixture = || {
        make_zip(&path, |zip, options| {
            zip.start_file(
                "assets/content",
                options.compression_method(CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(b"content").unwrap();
        });
    };
    fixture();
    change_zip_entry(&path, "assets/content", 6, 8, &1u16.to_le_bytes());
    assert_archive_error(&path, "Encrypted archive entry");
    fixture();
    change_zip_entry(&path, "assets/content", 8, 10, &93u16.to_le_bytes());
    assert_archive_error(&path, "Unsupported archive compression");
    fixture();
    change_zip_entry(&path, "assets/content", 18, 20, &500u32.to_le_bytes());
    assert_archive_error(&path, "Truncated archive entry");
    fixture();
    let mut bytes = fs::read(&path).unwrap();
    bytes.truncate(bytes.len() - 10);
    fs::write(&path, bytes).unwrap();
    assert!(Folio::open(&path).is_err());
}

#[test]
fn creation_and_save_copy_leave_existing_target_intact() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("Input.folio");
    let out = temp.path().join("Existing.folio");
    let folio = Folio::create(&input, "Input").unwrap();
    Folio::create(&out, "Existing").unwrap();
    let before = fs::read(&out).unwrap();
    assert_eq!(
        folio.save_copy(&out, None).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        Folio::create(&out, "Replacement").unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&out).unwrap(), before);
}

fn change_zip_entry(path: &Path, name: &str, local: usize, central: usize, value: &[u8]) {
    let mut bytes = fs::read(path).unwrap();
    let (header, directory) = {
        let mut zip = ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let entry = zip.by_name_raw(name.as_bytes()).unwrap();
        (
            entry.header_start() as usize,
            entry.central_header_start() as usize,
        )
    };
    bytes[header + local..][..value.len()].copy_from_slice(value);
    bytes[directory + central..][..value.len()].copy_from_slice(value);
    fs::write(path, bytes).unwrap();
}

fn assert_archive_error(path: &Path, expected: &str) {
    let error = Folio::open(path).unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}

#[test]
fn failed_creation_leaves_no_partial_package() {
    let temp = tempdir().unwrap();
    let out = temp.path().join("Bad.folio");
    let assets = [
        ("assets/valid/first".into(), b"first".to_vec()),
        ("assets/../second".into(), b"second".to_vec()),
    ];
    assert!(Folio::create_with_assets(&out, "body", &assets).is_err());
    assert!(fs::read_dir(temp.path()).unwrap().next().is_none());
}

#[test]
fn check_reads_listed_documents_and_reports_issues_at_original_source_positions() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("Check.folio");
    let main = concat!(
        "# Root {#here}\n",
        "\n",
        "See [annex](#annex) and {{buyer}}.\n",
    );
    let mut package = Folio::create(&dir, main).unwrap();
    let annex = concat!(
        "# Annex {#annex}\n",
        "\n",
        "Café [bad](#unknown)\n",
        "\n",
        "# Duplicate {#here}\n",
        "\n",
        "{{buyer}} {{local}} {{price}} [root](#here)\n",
        "\n",
        "![Missing](assets/missing.png)\n",
        "\n",
        "![Found](assets/a\\(1\\).png)\n",
        "\n",
    );
    let mut documents = package.documents().to_vec();
    documents.push(FolioDocument::new("Annex.fdoc".into()).unwrap());
    package
        .write_documents(&documents, &[("Annex.fdoc", annex.as_bytes())], None)
        .unwrap();
    package.add_asset("assets/a(1).png", b"data").unwrap();
    let fields = Fields::from_json(br#"{"buyer":"Package buyer","Invalid":"bad"}"#).unwrap();
    package.write_fields(&fields).unwrap();

    let diagnostics = check(&package);
    let keys: Vec<_> = diagnostics
        .iter()
        .map(|diagnostic| {
            let code = match &diagnostic.kind {
                DiagnosticKind::UndefinedReference(label) => label,
                DiagnosticKind::DuplicateLabel(label) => label,
                DiagnosticKind::UnfilledField(name) => name,
                DiagnosticKind::InvalidFieldName(name) => name,
                DiagnosticKind::MissingAsset { path, .. } => path.as_str(),
                other => panic!("unexpected diagnostic: {other:?}"),
            };
            (
                diagnostic.part.as_path(),
                diagnostic.line.unwrap(),
                diagnostic.column,
                code,
            )
        })
        .collect();
    let annex = Path::new("Annex.fdoc");
    assert_eq!(
        keys,
        [
            (Path::new("settings.json"), 1, 1, "Invalid"),
            (annex, 3, 6, "unknown"),
            (annex, 5, 15, "here"),
            (annex, 7, 11, "local"),
            (annex, 7, 21, "price"),
            (annex, 9, 12, "assets/missing.png"),
        ]
    );
    let reference = &diagnostics[1];
    let annex = package.document_text("Annex.fdoc").unwrap();
    assert_eq!(&annex[reference.span.clone()], "[bad](#unknown)");
}

#[test]
fn document_metadata_tracks_identity_across_rename_reorder_and_duplicate() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("Documents.folio");
    let mut folio = Folio::create(&dir, "agreement\n").unwrap();
    let original = folio.documents()[0].clone();
    let mut renamed = original.clone();
    renamed.rename("Agreement").unwrap();
    assert!(renamed.rename("  ").is_err());
    let copy = renamed.duplicate("document-2.fdoc".into()).unwrap();
    assert_eq!(copy.name(), "Agreement");
    assert_ne!(copy.id(), original.id());
    assert_eq!(renamed.id(), original.id());
    assert_eq!(renamed.file(), original.file());
    let reordered = [copy, renamed];
    folio
        .write_documents(&reordered, &[("document-2.fdoc", b"copy\n")], None)
        .unwrap();
    assert_eq!(Folio::open(&dir).unwrap().documents(), reordered);
    assert_eq!(folio.document_text("text.fdoc").unwrap(), "agreement\n");
    assert_eq!(folio.document_text("document-2.fdoc").unwrap(), "copy\n");
}

#[test]
fn support_is_last_and_out_of_what_goes_out_until_somebody_says_so() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Support.folio");
    let mut folio = Folio::create(&path, "agreement\n").unwrap();
    for name in ["Notes", "Annex"] {
        folio.add_document(name, b"text\n").unwrap();
    }
    let names = |folio: &Folio| -> Vec<_> {
        let parts = folio.parts().iter();
        parts
            .map(|part| (part.file().to_owned(), part.is_support()))
            .collect()
    };
    let main = |file: &str| (file.to_owned(), false);
    let support = |file: &str| (file.to_owned(), true);
    let plain = entries(&path);
    folio.set_support("Notes.fdoc", true).unwrap();
    let folio_again = Folio::open(&path).unwrap();
    let expected = [main("text.fdoc"), main("Annex.fdoc"), support("Notes.fdoc")];
    assert_eq!(names(&folio_again), expected);
    let notes = &folio_again.parts()[2];
    assert!(!notes.is_printed() && !notes.is_listed());
    // One that goes beside it is in Support too, and comes back out as it was.
    let moved = FolioDocument::moved(folio.parts(), "Annex.fdoc", "Notes.fdoc", false).unwrap();
    folio.write_parts(&moved).unwrap();
    assert!(folio.parts()[1].is_support());
    let back = FolioDocument::moved(folio.parts(), "Annex.fdoc", "text.fdoc", true).unwrap();
    folio.write_parts(&back).unwrap();
    assert_eq!(names(&folio), expected);
    assert!(folio.parts()[1].is_printed() && folio.parts()[1].is_listed());
    // The texts and everything else stay as they are.
    let now = entries(&path);
    for (name, bytes) in plain.iter().filter(|(name, _)| name != "info.json") {
        assert!(now.contains(&(name.clone(), bytes.clone())), "{name}");
    }
}

#[test]
fn files_of_fields_keep_their_place_in_the_list() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Places.folio");
    let mut folio = Folio::create(&path, "text\n").unwrap();
    let mut fields = folio.fields().unwrap().clone();
    for file in ["parties", "price"] {
        fields.add_file(file).unwrap();
    }
    folio.write_fields(&fields).unwrap();
    let places = |folio: &Folio| -> Vec<_> {
        let places = folio.places().unwrap().into_iter();
        places.map(|place| (place.file, place.support)).collect()
    };
    let place = |file: &str, support| (file.to_owned(), support);
    let [assets, settings] = [Place::ASSETS, "settings.json"].map(|file| place(file, true));
    let (parties, price) = ("fields/parties.json", "fields/price.json");
    let usual = [
        place(parties, false),
        place(price, false),
        assets.clone(),
        settings.clone(),
    ];
    assert_eq!(places(&folio), usual);
    let moved = Place::moved(&folio.places().unwrap(), price, parties, false).unwrap();
    folio.write_places(&moved).unwrap();
    assert!(!folio.move_beside(price, parties, false).unwrap());
    folio.set_support(parties, true).unwrap();
    folio.set_support(Place::ASSETS, false).unwrap();
    // Another name leaves it where it is, and a new one comes last.
    let mut fields = folio.fields().unwrap().clone();
    fields.rename_file("price", "costs").unwrap();
    folio.write_document(None, None, Some(&fields)).unwrap();
    fields.add_file("zones").unwrap();
    folio.write_document(None, None, Some(&fields)).unwrap();
    let folio = Folio::open(&path).unwrap();
    let expected = [
        place(parties, true),
        place("fields/costs.json", false),
        settings,
        place(Place::ASSETS, false),
        place("fields/zones.json", false),
    ];
    assert_eq!(places(&folio), expected);
    // Beside a part, it is the first of the others there, and a part is the last of its own.
    let mut folio = folio;
    folio.add_document("Notes", b"notes\n").unwrap();
    assert!(folio.move_beside(parties, "text.fdoc", true).unwrap());
    assert_eq!(places(&folio)[0], place(parties, false));
    assert!(
        folio
            .move_beside("text.fdoc", "settings.json", false)
            .unwrap()
    );
    let parts = folio.parts().iter();
    let parts: Vec<_> = parts.map(|part| (part.file(), part.is_support())).collect();
    assert_eq!(parts, [("Notes.fdoc", false), ("text.fdoc", true)]);
}

#[test]
fn checker_reports_missing_unlisted_and_duplicate_documents() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("Documents.folio");
    let info = br#"{"com.synckhub.folio":{"version":1,"parts":[
        {"id":"00000000000000000000000000000001","file":"text.fdoc"},
        {"id":"00000000000000000000000000000001","file":"missing.fdoc"},
        {"id":"00000000000000000000000000000002","file":"text.fdoc"}
    ]}}"#;
    write_zip(
        &dir,
        &[
            ("info.json", info),
            ("text.fdoc", b"main"),
            ("settings.json", b"{}"),
            ("unlisted.fdoc", b"unlisted"),
        ],
    );
    let kinds: Vec<_> = check(&Folio::open(&dir).unwrap())
        .into_iter()
        .map(|diagnostic| diagnostic.kind)
        .collect();
    assert!(matches!(&kinds[..], [
        DiagnosticKind::DuplicateDocumentId(_),
        DiagnosticKind::UnreadableDocument { file, .. },
        DiagnosticKind::DuplicateDocumentFile(_),
        DiagnosticKind::UnlistedDocument(extra)
    ] if file == "missing.fdoc" && extra == "unlisted.fdoc"));
    assert_eq!(kinds.iter().filter(|kind| kind.is_warning()).count(), 1);
}

fn make_zip(path: &Path, add_entry: impl FnOnce(&mut ZipWriter<fs::File>, SimpleFileOptions)) {
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    let options = SimpleFileOptions::default();
    zip.start_file("info.json", options).unwrap();
    zip.write_all(CUSTOM_INFO).unwrap();
    zip.start_file("text.fdoc", options).unwrap();
    zip.start_file("settings.json", options).unwrap();
    zip.write_all(b"{}").unwrap();
    add_entry(&mut zip, options);
    zip.finish().unwrap();
}

#[cfg(unix)]
#[test]
fn new_files_take_their_folder_permissions_and_existing_files_keep_theirs() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempdir().unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let export = temp.path().join("Out.pdf");
    folio_package::write_file(&export, b"one").unwrap();
    assert_eq!(
        fs::metadata(&export).unwrap().permissions().mode() & 0o777,
        0o644
    );
    fs::set_permissions(&export, fs::Permissions::from_mode(0o600)).unwrap();
    folio_package::write_file(&export, b"two").unwrap();
    assert_eq!(
        fs::metadata(&export).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let package = temp.path().join("Doc.folio");
    let mut document = Folio::create(&package, "text").unwrap();
    document.add_asset("assets/a.png", b"png").unwrap();
    assert_eq!(
        fs::metadata(&package).unwrap().permissions().mode() & 0o777,
        0o644
    );
    fs::set_permissions(&package, fs::Permissions::from_mode(0o600)).unwrap();
    document.write_main_text(b"replacement").unwrap();
    assert_eq!(
        fs::metadata(package).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

fn entries(path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut zip = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .map(|index| {
            let mut entry = zip.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn copying_assets_reserves_names_and_leaves_the_archive_intact_if_a_source_is_missing() {
    use folio_format::Resources;
    use std::collections::HashSet;

    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("Origin.folio");
    let destination = dir.path().join("Destination.folio");
    let origin = Folio::create_with_assets(
        &origin,
        "",
        &[
            ("assets/a.png".into(), vec![1]),
            ("assets/a-2.png".into(), vec![2]),
            ("assets/b.png".into(), vec![3]),
        ],
    )
    .unwrap();
    let mut folio = Folio::create_with_assets(
        &destination,
        "",
        &[
            ("assets/A.png".into(), vec![9]),
            ("assets/B.png".into(), vec![3]),
        ],
    )
    .unwrap();
    let before = fs::read(&destination).unwrap();
    let paths = HashSet::from(["assets/a.png".into(), "assets/z-absent.png".into()]);
    assert!(folio.copy_assets_from(&origin, &paths).is_err());
    assert_eq!(fs::read(&destination).unwrap(), before);
    let paths = HashSet::from([
        "assets/a.png".into(),
        "assets/a-2.png".into(),
        "assets/b.png".into(),
    ]);
    let rewrites = folio.copy_assets_from(&origin, &paths).unwrap();
    assert_eq!(rewrites["assets/a.png"], "assets/a-3.png");
    assert_eq!(rewrites["assets/b.png"], "assets/B.png");
    assert_eq!(folio.asset("assets/a-2.png").unwrap(), &[2]);
    assert_eq!(folio.asset("assets/a-3.png").unwrap(), &[1]);
    assert_eq!(folio.assets().count(), 4);
}

#[test]
fn a_cover_is_written_in_the_list_of_documents() {
    use folio_format::{Cover, Resources};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Sale.folio");
    let mut folio = Folio::create(&path, "Text\n").unwrap();
    let file = folio
        .insert_document(0, "Cover", Some(Cover::Middle), b"# Sale\n")
        .unwrap();
    let mut folio = Folio::open(&path).unwrap();
    assert_eq!(folio.documents()[0].file(), file);
    assert_eq!(folio.cover(Some(&file)), Some(Cover::Middle));
    assert_eq!(folio.cover(Some("text.fdoc")), None);
    let info = || {
        let mut zip = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        let mut info = String::new();
        let mut entry = zip.by_name("info.json").unwrap();
        entry.read_to_string(&mut info).unwrap();
        info.replace(' ', "")
    };
    assert_eq!(info().matches("cover").count(), 1);
    assert!(info().contains("\"cover\":\"middle\""));

    let mut documents = folio.documents().to_vec();
    documents[0].set_cover(None);
    folio.write_documents(&documents, &[], None).unwrap();
    assert!(!info().contains("cover"));
}

#[test]
fn sheets_and_their_results_are_not_compressed() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Model.folio");
    let mut entries = Entries::new();
    let sheet = FolioDocument::part("0".repeat(32), "A.fsheet".into()).unwrap();
    Container::put_parts(&mut entries, PartKind::Sheet, &[sheet]).unwrap();
    let long = "{\"A1\": 100}".repeat(200);
    for name in ["results.json", "A.fsheet", "results/A.json"] {
        Container::insert(&mut entries, name, long.as_bytes()).unwrap();
    }
    Container::write(&path, &entries, None, Default::default())
        .unwrap()
        .finish()
        .unwrap();
    let bytes = fs::read(&path).unwrap();
    let mut zip = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
    for index in 0..zip.len() {
        let entry = zip.by_index(index).unwrap();
        assert_eq!(entry.compression(), CompressionMethod::Stored);
    }
    let mut opened = Container::open(&path).unwrap();
    assert_eq!(opened.entries(), &entries);
    let saved = opened.save(entries.clone(), Default::default());
    assert!(saved.unwrap().is_none());
    // The same entries give the same bytes.
    let copy = temp.path().join("Copy.folio");
    Container::write(&copy, &entries, None, Default::default())
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(fs::read(&copy).unwrap(), bytes);
}

#[test]
fn texts_with_other_line_endings_are_written_with_lf_and_keep_their_comments() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Agreement.folio");
    let old = "\u{feff}# Agreement\r\n\r\r\nThe fee is £50.\r\nEnd\rof it";
    let new = "# Agreement\n\nThe fee is £50.\nEnd\rof it";
    let words = |text: &str, words: &str| {
        let start = text.find(words).unwrap();
        start..start + words.len()
    };
    let quotes = [("£50", "£50"), ("50.\r\nEnd", "50.\nEnd")];
    let threads: Vec<_> = quotes
        .iter()
        .map(|(quote, _)| {
            let anchor = CommentAnchor::at(old, words(old, quote)).unwrap();
            let comment = Comment::new("Alex".into(), "Is it?".into()).unwrap();
            CommentThread::new(anchor, comment).unwrap()
        })
        .collect();
    let comments = serde_json::to_vec(&serde_json::json!({ "threads": threads })).unwrap();
    let span = |text: &str, quote: &str| {
        let range = words(text, quote);
        let mut crc = flate2::Crc::new();
        let around = range.start.saturating_sub(32)..(range.end + 32).min(text.len());
        crc.update(&text.as_bytes()[around]);
        serde_json::json!({ "length": text.len(), "spans": [{
            "start": range.start, "end": range.end, "author": "Alex",
            "time": "2026-12-25T10:00:00Z", "check": format!("{:08x}", crc.sum()),
        }] })
    };
    let before = "Before\r\nnow";
    let authors = serde_json::json!({ "documents": { "00000000000000000000000000000001": {
        "added": span(old, "£50.\r\nEnd"), "removed": span(before, "now"),
    } } });
    let authors = serde_json::to_vec(&authors).unwrap();
    write_zip(
        &path,
        &[
            ("info.json", CUSTOM_INFO),
            ("text.fdoc", old.as_bytes()),
            ("settings.json", b"{}"),
            ("notes.txt", b"kept\r\n"),
            ("comments/00000000000000000000000000000001.json", &comments),
            ("tracked/text.fdoc", before.as_bytes()),
            ("tracked/authors.json", &authors),
            ("tracked/info.json", CUSTOM_INFO),
            ("tracked/settings.json", b"{}"),
            (
                "tracked/version.json",
                br#"{"label":"","created":"2026-12-25T10:00:00Z","source":"tracking","shared_assets":[]}"#,
            ),
        ],
    );
    let bytes = fs::read(&path).unwrap();
    let mut folio = Folio::open(&path).unwrap();
    let id = folio.documents()[0].id().to_owned();
    let said = |folio: &Folio| -> Vec<_> {
        let found = check(folio).into_iter();
        found
            .filter(|found| matches!(found.kind, DiagnosticKind::LineEndings))
            .map(|found| found.part.to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(said(&folio), ["text.fdoc", "tracked/text.fdoc"]);
    assert_eq!(folio.main_text().unwrap(), new);
    // Nothing changed, so the file stays as it is.
    folio.write_main_text(new.as_bytes()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);

    folio.add_asset("assets/a.png", b"picture").unwrap();
    assert!(said(&folio).is_empty());
    let folio = Folio::open(&path).unwrap();
    assert!(said(&folio).is_empty());
    let entries = entries(&path);
    let entry = |name: &str| &entries.iter().find(|entry| entry.0 == name).unwrap().1;
    assert_eq!(entry("text.fdoc"), new.as_bytes());
    assert_eq!(entry("tracked/text.fdoc"), b"Before\nnow");
    assert_eq!(entry("notes.txt"), b"kept\r\n");
    let authors = folio.change_authors(&id).unwrap().unwrap();
    assert_eq!(authors.added()[0].range, words(new, "£50.\nEnd"));
    assert_eq!(authors.removed()[0].range, words("Before\nnow", "now"));
    let threads = folio.comments(&id).unwrap();
    for (thread, (_, quote)) in threads.iter().zip(quotes) {
        assert_eq!(
            thread.anchor,
            CommentAnchor::at(new, words(new, quote)).unwrap()
        );
    }
}

#[test]
fn a_presentation_is_added_written_and_removed_beside_the_documents() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("Deal.folio");
    let mut folio = Folio::create(&path, "The agreement\n").unwrap();
    let before = entries(&path);
    let slides = folio.add_slides("Board", b"::: slide\n:::\n").unwrap();
    assert_eq!(folio.document_bytes(&slides).unwrap(), b"::: slide\n:::\n");
    let kinds: Vec<_> = folio.parts().iter().map(FolioDocument::kind).collect();
    assert_eq!(kinds, [PartKind::Document, PartKind::Slides]);
    assert_eq!(folio.documents().len(), 1);

    let documents = folio.documents().to_vec();
    let text = "::: slide\n# One\n:::\n";
    let texts = [(slides.as_str(), text.as_bytes())];
    folio.write_documents(&documents, &texts, None).unwrap();
    let mut folio = Folio::open(&path).unwrap();
    assert_eq!(folio.document_text(&slides).unwrap(), text);
    assert_eq!(folio.main_text().unwrap(), "The agreement\n");

    folio.remove_slides(&slides).unwrap();
    let kept = |entries: Vec<(String, Vec<u8>)>| -> Vec<_> {
        let is_info = |name: &str| name == "info.json";
        entries
            .into_iter()
            .filter(|(name, _)| !is_info(name))
            .collect()
    };
    assert_eq!(kept(entries(&path)), kept(before));
    assert_eq!(Folio::open(&path).unwrap().parts().len(), 1);
}

/// The blank folios that SynckHub makes new ones from. They must open in every later version.
#[test]
fn the_blank_folios_of_synckhub_open() {
    for file in ["synckhub-server.folio", "synckhub-desktop.folio"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(file);
        let folio = Folio::open(&path).unwrap_or_else(|error| panic!("{file}: {error}"));
        assert_eq!(folio.main_text().unwrap(), "", "{file}");
        assert!(check(&folio).is_empty(), "{file}");
    }
}
