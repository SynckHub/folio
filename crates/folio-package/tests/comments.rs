use std::{
    fs,
    io::{Read, Write},
    ops::Range,
};

use folio_format::Fields;
use folio_package::{
    Comment, CommentAnchor, CommentThread, Container, DiagnosticKind, Folio, check,
};
use proptest::prelude::*;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

fn agreement() -> &'static str {
    "Agreement\nThe fee is £50.\n"
}

fn thread(text: &str, range: Range<usize>) -> CommentThread {
    CommentThread::new(
        CommentAnchor::at(text, range).unwrap(),
        Comment::at(
            "Alex".into(),
            "2026-12-02T09:30:00Z".into(),
            "Confirm this.".into(),
        )
        .unwrap(),
    )
    .unwrap()
}

fn entry(path: &std::path::Path, name: &str) -> Option<Vec<u8>> {
    let mut zip = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut bytes = Vec::new();
    zip.by_name(name).ok()?.read_to_end(&mut bytes).unwrap();
    Some(bytes)
}

fn add_entry(path: &std::path::Path, name: &str, text: &[u8]) {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let mut zip = ZipWriter::new_append(file).unwrap();
    zip.start_file(name, SimpleFileOptions::default()).unwrap();
    zip.write_all(text).unwrap();
    zip.finish().unwrap();
}

#[test]
fn comments_stay_with_their_words_when_a_document_is_edited() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let text = "Fee £50 and £50.\n| 1 March | £50 |\n| 1 June | £70 |\n";
    let threads: Vec<_> = ["£50.", "£50 |", "June", "£70", "Fee"]
        .iter()
        .map(|words| {
            let start = text.find(words).unwrap();
            thread(
                text,
                start..start + words.trim_end_matches([' ', '|', '.']).len(),
            )
        })
        .collect();
    let folio = Folio::create_with_comments(&path, text, &Fields::default(), &[], &threads);
    folio.unwrap();
    let mut entries = Container::open(&path).unwrap().entries().clone();
    let document = Container::parts(&entries).unwrap().remove(0);
    let at = |words: &str| text.find(words).unwrap()..text.find(words).unwrap() + words.len();
    let edits = [
        (at("Fee "), "The fee is ".into()),
        (at("| 1 March | £50 |"), "| 1 March | £500 |".into()),
        (at("| 1 June | £70 |"), "| 1 June | £90 |".into()),
    ];
    Container::edit_document(&mut entries, &document, &edits).unwrap();
    Container::write(
        &path,
        &entries,
        Some(Container::open(&path).unwrap().stamp()),
        Default::default(),
    )
    .unwrap();
    let folio = Folio::open(&path).unwrap();
    let new = "The fee is £50 and £50.\n| 1 March | £500 |\n| 1 June | £90 |\n";
    assert_eq!(folio.document_text(document.file()).unwrap(), new);
    let threads = folio.comments(document.id()).unwrap();
    let words: Vec<_> = threads
        .iter()
        .map(|thread| (thread.anchor.start, thread.anchor.quote.as_str()))
        .collect();
    let at = |words: &str| new.find(words).unwrap();
    assert_eq!(
        words,
        [
            (at("£50."), "£50"),
            (at("£500"), "£50"),
            (at("June"), "June"),
            (at("| 1 June"), "| 1 June | £90 |"),
            (at("The"), "The fee is "),
        ]
    );
}

