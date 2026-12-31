//! Damaged folios, and what a repair gets back.

use std::io::{Cursor, Write as _};

use folio_package::{Container, Damage, Entries, Entry, Harm, Repair, Thing, repair};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const ID: &str = "ea27cd098bf720871b4b085265e3a9bc";
const OTHER: &str = "ea27cd098bf720871b4b085265e3a9bd";
const TEXT: &str = "# Agreement\n\nThe **Buyer** pays 450,000.\n\n![Logo](assets/logo.png)\n";
const FIELDS: &str = "{\n  \"buyer\": \"Acme\",\n  \"price\": {\n    \"type\": \"number\",\n    \"value\": \"5\"\n  }\n}\n";

fn info() -> String {
    format!(
        r#"{{"com.synckhub.folio": {{"version": 1, "parts": [
  {{"id": "{ID}", "file": "text.fdoc", "name": "Agreement"}},
  {{"id": "{OTHER}", "file": "Prices.fsheet"}}
]}}}}"#
    )
}

fn files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("info.json", info().into_bytes()),
        ("text.fdoc", TEXT.into()),
        ("Prices.fsheet", b"# Prices\n".to_vec()),
        ("settings.json", FIELDS.into()),
        ("assets/logo.png", vec![7; 300]),
    ]
}

fn zip(files: &[(&str, Vec<u8>)], method: CompressionMethod) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(method);
    for (name, bytes) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The entries of the repaired folio, which opens as any other.
fn entries(repair: &Repair) -> Entries {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Repaired.folio");
    repair
        .write(&path, Default::default())
        .unwrap()
        .finish()
        .unwrap();
    folio_package::Folio::open(&path).unwrap();
    Container::open(&path).unwrap().entries().clone()
}

fn text(entries: &Entries, path: &str) -> String {
    let Entry::File(bytes) = &entries[path] else {
        panic!("{path} is a folder");
    };
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn part(name: &str, harm: Harm) -> Damage {
    Damage::In(Thing::Part(name.into()), harm)
}

fn at(bytes: &[u8], wanted: &str) -> usize {
    let mut places = bytes.windows(wanted.len());
    places.position(|place| place == wanted.as_bytes()).unwrap()
}

#[test]
fn a_folio_without_damage_needs_no_repair() {
    for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
        assert!(repair(&zip(&files(), method)).unwrap().is_none());
    }
}

#[test]
fn one_wrong_bit_is_right_again_wherever_it_is() {
    let good = zip(&files(), CompressionMethod::Stored);
    let whole = Container::read(&good).unwrap();
    for index in 0..good.len() {
        let mut bytes = good.clone();
        bytes[index] ^= 1 << (index % 8);
        // Some bits, such as those of the time, say nothing.
        let Some(repair) = repair(&bytes).unwrap_or_else(|error| panic!("byte {index}: {error}"))
        else {
            continue;
        };
        let mut repaired = repair.entries().clone();
        for (path, entry) in &whole {
            assert_eq!(
                repaired.remove(path).as_ref(),
                Some(entry),
                "byte {index}: {path}"
            );
        }
        assert!(repaired.is_empty(), "byte {index}: {repaired:?}");
    }
    let mut bytes = good.clone();
    let place = at(&bytes, "450,000");
    bytes[place] ^= 1;
    let repair = repair(&bytes).unwrap().unwrap();
    assert_eq!(repair.found, [part("Agreement", Harm::Mended)]);
}

#[test]
fn what_is_wrong_is_kept_and_said() {
    let mut bytes = zip(&files(), CompressionMethod::Stored);
    let place = at(&bytes, "450,000");
    bytes[place..place + 7].fill(0xff);
    let repair = repair(&bytes).unwrap().unwrap();
    assert_eq!(repair.found, [part("Agreement", Harm::Wrong(Some(3)))]);
    let wrong = "\u{fffd}".repeat(7);
    assert_eq!(
        text(&entries(&repair), "text.fdoc"),
        TEXT.replace("450,000", &wrong)
    );
}

