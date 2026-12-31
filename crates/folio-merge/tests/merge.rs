//! Two people changed the same folio, each without knowing of the other.

use std::collections::BTreeMap;

use folio_merge::{CaseKind, ChangeKind, Kind, Merged, PartName, Review, Side, merge};
use folio_package::{Container, Entries, Entry, PartKind};

const DOCUMENT: &str = "\
# Agreement

The Buyer pays the price.
The Seller delivers.
";

const SHEET: &str = "\
::: grid Plan {rows=3 columns=2}
| Rent | 10
| Food | 20
| Total | =SUM(B1:B2)
:::
";

const SLIDES: &str = "\
::: slide
# Offer
[text] {at=1,1 box=4x2}
  Our price
:::
";

/// The entries of a folio with one document, one sheet and one presentation.
fn folio() -> Entries {
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", DOCUMENT.as_bytes()).unwrap();
    Container::add_document(&mut entries, "Annex", b"One\nTwo\n").unwrap();
    Container::add_slides(&mut entries, "Deck", SLIDES.as_bytes()).unwrap();
    let mut parts = Container::parts(&entries).unwrap();
    parts.retain(|part| part.kind() == PartKind::Sheet);
    let id = "000000000000000000000000000000aa".to_owned();
    parts.push(folio_package::FolioDocument::part(id, "Model.fsheet".into()).unwrap());
    Container::put_parts(&mut entries, PartKind::Sheet, &parts).unwrap();
    Container::insert(&mut entries, "Model.fsheet", SHEET.as_bytes()).unwrap();
    let fields = b"{\n  \"buyer\": \"Ana\",\n  \"seller\": \"Bea\"\n}\n";
    Container::insert(&mut entries, "fields/parties.json", fields).unwrap();
    entries
}

fn text(entries: &Entries, file: &str) -> String {
    match &entries[file] {
        Entry::File(bytes) => String::from_utf8(bytes.to_vec()).unwrap(),
        Entry::Directory => unreachable!(),
    }
}

fn with(mut entries: Entries, file: &str, old: &str, new: &str) -> Entries {
    let was = text(&entries, file);
    assert!(was.contains(old), "{old} is not in {was}");
    let now = was.replacen(old, new, 1);
    Container::insert(&mut entries, file, now.as_bytes()).unwrap();
    entries
}

fn without(mut entries: Entries, file: &str) -> Entries {
    let mut parts = Container::parts(&entries).unwrap();
    let kind = parts
        .iter()
        .find(|part| part.file() == file)
        .unwrap()
        .kind();
    parts.retain(|part| part.kind() == kind && part.file() != file);
    Container::put_parts(&mut entries, kind, &parts).unwrap();
    entries.remove(file);
    entries
}

struct Three([Vec<u8>; 3]);

impl Three {
    fn new(base: &Entries, mine: &Entries, theirs: &Entries) -> Self {
        Self([base, mine, theirs].map(|entries| Container::to_bytes(entries).unwrap()))
    }

    fn merge(&self, takes: &[(&str, Side)]) -> (Merged, Entries) {
        let takes: BTreeMap<_, _> = takes
            .iter()
            .map(|(id, side)| ((*id).into(), *side))
            .collect();
        let [base, mine, theirs] = &self.0;
        let merged = merge(Kind::Folio, base, mine, theirs, &takes).unwrap();
        let entries = Container::read(&merged.bytes).unwrap();
        (merged, entries)
    }
}

