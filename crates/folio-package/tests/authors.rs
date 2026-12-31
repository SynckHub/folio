use std::{fs, path::Path};

use folio_format::{Fields, commands::Edit};
use folio_package::{
    Author, AuthorSpan, ChangeAuthors, Container, DiagnosticKind, Folio, FolioDocument,
    VersionSource, check,
};
use proptest::prelude::*;

fn author(name: &str, time: &str) -> Author {
    Author::new(name, time.parse().unwrap()).unwrap()
}

fn named<'a>(text: &'a str, spans: &[AuthorSpan]) -> Vec<(&'a str, String)> {
    let spans = spans.iter();
    spans
        .map(|span| (&text[span.range.clone()], span.author.name().to_owned()))
        .collect()
}

/// A folio that is tracked since it had this text, and its document.
fn tracked(path: &Path, text: &str) -> (Folio, FolioDocument) {
    let mut folio = Folio::create(path, text).unwrap();
    let documents = folio.documents().to_vec();
    folio
        .create_tracked(
            VersionSource::Tracking,
            "Tracked version",
            &documents,
            &Default::default(),
            &Fields::default(),
        )
        .unwrap();
    (folio, documents[0].clone())
}

fn save(folio: &mut Folio, id: &str, text: &str, authors: &ChangeAuthors) {
    let documents = folio.documents().to_vec();
    folio
        .publish_documents(
            &documents,
            &[("text.fdoc", text.as_bytes())],
            None,
            &[],
            &[(id, authors)],
            Default::default(),
        )
        .unwrap()
        .unwrap()
        .finish()
        .unwrap();
}

#[test]
fn names_follow_the_changes_until_these_are_accepted_or_rejected() {
    let mut earlier = String::from("The seller pays the fee.\n");
    let mut text = earlier.clone();
    let [ana, ben] = [
        ("Ana", "2026-12-25T10:00:00Z"),
        ("Ben", "2026-12-25T10:05:00Z"),
    ]
    .map(|(name, time)| author(name, time));
    let mut names = ChangeAuthors::new(&earlier, &text);
    let edit = |names: &mut ChangeAuthors, text: &mut String, old: &str, new: &str, who| {
        let at = text.find(old).unwrap();
        names.edit(&earlier, text, &[(at..at + old.len(), new.into())], who);
    };
    edit(&mut names, &mut text, "seller", "buyer", Some(&ana));
    edit(&mut names, &mut text, "fee", "whole fee", Some(&ben));
    // Ben writes inside what Ana added, and nobody known takes the full stop out.
    edit(&mut names, &mut text, "The ", "The big", Some(&ben));
    edit(&mut names, &mut text, ".", "", None);
    assert_eq!(text, "The bigbuyer pays the whole fee\n");
    let who = |name: &str| name.to_owned();
    assert_eq!(
        named(&text, &names.added()),
        [
            ("big", who("Ben")),
            ("buyer", who("Ana")),
            ("whole ", who("Ben"))
        ]
    );
    assert_eq!(named(&earlier, &names.removed()), [("seller", who("Ana"))]);
    let of: Vec<_> = names.of(&(4..10), &(4..12)).into_iter().collect();
    assert_eq!(of, [ana.clone(), ben.clone()]);

    // What Ben added goes again, and what Ana took out comes back: no trace of either.
    edit(&mut names, &mut text, "whole ", "", Some(&ana));
    edit(&mut names, &mut text, "bigbuyer", "seller", Some(&ben));
    assert_eq!(text, "The seller pays the fee\n");
    assert!(names.added().is_empty() && names.removed().is_empty());

    edit(&mut names, &mut text, "seller", "buyer", Some(&ana));
    names.accept(&mut earlier, &[(4..10, "buyer".into())], &text);
    assert_eq!(earlier, "The buyer pays the fee.\n");
    assert_eq!(names, ChangeAuthors::new(&earlier, &text));

    // A letter in a word changes the word, for one who reads the words.
    let mut text = String::from("One cat cannot see.\n");
    let earlier = text.clone();
    let mut names = ChangeAuthors::new(&earlier, &text);
    names.edit(&earlier, &mut text, &[(7..7, "s".into())], Some(&ana));
    names.edit(&earlier, &mut text, &[(12..12, " ".into())], Some(&ben));
    assert_eq!(text, "One cats can not see.\n");
    let [removed, added] = names.whole_words(&earlier, &text);
    let [ana_s, ben_s] = [who("Ana"), who("Ben")];
    assert_eq!(
        named(&earlier, &removed),
        [("cat", ana_s.clone()), ("cannot", ben_s.clone())]
    );
    assert_eq!(named(&text, &added), [("cats", ana_s), ("can not", ben_s)]);

    // One person who goes on is one, and later is another change.
    let mut names = ChangeAuthors::new("", "");
    let mut text = String::new();
    for (second, words) in [(0, "one "), (50, "two "), (59, "three "), (120, "four")] {
        let time = ana.time() + chrono::TimeDelta::seconds(second);
        let end = text.len();
        let who = Author::new("Ana", time);
        names.edit("", &mut text, &[(end..end, words.into())], who.as_ref());
    }
    assert_eq!(
        named(&text, &names.added()),
        [("one two three ", who("Ana")), ("four", who("Ana"))]
    );
}