#[test]
fn unchanged_sidecars_keep_their_bytes_and_duplicate_and_delete_follow_document_id() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let folio = Folio::create(&path, agreement()).unwrap();
    let id = folio.documents()[0].id().to_owned();
    let path_in_zip = format!("comments/{id}.json");
    let start = agreement().find("£50").unwrap();
    let mut original = thread(agreement(), start..start + "£50".len());
    original
        .comments
        .push(Comment::new("Jamie".into(), "Confirmed.".into()).unwrap());
    let json = format!(
        r#"{{ "extra": ["kept"], "threads": [{}] }}"#,
        serde_json::to_string(&original).unwrap()
    );
    add_entry(&path, &path_in_zip, json.as_bytes());
    let before = fs::read(&path).unwrap();
    let mut folio = Folio::open(&path).unwrap();
    assert!(check(&folio).is_empty());
    assert_eq!(
        folio.main_text().unwrap().as_bytes(),
        agreement().as_bytes()
    );
    let documents = folio.documents().to_vec();
    let threads = folio.comments(&id).unwrap();
    assert_eq!(threads, [original.clone()]);
    folio
        .write_documents_with_comments(&documents, &[], None, &[(&id, &threads)])
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    let cloned = folio.duplicate_document(&id, "copy.fdoc".into()).unwrap();
    let copy = folio.comments(&cloned).unwrap().pop().unwrap();
    assert_ne!(copy.id, original.id);
    for (copy, original) in copy.comments.iter().zip(&original.comments) {
        assert_ne!(copy.id, original.id);
        assert_eq!(
            (&copy.text, &copy.created, &copy.author),
            (&original.text, &original.created, &original.author)
        );
    }
    assert_eq!(copy.anchor, original.anchor);
    assert_eq!(entry(&path, &path_in_zip).unwrap(), json.as_bytes());
    assert_eq!(
        folio.document_bytes("copy.fdoc").unwrap(),
        agreement().as_bytes()
    );
    folio
        .write_documents(&[folio.documents()[1].clone()], &[], None)
        .unwrap();
    assert!(entry(&path, &path_in_zip).is_none());
    assert_eq!(folio.comments(&cloned).unwrap(), [copy]);
}

#[test]
fn checks_malformed_and_orphaned_sidecars_and_preserves_a_failed_save() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("agreement.folio");
    let folio = Folio::create(&path, "Signed").unwrap();
    let id = folio.documents()[0].id().to_owned();
    add_entry(
        &path,
        &format!("comments/{id}.json"),
        br#"{"threads":[{"id":"invalid"}]}"#,
    );
    add_entry(&path, "comments/other.json", b"{}");
    add_entry(
        &path,
        "comments/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.json",
        br#"{"threads":[]}"#,
    );
    let mut folio = Folio::open(&path).unwrap();
    assert!(folio.comments(&id).is_err());
    let diagnostics = check(&folio);
    assert_eq!(diagnostics.len(), 3);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|item| matches!(item.kind, DiagnosticKind::MalformedComments(_)))
            .count(),
        2
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|item| item.kind.is_warning())
            .count(),
        1
    );
    let mut invalid = thread("Signed", 0..6);
    invalid.comments[0].created = "yesterday".into();
    let documents = folio.documents().to_vec();
    let before = fs::read(&path).unwrap();
    assert!(
        folio
            .write_documents_with_comments(
                &documents,
                &[("text.fdoc", b"Unsigned")],
                Some(&Fields::default()),
                &[(&id, &[invalid])]
            )
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(folio.main_text().unwrap(), "Signed");
}

#[test]
fn prefers_the_old_range_then_context_then_distance_and_order() {
    let anchor = CommentAnchor::at("front needle back", 6..12).unwrap();
    let source = "012345needle / front needle back";
    assert_eq!(anchor.resolve(source), Some(6..12));
    let source = "needle / front needle back / needle";
    let at = source.find("front needle").unwrap() + "front ".len();
    assert_eq!(anchor.resolve(source), Some(at..at + 6));
    let mut anchor = CommentAnchor::at("needle", 0..6).unwrap();
    anchor.start = 7;
    anchor.end = 13;
    let source = "___needle__needle";
    assert_eq!(anchor.resolve(source), Some(3..9));
    let overlap = CommentAnchor {
        start: 5,
        end: 8,
        quote: "aaa".into(),
        prefix: "".into(),
        suffix: "".into(),
        replaced: None,
    };
    assert_eq!(overlap.resolve("aaaaa"), Some(2..5));
    assert_eq!(
        anchor.resolve("needles with a misspelling: nedle"),
        Some(0..6)
    );
    assert_eq!(anchor.resolve("nedle"), None);
}