#[test]
fn changes_in_different_places_are_both_there() {
    let base = folio();
    let mine = with(base.clone(), "Model.fsheet", "rows=3", "rows=4");
    let mine = with(mine, "Model.fsheet", "| Food", "| Water | 5\n| Food");
    let mine = with(mine, "Model.fsheet", "B1:B2", "B1:B3");
    let mine = with(mine, "Agreement.fdoc", "delivers.", "delivers soon.");
    let mine = with(mine, "fields/parties.json", "Ana", "Cedar");
    let theirs = with(base.clone(), "Model.fsheet", "=SUM(B1:B2)", "=SUM(B1:B2)*2");
    let theirs = with(theirs, "Agreement.fdoc", "Buyer", "**Buyer**");
    let theirs = with(theirs, "Deck.fslides", "Our price", "Our best price");
    let three = Three::new(&base, &mine, &theirs);
    let (merged, entries) = three.merge(&[]);
    assert_eq!(merged.report.cases, []);
    assert_eq!(
        text(&entries, "Model.fsheet"),
        "::: grid Plan {rows=4 columns=2}\n| Rent | 10\n| Water | 5\n| Food | 20\n| Total | =SUM(B1:B3)*2\n:::\n"
    );
    assert_eq!(
        text(&entries, "Agreement.fdoc"),
        "# Agreement\n\nThe **Buyer** pays the price.\nThe Seller delivers soon.\n"
    );
    assert!(text(&entries, "Deck.fslides").contains("Our best price"));
    assert!(text(&entries, "fields/parties.json").contains("Cedar"));
    let said = |changes: &[folio_merge::Change]| -> Vec<_> {
        let one = |change: &folio_merge::Change| {
            let part = change.part.name.clone();
            (part, change.what.clone(), change.place.clone(), change.kind)
        };
        changes.iter().map(one).collect()
    };
    let expect = |all: &[(&str, &str, &str, ChangeKind)]| -> Vec<_> {
        let one = |(part, what, place, kind): &(&str, &str, &str, ChangeKind)| {
            ((*part).into(), (*what).into(), (*place).into(), *kind)
        };
        all.iter()
            .map(one)
            .collect::<Vec<(String, String, String, _)>>()
    };
    use ChangeKind::{Added, Changed};
    assert_eq!(
        said(&merged.report.changes.mine),
        expect(&[
            ("", "field", "parties.buyer", Changed),
            ("Agreement", "words", "Line 4", Changed),
            ("Model", "row", "Plan!A2:B2", Added),
        ])
    );
    assert_eq!(
        said(&merged.report.changes.theirs),
        expect(&[
            ("Agreement", "words", "Line 3", Changed),
            ("Deck", "words", "Slide 1, text", Changed),
            ("Model", "cell", "Plan!B3", Changed),
        ])
    );
    // A side that changed nothing leaves the bytes of the other.
    let alone = Three([three.0[0].clone(), three.0[0].clone(), three.0[2].clone()]);
    assert_eq!(alone.merge(&[]).0.bytes, three.0[2]);
}

/// Every one is a case with what each has, mine stays unless somebody chooses, and the same `id`
/// is there the next time.
#[test]
fn what_both_changed_can_be_chosen() {
    let base = folio();
    let cases = [
        ("Model.fsheet", "| 10", "| 11", "| 12", "Plan!B1"),
        (
            "Agreement.fdoc",
            "the price",
            "a price",
            "no price",
            "Line 3",
        ),
        (
            "Deck.fslides",
            "at=1,1",
            "at=2,1",
            "at=3,1",
            "Slide 1, text",
        ),
        (
            "Deck.fslides",
            "Our price",
            "My price",
            "Their price",
            "Slide 1, text",
        ),
        (
            "fields/parties.json",
            "Ana",
            "Cedar",
            "Dora",
            "parties.buyer",
        ),
    ];
    for (file, was, own, other, place) in cases {
        let mine = with(base.clone(), file, was, own);
        let theirs = with(base.clone(), file, was, other);
        let three = Three::new(&base, &mine, &theirs);
        let (merged, entries) = three.merge(&[]);
        let [case] = &merged.report.cases[..] else {
            panic!("{file}: {:#?}", merged.report.cases);
        };
        assert_eq!(case.place, place);
        assert_eq!(case.kind, CaseKind::BothChanged);
        assert_eq!((case.in_result, case.chosen), (Side::Mine, false));
        assert!(merged.report.is_open());
        assert_eq!(text(&entries, file), text(&mine, file));
        for (side, file_of) in [(Side::Mine, &mine), (Side::Theirs, &theirs)] {
            let (merged, entries) = three.merge(&[(&case.id, side)]);
            let [chosen] = &merged.report.cases[..] else {
                panic!("{file}");
            };
            assert_eq!(chosen.id, case.id);
            assert_eq!((chosen.in_result, chosen.chosen), (side, true));
            assert!(!merged.report.is_open());
            assert_eq!(text(&entries, file), text(file_of, file));
        }
    }
}