#[test]
fn a_file_that_ends_early_keeps_what_comes_before() {
    for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
        let bytes = zip(&files(), method);
        // Every length gives a folio or says that there is nothing.
        for length in 0..bytes.len() {
            match repair(&bytes[..length]) {
                Ok(Some(repair)) => {
                    let entries = repair.entries();
                    assert!(!Container::parts(entries).unwrap().is_empty());
                    assert!(entries.contains_key("settings.json"));
                }
                Ok(None) => panic!("{length} of {} bytes are whole", bytes.len()),
                Err(error) => assert!(
                    error.to_string().starts_with("There is no document"),
                    "{error}"
                ),
            }
        }
    }
    let bytes = zip(&files(), CompressionMethod::Stored);
    let repair = repair(&bytes[..at(&bytes, " pays")]).unwrap().unwrap();
    assert_eq!(
        text(&entries(&repair), "text.fdoc"),
        "# Agreement\n\nThe **Buyer**"
    );
    assert_eq!(
        repair.found,
        [
            part("Prices", Harm::Lost),
            part("Agreement", Harm::Cut),
            Damage::Fields(Vec::new()),
        ]
    );
}

#[test]
fn a_broken_list_is_made_again_with_what_it_still_says() {
    let mut files = files();
    files[0].1.truncate(info().find("Prices").unwrap());
    files.push((
        "comments/ea27cd098bf720871b4b085265e3a9bd.json",
        b"{}".to_vec(),
    ));
    let repair = repair(&zip(&files, CompressionMethod::Stored))
        .unwrap()
        .unwrap();
    assert_eq!(repair.found, [Damage::List]);
    let parts = Container::parts(&entries(&repair)).unwrap();
    let parts: Vec<_> = parts
        .iter()
        .map(|part| (part.id(), part.file(), part.name()))
        .collect();
    // The sheet has the only identity that its comments leave.
    let expected = [
        (ID, "text.fdoc", "Agreement"),
        (OTHER, "Prices.fsheet", "Prices"),
    ];
    assert_eq!(parts, expected);
}

#[test]
fn broken_fields_lose_only_the_broken_values() {
    let mut files = files();
    let broken = FIELDS
        .replace("\"5\"\n", "\"5\n")
        .replace("\n}\n", ",\n  \"seller\": \"Bolt\"\n}\n");
    files[3].1 = broken.into_bytes();
    let repair = repair(&zip(&files, CompressionMethod::Stored))
        .unwrap()
        .unwrap();
    assert_eq!(repair.found, [Damage::Fields(vec!["price".into()])]);
    let fields = text(&entries(&repair), "settings.json");
    assert_eq!(
        fields,
        "{\n  \"buyer\": \"Acme\",\n  \"seller\": \"Bolt\"\n}\n"
    );
}

#[test]
fn missing_and_unlisted_parts_and_pictures_are_said() {
    let mut files = files();
    files[2] = ("Notes.fdoc", b"Notes\n".to_vec());
    files.pop();
    let repair = repair(&zip(&files, CompressionMethod::Stored))
        .unwrap()
        .unwrap();
    assert_eq!(
        repair.found,
        [
            part("Prices", Harm::Lost),
            part("Notes", Harm::Unlisted),
            Damage::In(Thing::Picture("logo.png".into()), Harm::Lost),
        ]
    );
}

#[test]
fn a_newer_folio_and_other_files_are_not_repaired() {
    let mut files = files();
    files[0].1 = info()
        .replace("\"version\": 1", "\"version\": 2")
        .into_bytes();
    let newer = zip(&files, CompressionMethod::Stored);
    for bytes in [newer.as_slice(), b"", b"PK\x03\x04", b"Not a folio at all."] {
        repair(bytes).unwrap_err();
    }
}