#[test]
fn a_comment_goes_back_to_its_words_when_they_come_back() {
    let old = "Between Alder Ltd and Rowan Ltd.\nThe rent is 1,500 a month.\n";
    let at = old.find("Alder").unwrap();
    let cut = at..old.find(" a month").unwrap();
    let words = |word: &str| {
        let start = old.rfind(word).unwrap();
        CommentAnchor::at(old, start..start + word.len()).unwrap()
    };
    let new = format!("{}Pasted text.{}", &old[..cut.start], &old[cut.end..]);
    // The second "Ltd" is the one meant.
    for word in ["Alder Ltd", "Ltd", "1,500"] {
        let was = words(word);
        let edits = [(cut.clone(), "Pasted text.".to_owned())];
        let now = was.moved(old, &edits, &new).unwrap();
        assert_eq!(now.quote, "Pasted text.");
        // More is written there first.
        let more = new.replace("Pasted", "Pasted long");
        let end = cut.start + "Pasted".len();
        let now = now
            .moved(&new, &[(end..end, " long".into())], &more)
            .unwrap();
        assert_eq!(now.quote, "Pasted long text.");
        let back = cut.start..cut.start + "Pasted long text.".len();
        let back = [(back, old[cut.clone()].to_owned())];
        assert_eq!(now.moved(&more, &back, old), Some(was));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    #[test]
    fn exact_quotes_survive_insertions_deletions_and_other_outside_edits(
        before in "[a-zéβ\r\n]{0,80}",
        after in "[a-zéβ\r\n]{0,80}",
        insertion in "[0-9雪\r\n]{0,50}",
        content in "[A-Zéβ\r\n]{0,55}",
        remove_before in any::<bool>(),
        remove_after in any::<bool>(),
    ) {
        let quote = format!("«{content}»");
        let text = format!("{before}{quote}{after}");
        let at = before.len();
        let anchor = CommentAnchor::at(&text, at..at + quote.len()).unwrap();
        let prefix = if remove_before { "" } else { &before };
        let suffix = if remove_after { "" } else { &after };
        let edited = format!("{insertion}{prefix}{quote}{suffix}{insertion}");
        let at = insertion.len() + prefix.len();
        prop_assert_eq!(anchor.resolve(&edited), Some(at..at + quote.len()));
        prop_assert_eq!(anchor.quote, quote);
        prop_assert!(anchor.prefix.chars().count() <= 32);
        prop_assert!(anchor.suffix.chars().count() <= 32);
    }

    #[test]
    fn changing_inside_detaches_when_the_exact_quote_disappears(
        before in "[abc\r\n]{0,60}",
        after in "[xyz\r\n]{0,60}",
        left in "[A-Z]{1,30}",
        right in "[A-Z]{1,30}",
    ) {
        let quote = format!("«{left}é{right}»");
        let text = format!("{before}{quote}{after}");
        let anchor = CommentAnchor::at(&text, before.len()..before.len() + quote.len()).unwrap();
        let inserted = format!("{before}«{left}é📝{right}»{after}");
        let deleted = format!("{before}«{left}{right}»{after}");
        prop_assert_eq!(anchor.resolve(&inserted), None);
        prop_assert_eq!(anchor.resolve(&deleted), None);
    }

    #[test]
    fn duplicate_quotes_use_the_same_context_and_then_the_nearest_old_offset(
        lead in 0..50usize, gap in 1..50usize, tail in 0..50usize,
    ) {
        let anchor = CommentAnchor::at("___«fee»XYZ", 3..10).unwrap();
        let text = format!("{}[«fee»!{}___«fee»XYZ{}", ".".repeat(lead), "?".repeat(gap), ".".repeat(tail));
        let at = text.rfind("«fee»").unwrap();
        if text.get(3..10) == Some("«fee»") {
            prop_assert_eq!(anchor.resolve(&text), Some(3..10));
        } else {
            prop_assert_eq!(anchor.resolve(&text), Some(at..at + 7));
        }
    }
}

#[test]
fn the_spec_comments_example_is_valid_package_data() {
    let source = "The fee is due.";
    let spec = include_str!("../../../docs/format/spec.md");
    let example = spec
        .split_once("```json comments.json\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let package = Folio::create(&path, source).unwrap();
    let id = package.documents()[0].id().to_owned();
    add_entry(&path, &format!("comments/{id}.json"), example.as_bytes());
    let package = Folio::open(&path).unwrap();
    assert!(check(&package).is_empty());
    let threads = package.comments(&id).unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].anchor.resolve(source), Some(4..7));
    assert_eq!(threads[0].comments[0].text, "Confirm the amount.");
}