#[test]
fn a_part_that_one_deleted_and_the_other_changed_stays() {
    let base = folio();
    let cases = [
        ("Annex.fdoc", "Two", "Three", PartName::Document),
        ("Model.fsheet", "| 10", "| 11", PartName::Sheet),
        (
            "Deck.fslides",
            "Our price",
            "My price",
            PartName::Presentation,
        ),
    ];
    for (file, was, now, kind) in cases {
        let changed = with(base.clone(), file, was, now);
        let gone = without(base.clone(), file);
        for (mine, theirs, side, by) in [
            (&changed, &gone, Side::Mine, CaseKind::DeletedByTheirs),
            (&gone, &changed, Side::Theirs, CaseKind::DeletedByMine),
        ] {
            let three = Three::new(&base, mine, theirs);
            let (merged, entries) = three.merge(&[]);
            let [case] = &merged.report.cases[..] else {
                panic!("{file}: {:#?}", merged.report.cases);
            };
            assert_eq!((case.kind, case.part.kind), (by, kind));
            assert_eq!(case.in_result, side);
            assert_eq!(text(&entries, file), text(&changed, file));
            let other = match side {
                Side::Mine => Side::Theirs,
                Side::Theirs => Side::Mine,
            };
            let (_, entries) = three.merge(&[(&case.id, other)]);
            assert_eq!(entries, gone, "{file}");
        }
    }
}

#[test]
fn two_pictures_with_one_name_are_both_there() {
    let base = folio();
    let add = |bytes: &[u8], file: &str| {
        let mut entries = base.clone();
        Container::insert(&mut entries, "assets/image.png", bytes).unwrap();
        let now = format!("{}![Image](assets/image.png)\n", text(&entries, file));
        Container::insert(&mut entries, file, now.as_bytes()).unwrap();
        entries
    };
    let (mine, theirs) = (add(b"one", "Agreement.fdoc"), add(b"two", "Annex.fdoc"));
    let (merged, entries) = Three::new(&base, &mine, &theirs).merge(&[]);
    assert_eq!(merged.report.cases, []);
    for (file, picture) in [("Agreement.fdoc", "one"), ("Annex.fdoc", "two")] {
        let text_of = text(&entries, file);
        let (_, path) = text_of.rsplit_once("](").unwrap();
        assert_eq!(
            text(&entries, path.trim_end().trim_end_matches(')')),
            picture
        );
    }
}

/// What a document shows of the sheets follows the sheets, whoever changed them.
#[test]
fn values_of_the_sheets_are_nobodys_change() {
    let base = folio();
    let linked = |rent: &str, total: &str| {
        let fields = format!(
            "{{\n  \"rent\": {{\"type\": \"number\", \"value\": \"{rent}\", \"from\": \"Plan!B1\"}},\n  \"total\": {{\"type\": \"number\", \"value\": \"{total}\", \"from\": \"Plan!B3\"}}\n}}\n"
        );
        let mut entries = with(base.clone(), "Model.fsheet", "| 10", &format!("| {rent}"));
        Container::insert(&mut entries, "fields/parties.json", fields.as_bytes()).unwrap();
        entries
    };
    let start = linked("10", "30");
    let mine = linked("11", "31");
    let theirs = with(linked("10", "35"), "Model.fsheet", "| 20", "| 25");
    let (merged, entries) = Three::new(&start, &mine, &theirs).merge(&[]);
    assert_eq!(merged.report.cases, []);
    let fields = text(&entries, "fields/parties.json");
    assert!(
        fields.contains("\"11\"") && fields.contains("\"36\""),
        "{fields}"
    );
}