#[test]
fn a_folio_keeps_the_names_with_what_it_writes_and_drops_those_without_a_place() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let first = "The seller pays the fee.\n";
    let (mut folio, document) = tracked(&path, first);
    let id = document.id();
    let mut text = first.to_owned();
    let mut names = folio.change_authors(id).unwrap().unwrap();
    let ana = author("Ana", "2026-12-25T10:00:00Z");
    names.edit(first, &mut text, &[(4..10, "buyer".into())], Some(&ana));
    save(&mut folio, id, &text, &names);

    let entry = |folio: &Path| {
        let entries = Container::open(folio).unwrap().entries().clone();
        let folio_package::Entry::File(bytes) = entries.get("tracked/authors.json")? else {
            return None;
        };
        Some(String::from_utf8(bytes.to_vec()).unwrap())
    };
    // The example of the specification.
    let expected = format!(
        r#"{{
  "documents": {{
    "{id}": {{
      "added": {{
        "length": 24,
        "spans": [
          {{
            "start": 4,
            "end": 9,
            "author": "Ana",
            "time": "2026-12-25T10:00:00Z",
            "check": "a888cee4"
          }}
        ]
      }},
      "removed": {{
        "length": 25,
        "spans": [
          {{
            "start": 4,
            "end": 10,
            "author": "Ana",
            "time": "2026-12-25T10:00:00Z",
            "check": "f8e1e3a2"
          }}
        ]
      }}
    }}
  }}
}}
"#
    );
    assert_eq!(entry(&path).unwrap(), expected);

    // What is written without names is by the one who is set, or by nobody.
    folio.set_author("Ben");
    let more = format!("{text}Ben adds this line.\n");
    folio.write_main_text(more.as_bytes()).unwrap();
    let mut folio = Folio::open(&path).unwrap();
    let found = |folio: &Folio, text: &str| {
        let names = folio.change_authors(id).unwrap().unwrap();
        named(text, &names.added())
            .into_iter()
            .map(|(words, name)| (words.to_owned(), name))
            .collect::<Vec<_>>()
    };
    let owned = |words: &str, name: &str| (words.to_owned(), name.to_owned());
    let both = [owned("buyer", "Ana"), owned("\nBen adds this line.", "Ben")];
    assert_eq!(found(&folio, &more), both);
    let more = more.replace("fee", "fee and what else is due on the day");
    folio.write_main_text(more.as_bytes()).unwrap();
    assert_eq!(found(&folio, &more), both);
    // An accepted change needs no name.
    folio
        .write_tracked_text(&document, b"The buyer pays the fee.\n")
        .unwrap();
    assert_eq!(found(&folio, &more), both[1..]);

    // Something else changes the text: its lines at the end are where they were from there,
    // and what was changed has no name.
    let mut container = Container::open(&path).unwrap();
    let mut entries = container.entries().clone();
    let lead = "A new line at the start, which is longer than what a check covers.\n";
    let other = format!("{lead}{more}");
    let is_lost = |folio: &Folio| {
        let found = check(folio);
        let mut kinds = found.iter().map(|found| &found.kind);
        kinds.any(|kind| matches!(kind, DiagnosticKind::LostAuthors))
    };
    let write = |entries: &folio_package::Entries| {
        let copy = directory.path().join("Changed.folio");
        _ = fs::remove_file(&copy);
        let written = Container::write(&copy, entries, None, Default::default());
        written.unwrap().finish().unwrap();
        Folio::open(&copy).unwrap()
    };
    Container::insert(&mut entries, "text.fdoc", other.as_bytes()).unwrap();
    let changed = write(&entries);
    assert_eq!(found(&changed, &other), both[1..]);
    assert!(!is_lost(&changed));
    let other = other.replace("this line", "a line");
    Container::insert(&mut entries, "text.fdoc", other.as_bytes()).unwrap();
    let changed = write(&entries);
    assert!(found(&changed, &other).is_empty());
    assert!(is_lost(&changed));

    // Names that cannot be read are none, and the file keeps them until there are others.
    let mut entries = container.entries().clone();
    Container::insert(&mut entries, "tracked/authors.json", b"{\"documents\": 1}").unwrap();
    let mut changed = write(&entries);
    assert!(found(&changed, &more).is_empty());
    let kinds = check(&changed);
    assert!(
        kinds
            .iter()
            .any(|one| matches!(one.kind, DiagnosticKind::MalformedAuthors(_)))
    );
    changed.write_main_text(more.as_bytes()).unwrap();
    changed.write_main_text(b"Other\n").unwrap();
    assert_eq!(
        entry(&directory.path().join("Changed.folio")).unwrap(),
        "{\"documents\": 1}"
    );

    // A program that changes the entries has its name too, and a copy to send has the names
    // only with the earlier version.
    container.set_author("Cleo");
    let mut entries = container.entries().clone();
    let at = more.len();
    let edits: [Edit; 1] = [(at..at, "And this.\n".into())];
    Container::edit_document(&mut entries, &document, &edits).unwrap();
    let saved = container.save(entries, Default::default()).unwrap();
    saved.unwrap().finish().unwrap();
    let folio = Folio::open(&path).unwrap();
    let more = format!("{more}And this.\n");
    let all = [both[1].clone(), owned("\nAnd this.", "Cleo")];
    assert_eq!(found(&folio, &more), all);
    for tracked in [true, false] {
        let copy = directory.path().join(format!("Copy {tracked}.folio"));
        let none = Default::default();
        folio
            .write_sendable_copy(
                &copy,
                &Default::default(),
                &Fields::default(),
                &none,
                &Default::default(),
                tracked,
            )
            .unwrap();
        assert_eq!(entry(&copy).is_some(), tracked);
        if tracked {
            assert_eq!(found(&Folio::open(&copy).unwrap(), &more), all);
        }
    }
    let mut folio = folio;
    folio.delete_tracked().unwrap();
    assert_eq!(entry(&path), None);
}