#[test]
fn a_copy_to_send_holds_only_what_the_recipient_should_see() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("Agreement.folio");
    let stored = "Agreement\nThe fee is £40.\n|= Due {from=Payments} |\n| £40 |\n";
    let mut folio = Folio::create_with_assets(
        &path,
        stored,
        &[
            ("assets/plan.png".into(), b"plan".to_vec()),
            ("assets/old-plan.png".into(), b"old".to_vec()),
        ],
    )
    .unwrap();
    let documents = folio.documents().to_vec();
    let id = documents[0].id().to_owned();
    let earlier =
        Fields::from_json(br#"{"fee": {"type":"text","from":"Terms!Fee","value":"40"}}"#).unwrap();
    folio
        .create_tracked(
            folio_package::VersionSource::Tracking,
            "Round one",
            &documents,
            &Default::default(),
            &earlier,
        )
        .unwrap();
    // A document left in the file but taken off the list.
    let mut listed = documents.clone();
    listed.push(folio_package::FolioDocument::new("notes.fdoc".into()).unwrap());
    folio
        .write_documents(&listed, &[("notes.fdoc", b"Our walk-away price.")], None)
        .unwrap();
    folio.write_documents(&documents, &[], None).unwrap();

    let live = "Agreement\nThe fee is £50.\n![](assets/plan.png)\n|= Due {from=Payments align=right} |\n| £50 |\n";
    let at = live.find("fee").unwrap();
    let internal = thread(live, at..at + 3);
    let mut shared = thread(live, at..at + 3);
    shared.shared = true;
    let mut resolved = thread(live, at..at + 3);
    resolved.shared = true;
    resolved.resolved = true;
    let mut detached = thread("Deleted words.", 0..7);
    detached.shared = true;
    let before = fs::read(&path).unwrap();
    let texts = [("text.fdoc".to_owned(), live.to_owned())].into();
    let comments = [(
        id.clone(),
        vec![internal, shared.clone(), resolved, detached],
    )]
    .into();
    let fields =
        Fields::from_json(br#"{"fee": {"type":"text","from":"Terms!Fee","value":"50"}}"#).unwrap();
    let send = |name: &str, tracked| {
        let copy = scratch.path().join(name);
        folio
            .write_sendable_copy(
                &copy,
                &texts,
                &fields,
                &comments,
                &Default::default(),
                tracked,
            )
            .unwrap();
        (copy.clone(), Folio::open(&copy).unwrap())
    };

    let (copy, clean) = send("Clean.folio", false);
    assert_eq!(
        clean.document_text("text.fdoc").unwrap(),
        live.replace("{from=Payments align=right}", "{align=right}")
    );
    assert_eq!(clean.documents(), documents);
    let plain = b"{\n  \"fee\": \"50\"\n}\n";
    assert_eq!(
        clean.fields().unwrap().entries().next().unwrap().1.as_ref(),
        plain
    );
    assert_eq!(clean.comments(&id).unwrap(), [shared]);
    assert_eq!(clean.assets().collect::<Vec<_>>(), [("assets/plan.png", 4)]);
    assert!(clean.tracked().unwrap().is_none());
    let names: Vec<_> = ZipArchive::new(fs::File::open(&copy).unwrap())
        .unwrap()
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "info.json",
            "text.fdoc",
            "settings.json",
            &format!("comments/{id}.json"),
            "assets/plan.png"
        ]
    );
    assert!(check(&clean).is_empty());

    let (_, changes) = send("Changes.folio", true);
    let tracked = changes.tracked().unwrap().unwrap();
    assert_eq!(tracked.label(), "Round one");
    assert_eq!(
        tracked.document_text(&id).unwrap(),
        Some(stored.replace(" {from=Payments}", ""))
    );
    assert_eq!(tracked.fields().value("fee"), Some("40"));
    assert_eq!(tracked.fields().sources().count(), 0);

    let error = folio
        .write_sendable_copy(
            &path,
            &texts,
            &fields,
            &comments,
            &Default::default(),
            false,
        )
        .unwrap_err();
    assert!(error.to_string().contains("original folio"));
    assert_eq!(fs::read(&path).unwrap(), before);
}