#[test]
fn files_by_themselves_come_together() {
    let none = BTreeMap::new();
    let both = |kind, [base, mine, theirs]: [&str; 3]| {
        let [base, mine, theirs] = [base, mine, theirs].map(str::as_bytes);
        let merged = merge(kind, base, mine, theirs, &none).unwrap();
        let text = String::from_utf8(merged.bytes).unwrap();
        (text, merged.report.cases.len())
    };
    let changed = |text: &str, was: &str, now: &str| text.replacen(was, now, 1);
    let document = [
        DOCUMENT.into(),
        changed(DOCUMENT, "delivers", "sells"),
        changed(DOCUMENT, "pays", "owes"),
    ];
    let expect = changed(&document[1], "pays", "owes");
    let [a, b, c] = &document;
    assert_eq!(both(Kind::Document, [a, b, c]), (expect, 0));
    let (b, c) = (changed(SHEET, "10", "11"), changed(SHEET, "10", "12"));
    assert_eq!(both(Kind::Sheet, [SHEET, &b, &c]), (b.clone(), 1));
    let (b, c) = (
        changed(SLIDES, "Offer", "Bid"),
        changed(SLIDES, "4x2", "5x2"),
    );
    let expect = changed(&b, "4x2", "5x2");
    assert_eq!(both(Kind::Presentation, [SLIDES, &b, &c]), (expect, 0));

    let wrong = merge(Kind::Folio, b"no", b"no", b"no", &none);
    assert!(wrong.is_err_and(|error| error.to_string().contains("cannot be read")));
    let takes = BTreeMap::from([("nothing".to_owned(), Side::Mine)]);
    let text = DOCUMENT.as_bytes();
    let wrong = merge(Kind::Document, text, text, text, &takes);
    assert!(wrong.is_err_and(|error| error.to_string().contains("no case")));
}

/// Others read it, so its names stay.
#[test]
fn the_report_is_json() {
    let (mine, theirs) = (
        DOCUMENT.replace("pays", "owes"),
        DOCUMENT.replace("pays", "gives"),
    );
    let [base, mine, theirs] = [DOCUMENT, &mine, &theirs].map(str::as_bytes);
    let report = merge(Kind::Document, base, mine, theirs, &BTreeMap::new())
        .unwrap()
        .report;
    let json = serde_json::to_value(&report).unwrap();
    let part = serde_json::json!({
        "id": "00000000000000000000000000000001", "name": "Document", "kind": "document",
    });
    let line = |word: &str| format!("The Buyer {word} the price.");
    let change = |word: &str| {
        serde_json::json!([{
            "part": part, "where": "Line 3", "what": "words", "kind": "changed",
            "before": line("pays"), "after": line(word),
        }])
    };
    assert_eq!(
        json,
        serde_json::json!({
            "version": 1,
            "changes": {"mine": change("owes"), "theirs": change("gives")},
            "cases": [{
                "id": report.cases[0].id, "part": part, "where": "Line 3", "what": "words",
                "kind": "both_changed", "base": line("pays"), "mine": line("owes"),
                "theirs": line("gives"), "in_result": "mine", "chosen": false,
            }],
        })
    );
}

#[test]
fn one_of_several_empty_rows_is_the_same_row_for_both() {
    let sheet = |rows: &str| format!("::: grid Plan {{rows=6 columns=2}}\n{rows}\n:::\n");
    let base = sheet("| Rent | 10\n|\n|\n|\n|\n| Total | 10");
    let mine = sheet("| Rent | 10\n|\n|\n| mine\n|\n| Total | 10");
    let theirs = sheet("| Rent | 10\n|\n|\n| theirs\n|\n| Total | 12");
    let files = [&base, &mine, &theirs].map(|text| text.as_bytes());
    let merged = merge(Kind::Sheet, files[0], files[1], files[2], &BTreeMap::new()).unwrap();
    let cases = &merged.report.cases;
    assert_eq!(cases.len(), 1, "{cases:?}");
    assert_eq!(cases[0].place, "Plan!A4");
    assert_eq!(cases[0].base, None);
    assert_eq!(merged.report.changes.mine.len(), 1);
    let both = sheet("| Rent | 10\n|\n|\n| mine\n|\n| Total | 12");
    assert_eq!(String::from_utf8(merged.bytes).unwrap(), both);
}