/// What the model says of a text: each letter, and who added it if it is new.
type Letters = Vec<(char, Option<usize>)>;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// The names are the same after the file is closed and opened, and each is on letters that
    /// this person wrote.
    #[test]
    fn edits_of_two_people_keep_their_names(
        earlier in "[a-dé \n]{0,60}",
        edits in prop::collection::vec(
            (0..2usize, any::<prop::sample::Index>(), 0..8usize, "[a-dé \n]{0,8}", 0..90i64),
            1..14,
        ),
    ) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Agreement.folio");
        let (mut folio, document) = tracked(&path, &earlier);
        let mut names = ChangeAuthors::new(&earlier, &earlier);
        let mut text = earlier.clone();
        let mut letters: Letters = earlier.chars().map(|ch| (ch, None)).collect();
        let mut time = "2026-12-25T10:00:00Z".parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        for (who, at, count, with, seconds) in edits {
            time += chrono::TimeDelta::seconds(seconds);
            let at = at.index(letters.len() + 1);
            let end = (at + count).min(letters.len());
            let byte = |at: usize| letters[..at].iter().map(|(ch, _)| ch.len_utf8()).sum::<usize>();
            let edits = [(byte(at)..byte(end), String::new()), (byte(end)..byte(end), with.clone())];
            letters.splice(at..end, with.chars().map(|ch| (ch, Some(who))));
            let author = Author::new(["Ana", "Ben"][who], time);
            names.edit(&earlier, &mut text, &edits, author.as_ref());
            let written: String = letters.iter().map(|(ch, _)| ch).collect();
            prop_assert_eq!(&text, &written);

            for (whole, spans) in [(&text, names.added()), (&earlier, names.removed())] {
                let mut end = 0;
                for span in &spans {
                    prop_assert!(end <= span.range.start && !span.range.is_empty());
                    prop_assert!(whole.get(span.range.clone()).is_some());
                    end = span.range.end;
                }
            }
            let mut at = 0;
            let added = names.added();
            for (ch, by) in &letters {
                let name = added.iter().find(|span| span.range.contains(&at));
                if let Some(span) = name {
                    prop_assert_eq!(by.map(|who| ["Ana", "Ben"][who]), Some(span.author.name()));
                }
                at += ch.len_utf8();
            }
            // The rest of both texts is the same, so nothing is without a name.
            let rest = |whole: &str, spans: &[AuthorSpan]| {
                let mut rest = whole.to_owned();
                for span in spans.iter().rev() {
                    rest.replace_range(span.range.clone(), "");
                }
                rest
            };
            prop_assert_eq!(rest(&text, &added), rest(&earlier, &names.removed()));
        }
        if text != earlier {
            save(&mut folio, document.id(), &text, &names);
            let folio = Folio::open(&path).unwrap();
            let opened = folio.change_authors(document.id()).unwrap().unwrap();
            prop_assert_eq!(opened, names);
        }
    }
}
