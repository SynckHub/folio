use std::{collections::BTreeMap, fs, path::Path};

use folio_format::{Fields, Resources};
use folio_package::Folio;

fn files(path: &Path) -> BTreeMap<String, Vec<u8>> {
    use std::io::Read as _;
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .filter_map(|index| {
            let mut entry = zip.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            if name.starts_with("tracked/") {
                return None;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            Some((name, bytes))
        })
        .collect()
}
fn contains(path: &Path, name: &str) -> bool {
    zip::ZipArchive::new(fs::File::open(path).unwrap())
        .unwrap()
        .by_name(name)
        .is_ok()
}

#[test]
fn tracked_version_keeps_live_text_fields_and_referenced_assets_without_changing_the_folio() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("Agreement.folio");
    let mut folio = Folio::create_with_assets(
        &path,
        "Stored wording.\n",
        &[
            (
                "assets/schedules/diagram.png".into(),
                b"snapshot diagram".to_vec(),
            ),
            ("assets/unused.png".into(), b"unused".to_vec()),
        ],
    )
    .unwrap();
    let mut documents = folio.documents().to_vec();
    let schedule = folio_package::FolioDocument::new("fees.fdoc".into()).unwrap();
    documents.push(schedule.clone());
    folio
        .write_documents(&documents, &[("fees.fdoc", b"The fee is fixed.\n")], None)
        .unwrap();
    let original = files(&path);
    let source = "Unsaved wording.\n\n![Diagram](assets/schedules/diagram.png)\n";
    let fields = Fields::from_json(b"{ \"client\" : \"Caf\\u00e9\" }\n").unwrap();
    let tracked = folio
        .create_tracked(
            folio_package::VersionSource::Tracking,
            "Negotiation",
            &documents,
            &BTreeMap::from([("text.fdoc".into(), source.as_bytes().to_vec())]),
            &fields,
        )
        .unwrap();
    assert_eq!(files(&path), original);
    assert_eq!(folio.part_files(), ["fees.fdoc", "text.fdoc"]);
    assert_eq!(tracked.documents(), documents);
    assert_eq!(tracked.label(), "Negotiation");
    assert!(chrono::DateTime::parse_from_rfc3339(tracked.created()).is_ok());
    assert_eq!(
        tracked.document_text(documents[0].id()).unwrap().as_deref(),
        Some(source)
    );
    assert_eq!(
        tracked.document_text(schedule.id()).unwrap().as_deref(),
        Some("The fee is fixed.\n")
    );
    assert_eq!(tracked.fields().to_json(), fields.to_json());
    assert_eq!(
        tracked.asset("assets/schedules/diagram.png").unwrap(),
        b"snapshot diagram"
    );
    assert!(!contains(&path, "tracked/assets/unused.png"));
    assert!(!contains(&path, "tracked/assets/schedules/diagram.png"));
    assert!(folio.asset("tracked/assets/schedules/diagram.png").is_err());
    assert!(
        folio
            .create_tracked(
                folio_package::VersionSource::Tracking,
                "Again",
                &documents,
                &BTreeMap::new(),
                &fields
            )
            .is_err()
    );
    assert_eq!(files(&path), original);

    let mut renamed = schedule.clone();
    renamed.rename("Fees and expenses").unwrap();
    documents[1] = renamed.clone();
    folio.write_documents(&documents, &[], None).unwrap();
    let renamed_files = files(&path);
    folio
        .write_tracked_text(&renamed, b"The fee is revised.\n")
        .unwrap();
    let updated = Folio::open(&path).unwrap().tracked().unwrap().unwrap();
    assert_eq!(
        updated.document_text(renamed.id()).unwrap().as_deref(),
        Some("The fee is revised.\n")
    );
    assert_eq!(
        updated.asset("assets/schedules/diagram.png").unwrap(),
        b"snapshot diagram"
    );
    assert_eq!(files(&path), renamed_files);

    let replacement = folio_package::FolioDocument::new("FEES.fdoc".into()).unwrap();
    folio
        .write_tracked_text(&replacement, b"Another schedule.\n")
        .unwrap();
    let updated = folio.tracked().unwrap().unwrap();
    assert_eq!(
        updated.document_text(renamed.id()).unwrap().as_deref(),
        Some("The fee is revised.\n"),
    );
    assert_eq!(
        updated.document_text(replacement.id()).unwrap().as_deref(),
        Some("Another schedule.\n"),
    );

    folio.delete_tracked().unwrap();
    folio.delete_tracked().unwrap();
    assert!(Folio::open(&path).unwrap().tracked().unwrap().is_none());
    assert!(!contains(&path, "tracked/version.json"));
    assert_eq!(files(&path), renamed_files);
}

#[test]
fn folio_keeps_tracking_when_saved_and_reopened() {
    let scratch = tempfile::tempdir().unwrap();
    let archive = scratch.path().join("Draft.folio");
    Folio::create(&archive, "Version one\n").unwrap();
    let before = fs::read(&archive).unwrap();
    let mut folio = Folio::open(&archive).unwrap();
    let documents = folio.documents().to_vec();
    let fields = folio.fields().unwrap().clone();
    folio
        .create_tracked(
            folio_package::VersionSource::Tracking,
            "Version one",
            &documents,
            &BTreeMap::new(),
            &fields,
        )
        .unwrap();
    let mut folio = Folio::open(&archive).unwrap();
    assert_eq!(folio.part_files(), ["text.fdoc"]);
    assert_eq!(
        folio
            .tracked()
            .unwrap()
            .unwrap()
            .document_text(documents[0].id())
            .unwrap()
            .as_deref(),
        Some("Version one\n"),
    );
    folio.delete_tracked().unwrap();
    assert_eq!(fs::read(&archive).unwrap(), before);
}

#[test]
fn tracks_old_asset_bytes_only_while_they_differ() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Pictures.folio");
    let asset = "assets/figure.png";
    let archived = "tracked/assets/figure.png";
    let mut folio = Folio::create_with_assets(
        &path,
        "![Figure](assets/figure.png)",
        &[(asset.into(), b"before".to_vec())],
    )
    .unwrap();
    let documents = folio.documents().to_vec();
    let fields = folio.fields().unwrap().clone();
    folio
        .create_tracked(
            folio_package::VersionSource::Tracking,
            "Before",
            &documents,
            &BTreeMap::new(),
            &fields,
        )
        .unwrap();
    assert!(!contains(&path, archived));

    folio.add_asset(asset, b"after").unwrap();
    assert!(contains(&path, archived));
    let mut folio = Folio::open(&path).unwrap();
    assert_eq!(
        folio.tracked().unwrap().unwrap().asset(asset).unwrap(),
        b"before"
    );
    folio.write_tracked_asset(asset, Some(b"after")).unwrap();
    assert!(!contains(&path, archived));

    folio.remove_asset(asset).unwrap();
    assert!(contains(&path, archived));
    assert_eq!(
        folio.tracked().unwrap().unwrap().asset(asset).unwrap(),
        b"after"
    );
    folio.write_tracked_asset(asset, None).unwrap();
    assert!(!contains(&path, archived));
    assert!(folio.tracked().unwrap().unwrap().asset(asset).is_err());
}