fn takes(items: &[(&str, Side)]) -> BTreeMap<String, Side> {
    let items = items.iter();
    items.map(|(id, side)| ((*id).to_owned(), *side)).collect()
}

#[test]
fn a_review_asks_about_all_that_they_did() {
    let base = folio();
    let mine = with(base.clone(), "Model.fsheet", "| Food | 20", "| Food | 21");
    let mine = with(mine, "Agreement.fdoc", "pays the price", "pays the fee");
    let mine = with(mine, "Agreement.fdoc", "Seller delivers.", "Seller sends.");
    let theirs = with(base.clone(), "Model.fsheet", "| Food | 20", "| Food | 22");
    let theirs = with(theirs, "Model.fsheet", "| Rent | 10", "| Rent | 11");
    let theirs = with(theirs, "Agreement.fdoc", "# Agreement", "# Contract");
    let theirs = with(
        theirs,
        "Agreement.fdoc",
        "Seller delivers.",
        "Seller ships.",
    );
    let theirs = with(theirs, "fields/parties.json", "Ana", "Cedar");
    let theirs = with(theirs, "Deck.fslides", "Our price", "Our best price");
    let [base, mine_bytes, theirs] = Three::new(&base, &mine, &theirs).0;
    let review = Review::open(Kind::Folio, &base, &mine_bytes, &theirs).unwrap();
    let first = review.resolve(&BTreeMap::new()).unwrap();
    let mut asked: Vec<_> = first
        .items
        .iter()
        .map(|item| (item.case.place.as_str(), item.is_clash))
        .collect();
    asked.sort_unstable();
    assert_eq!(
        asked,
        [
            ("Plan!B1", false),
            ("Plan!B2", true),
            ("Slide 1, text", false),
            ("parties.buyer", false),
        ]
    );
    // What is in a text is there: the title and one clash.
    assert_eq!(
        text(&first.entries, "Agreement.fdoc"),
        "# Contract\n\nThe Buyer pays the fee.\nThe Seller ships.\n"
    );
    let was: Vec<_> = first.before.values().map(String::as_str).collect();
    assert!(was.contains(&text(&mine, "Agreement.fdoc").as_str()));
    let lines: Vec<_> = first
        .lines
        .iter()
        .map(|line| line.mine.as_deref())
        .collect();
    assert_eq!(lines, [Some("The Seller sends.")]);

    // One is refused, while the person wrote something else in the working folio.
    let id = |place: &str| {
        let item = first.items.iter().find(|item| item.case.place == place);
        item.unwrap().case.id.clone()
    };
    let (food, rent) = (id("Plan!B2"), id("Plan!B1"));
    let live = with(first.entries.clone(), "Model.fsheet", "| Total", "| Sum");
    let second = review.resolve(&takes(&[(&food, Side::Mine)])).unwrap();
    assert_eq!(second.items.len(), first.items.len());
    let live = Review::follow(&live, &first.entries, &second.entries).unwrap();
    assert_eq!(
        text(&live, "Model.fsheet"),
        "::: grid Plan {rows=3 columns=2}\n| Rent | 11\n| Food | 21\n| Sum | =SUM(B1:B2)\n:::\n"
    );
    let third = review
        .resolve(&takes(&[(&food, Side::Theirs), (&rent, Side::Mine)]))
        .unwrap();
    let live = Review::follow(&live, &second.entries, &third.entries).unwrap();
    assert!(text(&live, "Model.fsheet").contains("| Rent | 10\n| Food | 22\n| Sum"));
    let bytes = review.finish(&live).unwrap().unwrap();
    let files = |mut entries: Entries| {
        entries.retain(|_, entry| *entry != Entry::Directory);
        entries
    };
    assert_eq!(files(Container::read(&bytes).unwrap()), files(live));

    // Whoever refuses all has their own file, to the byte.
    let all: BTreeMap<_, _> = first
        .items
        .iter()
        .map(|item| (item.case.id.clone(), Side::Mine))
        .collect();
    let none = review.resolve(&all).unwrap();
    let agreement = text(&mine, "Agreement.fdoc");
    let mut entries = none.entries;
    Container::insert(&mut entries, "Agreement.fdoc", agreement.as_bytes()).unwrap();
    assert_eq!(review.finish(&entries).unwrap(), Some(mine_bytes));
}

#[test]
fn a_part_that_is_a_file_by_itself_stays_one() {
    let sheet = |rent: &str| SHEET.replace("| Rent | 10", rent).into_bytes();
    let [base, theirs] = [sheet("| Rent | 10"), sheet("| Rent | 11")];
    let mine = SHEET.replace("| Food | 20", "| Food | 21").into_bytes();
    let review = Review::open(Kind::Sheet, &base, &mine, &theirs).unwrap();
    let first = review.resolve(&BTreeMap::new()).unwrap();
    let bytes = review.finish(&first.entries).unwrap().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("| Rent | 11\n| Food | 21"), "{text}");
    let id = first.items[0].case.id.clone();
    let none = review.resolve(&BTreeMap::from([(id, Side::Mine)])).unwrap();
    assert_eq!(review.finish(&none.entries).unwrap(), Some(mine.clone()));
    // The lines end as they do in mine, also where nothing of theirs stays.
    let windows = |bytes: &[u8]| {
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        text.replace('\n', "\r\n").into_bytes()
    };
    let [base, mine, theirs] = [&base, &mine, &theirs].map(|bytes| windows(bytes));
    let other = Review::open(Kind::Sheet, &base, &mine, &theirs).unwrap();
    let all = other.resolve(&BTreeMap::new()).unwrap();
    let end = other.finish(&all.entries).unwrap().unwrap();
    assert_eq!(end, windows(text.as_bytes()));
    let id = all.items[0].case.id.clone();
    let none = other.resolve(&BTreeMap::from([(id, Side::Mine)])).unwrap();
    assert_eq!(other.finish(&none.entries).unwrap(), Some(mine));
    // A document that came besides has no place in such a file.
    let mut more = first.entries;
    Container::add_document(&mut more, "Notes", b"One\n").unwrap();
    assert_eq!(review.finish(&more).unwrap(), None);
}

/// A file of fields is a file of its own, and two people can begin the same one.
#[test]
fn files_of_fields_come_together_by_their_fields() {
    let base = folio();
    let put = |entries: &Entries, file: &str, text: &str| {
        let mut entries = entries.clone();
        Container::insert(&mut entries, file, text.as_bytes()).unwrap();
        entries
    };
    let price = "fields/price.json";
    let mine = put(&base, price, "{\n  \"total\": \"5\"\n}\n");
    let theirs = put(&base, price, "{\n  \"deposit\": \"1\"\n}\n");
    let (merged, entries) = Three::new(&base, &mine, &theirs).merge(&[]);
    assert_eq!(merged.report.cases, []);
    let both = text(&entries, price);
    assert!(both.contains("total") && both.contains("deposit"), "{both}");
    // Nobody loses what they wrote in a file that the other one took away.
    let mine = with(base.clone(), "fields/parties.json", "Ana", "Cedar");
    let mut theirs = base.clone();
    theirs.remove("fields/parties.json");
    let three = Three::new(&base, &mine, &theirs);
    let (merged, _) = three.merge(&[]);
    let [case] = &merged.report.cases[..] else {
        panic!("{:?}", merged.report.cases);
    };
    assert_eq!(case.place, "fields/parties.json");
    let id = case.id.clone();
    let (_, entries) = three.merge(&[(&id, Side::Mine)]);
    assert!(text(&entries, "fields/parties.json").contains("Cedar"));
    let (_, entries) = three.merge(&[(&id, Side::Theirs)]);
    assert!(!entries.contains_key("fields/parties.json"));
}
