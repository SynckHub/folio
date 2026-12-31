//! The `folio` command on documents, and on a folio with both kinds.

use std::{
    fs,
    io::Write as _,
    path::Path,
    process::{Command, Output, Stdio},
};

use folio_package::{Container, Entries, Entry, Folio};
use serde_json::{Value, json};

const AGREEMENT: &str = "# Sale {align=center}\n\n#. Price\n   #. The Buyer pays {{deal.price}} within 30 days.\n   #. Interest runs after 30 days.\n#. Completion follows clause [](#price).\n";

const SHEET: &str = "::: grid Terms {rows=2 columns=2}\n| Price | 100\n| Tax | =B1*0.2\n:::\n";

fn folio(arguments: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_folio-cli"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn said(arguments: &[&str]) -> String {
    let output = folio(arguments, "");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{arguments:?}: {error}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_damaged_folio_becomes_one_that_opens() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Deal.folio");
    Folio::create(&path, "The Buyer pays 450,000.\n").unwrap();
    let file = path.to_str().unwrap();
    assert!(said(&["repair", file]).starts_with("This file is not damaged."));

    let mut bytes = fs::read(&path).unwrap();
    let place = bytes.windows(7).position(|place| place == b"450,000");
    bytes[place.unwrap()..][..3].fill(0xff);
    fs::write(&path, &bytes).unwrap();
    let error = String::from_utf8(folio(&["check", file], "").stderr).unwrap();
    assert!(error.contains("`folio repair`"), "{error}");
    let answer = said(&["repair", file]);
    assert!(
        answer.ends_with("Deal (repaired).folio.\n- Document 1: damaged, first at line 1.\n"),
        "{answer}"
    );
    let repaired = directory.path().join("Deal (repaired).folio");
    assert!(
        said(&["read", repaired.to_str().unwrap()])
            .contains("The Buyer pays \u{fffd}\u{fffd}\u{fffd},000.")
    );
    // Neither of the two is ever written over.
    assert!(!folio(&["repair", file], "").status.success());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

fn edit(file: &str, changes: Value) -> String {
    said(&["edit", file, &changes.to_string()])
}

fn refused(file: &str, changes: Value) -> String {
    let before = fs::read(file).unwrap();
    let output = folio(&["edit", file, &changes.to_string()], "");
    assert!(!output.status.success(), "{changes}");
    assert_eq!(fs::read(file).unwrap(), before);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.ends_with("Nothing was changed.\n"), "{error}");
    error
}

/// An agreement and two sheets.
fn deal(folder: &Path) -> String {
    let file = folder.join("deal.folio").to_str().unwrap().to_owned();
    let made = folio(&["new", &file, "--text", "-"], AGREEMENT);
    assert!(made.status.success());
    edit(
        &file,
        json!([
            {"rename": "Document 1", "to": "Agreement"},
            {"new_sheet": "Money", "text": SHEET},
            {"new_sheet": "Notes", "text": "::: text Notes\nThe Buyer is new.\n:::\n"},
            {"field": "deal.price", "to": "450000", "type": "money", "currency": "GBP"},
        ]),
    );
    file
}

fn entries(file: &str) -> Entries {
    Container::open(Path::new(file)).unwrap().entries().clone()
}

#[test]
fn a_document_is_changed_and_all_else_keeps_its_bytes() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let before = entries(file);
    let change = json!({"document": "agreement", "old": "within 30", "new": "within 45"});
    assert_eq!(
        edit(file, change),
        "Done.\nAgreement: changed in 1 place\n\n1 earlier problem is still there; `check` lists them all.\n"
    );
    let after = entries(file);
    for (path, entry) in &before {
        if path != "text.fdoc" {
            assert_eq!(after.get(path), Some(entry), "{path}");
        }
    }
    assert_eq!(
        after["text.fdoc"],
        Entry::File(
            AGREEMENT
                .replace("within 30", "within 45")
                .as_bytes()
                .into()
        )
    );
    // Without a name it is looked for everywhere. A folio with an earlier version keeps who
    // changed it.
    let mut tracked = Folio::open(Path::new(file)).unwrap();
    let documents = tracked.documents().to_vec();
    let fields = tracked.fields().cloned().unwrap_or_default();
    let source = folio_package::VersionSource::Tracking;
    tracked
        .create_tracked(source, "Before", &documents, &Default::default(), &fields)
        .unwrap();
    let change = json!({"old": "The Buyer pays", "new": "The Buyer owes"});
    said(&["edit", file, &change.to_string(), "--by", "Ana"]);
    let names = Folio::open(Path::new(file)).unwrap();
    let names = names.change_authors(documents[0].id()).unwrap().unwrap();
    let [removed, added] = [names.removed(), names.added()];
    assert_eq!((removed.len(), added.len()), (1, 1));
    assert_eq!(added[0].author.name(), "Ana");
    edit(file, json!({"old": "is new", "new": "is known"}));
    assert_eq!(
        said(&["read", file, "Notes"]),
        "::: text Notes\nThe Buyer is known.\n:::\n"
    );
    assert!(said(&["read", file]).contains("=== document Agreement ===\n# Sale"));
}

#[test]
fn agents_that_edit_at_the_same_time_lose_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    std::thread::scope(|scope| {
        for agent in 0..6 {
            scope.spawn(move || {
                for line in 0..4 {
                    let new = format!("Agent {agent} line {line}.\n");
                    edit(
                        file,
                        json!([{"document": "Agreement", "old": "", "new": new}]),
                    );
                }
            });
        }
    });
    let text = said(&["read", file, "Agreement"]);
    for agent in 0..6 {
        for line in 0..4 {
            let line = format!("Agent {agent} line {line}.");
            assert_eq!(text.matches(&line).count(), 1, "{line}\n{text}");
        }
    }
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn what_cannot_be_changed_says_why_and_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let answer = refused(file, json!({"old": "30 days", "new": "45 days"}));
    assert!(
        answer.contains("is there 2 times\n  Agreement, line 4 [1.1]:"),
        "{answer}"
    );
    let answer = refused(file, json!({"old": "Buyer", "new": "Purchaser"}));
    assert!(answer.contains("and 1 in the sheets"), "{answer}");
    let answer = refused(
        file,
        json!({"document": "Agreement", "old": "the buyer  pays", "new": ""}),
    );
    assert!(
        answer.contains("line 4:    #. The Buyer pays {{deal.price}}"),
        "{answer}"
    );
    for (change, reason) in [
        (
            json!([{"document": "Agreement", "old": "Sale", "new": "Loan"}, {"set": "Nobody!B1", "to": 1}]),
            "change 2 of 2",
        ),
        (
            json!({"document": "Annex", "text": ""}),
            "the documents are: Agreement",
        ),
        (
            json!({"sheet": "Agreement", "old": "Sale", "new": ""}),
            "say `document`",
        ),
        (
            json!({"new_document": "Money2", "text": SHEET}),
            "belongs in a sheet",
        ),
        (json!({"new_document": "agreement"}), "already"),
        (
            json!({"field": "deal.price", "to": "much"}),
            "an amount, such as",
        ),
        (
            json!({"field": "deal.Price", "to": "1"}),
            "cannot be the name",
        ),
        (json!({"field": "price", "to": "1"}), "`deal.price`"),
        (json!({"field": "paper", "to": "big"}), "a4, letter"),
        (
            json!({"field": "deal.fee", "to": "= deal.price * 2"}),
            "needs a \"type\"",
        ),
        (
            json!({"field": "deal.fee", "type": "number", "inputs": {"n": "number"}, "to": "= n * 2"}),
            "days: number, amount: money",
        ),
        (json!({"wrong": 1}), "{\"new_document\""),
        (json!({"old": "", "new": "More"}), "to which one to add"),
    ] {
        let answer = refused(file, change);
        assert!(answer.contains(reason), "{reason}: {answer}");
    }
}

#[test]
fn a_calculation_keeps_the_order_of_what_it_is_given() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let answer = edit(
        file,
        json!([
            {"field": "deal.late", "type": "money", "currency": "GBP", "inputs": "days: number, amount: money", "to": "= days * amount * 0.001"},
            {"document": "Agreement", "old": "", "new": "Late: {{= deal.late(10, deal.price)}}\n"},
            {"set": "Terms!B1", "to": "=deal.late(10, 5000)"},
        ]),
    );
    assert!(
        answer.contains("(days, amount) = days * amount * 0.001"),
        "{answer}"
    );
    assert!(!answer.contains("Wrong since"), "{answer}");
    // Another formula keeps what it is given.
    let answer = edit(
        file,
        json!([{"field": "deal.late", "to": "= days * amount * 0.002"}]),
    );
    assert!(
        answer.contains("(days, amount) = days * amount * 0.002"),
        "{answer}"
    );
}

#[test]
fn both_kinds_and_the_fields_are_changed_in_one_save() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let answer = edit(
        file,
        json!([
            {"document": "Agreement", "old": "", "new": "#. Law\n"},
            {"field": "deal.price", "to": "£400,000"},
            {"field": "deal.deposit", "to": "= deal.price * 0.1", "type": "money", "currency": "GBP"},
            {"set": "Terms!B1", "to": 200},
            {"new_document": "Schedule", "text": "See clause [](#nowhere).\n"},
        ]),
    );
    for part in [
        "Agreement: 1 line added\n",
        "Schedule: a new document\n",
        "deal.price: £450,000.00 -> £400,000.00\n",
        "deal.deposit: empty -> £40,000.00\n",
        "no text has {{deal.deposit}} yet",
        "Wrong since this edit:\n- Schedule, line 1: Undefined cross-reference \"nowhere\"\n",
        "Terms!B2: 20 -> 40\n",
    ] {
        assert!(answer.contains(part), "{part}: {answer}");
    }
    let names: Vec<_> = Folio::open(Path::new(file))
        .unwrap()
        .parts()
        .iter()
        .map(|part| part.name().to_owned())
        .collect();
    assert_eq!(names, ["Agreement", "Schedule", "Money", "Notes"]);
    assert!(said(&["read", file, "Agreement"]).starts_with(&format!("{AGREEMENT}#. Law\n")));

    let checked = folio(&["check", file], "");
    assert_eq!(checked.status.code(), Some(1));
    edit(file, json!({"delete": "Schedule"}));
    edit(file, json!({"old": "#. Price", "new": "#. Price {#price}"}));
    assert_eq!(said(&["check", file]), "Nothing is wrong.\n");
}

#[test]
fn a_document_is_found_by_its_words_with_its_numbers() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let found = said(&["find", file, "buyer"]);
    assert!(
        found.starts_with("Agreement, line 4 [1.1]:    #. The Buyer pays {{deal.price}}"),
        "{found}"
    );
    assert!(
        found.contains("text of Notes: The Buyer is new."),
        "{found}"
    );
    assert!(!said(&["find", file, "buyer", "Agreement"]).contains("Notes"));
    assert!(!said(&["find", file, "buyer", "Notes"]).contains("Agreement"));
    assert_eq!(said(&["find", file, "Tax", "Terms"]), "Terms!A2: Tax\n");
    assert!(said(&["find", file, "450"]).contains("field deal.price: £450,000.00\n"));
    assert!(
        said(&["read", file, "text.fdoc"]).ends_with("\n1.1: #. The Buyer pays {{deal.price}} within 30 days.\n1.2: #. Interest runs after 30 days.\n2: #. Completion follows clause [](#price).\n")
    );
    assert_eq!(
        said(&["show", file]),
        "Document Agreement: 6 lines, 24 words\nSheet Money\n- grid Terms: 2 rows, 2 columns\nSheet Notes\n- text Notes: 4 words\n"
    );
}

#[test]
fn a_document_gets_pages_of_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let pages = json!({"orientation": "landscape", "paper": "a3", "margins": "2 cm", "columns": 2, "notes": "end"});
    edit(
        file,
        json!([
            {"new_document": "Prices", "text": "[header]\n  One\n[header]\n  Two\n", "pages": pages},
            {"document": "Agreement", "pages": {"cover": "middle"}},
        ]),
    );
    let shown = said(&["show", file]);
    assert!(
        shown.contains("a cover with its text in the middle\n"),
        "{shown}"
    );
    assert!(
        shown.contains(", landscape, paper a3, margins 2 cm, 2 columns, footnotes at its end\n"),
        "{shown}"
    );
    let checked = String::from_utf8(folio(&["check", file], "").stdout).unwrap();
    assert!(
        checked.contains("Prices, header or footer: `[header]` does nothing"),
        "{checked}"
    );

    edit(
        file,
        json!({"document": "Prices", "pages": {"orientation": "", "paper": "", "margins": "", "columns": "", "notes": ""}}),
    );
    edit(
        file,
        json!({"document": "Agreement", "pages": {"cover": ""}}),
    );
    let shown = said(&["show", file]);
    assert!(
        shown.contains("Document Prices: 4 lines, 4 words\n"),
        "{shown}"
    );
    for (wrong, why) in [
        (json!({"paper": "big"}), "paper takes a4"),
        (json!({"margins": "none"}), "margins takes normal"),
        (json!({"header": "x"}), "`pages` has"),
    ] {
        let error = refused(file, json!({"document": "Prices", "pages": wrong}));
        assert!(error.contains(why), "{error}");
    }
}

/// The example of a guide has to be right.
#[test]
fn the_example_of_the_guide_is_right() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a.folio");
    let file = file.to_str().unwrap();
    let guide = said(&["guide", "documents"]);
    let start = guide.find("# Consulting").unwrap();
    let example = &guide[start..guide.find("\nLINES\n").unwrap()];
    assert!(
        folio(&["new", file, "--text", "-"], example)
            .status
            .success()
    );
    edit(
        file,
        json!([
            {"field": "terms.date", "to": "2027-04-15", "type": "date"},
            {"field": "parties.client", "to": "Alder Ltd"},
            {"field": "price.fee", "to": 4100, "type": "money", "currency": "GBP"},
        ]),
    );
    assert_eq!(said(&["check", file]), "Nothing is wrong.\n");

    // And so has the list of changes of the first one.
    let guide = said(&["guide"]);
    let start = guide.find("\n[\n").unwrap() + 1;
    let changes = &guide[start..start + guide[start..].find("\n]\n").unwrap() + 2];
    let file = &deal(folder.path());
    let output = folio(&["edit", file, "-"], changes);
    assert!(output.status.success(), "{output:?}");
}

const TERMS: &str = "::: grid Terms {rows=3 columns=2}\nB1 {format=\"£#,##0\"}\nname Price = B1\n| Price | 100\n| Tax | =B1*0.2\n| Rate | =1/0\n:::\n\n::: table Payments\nDay {date format=\"d mmmm yyyy\"}\nTotal {number format=\"£#,##0\"}\n\n| 2027-03-01 | 60\n| 2027-06-01 | 40\n:::\n";

#[test]
fn documents_follow_the_sheets() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("deal.folio");
    let file = file.to_str().unwrap();
    assert!(folio(&["new", file, "--text", "-"], "").status.success());
    let text = "#. Price\n   #. The Buyer pays {{deal.price}}, plus {{= deal.price * 0.2 | money}}.\n\n|= Day {from=Payments} |\n";
    let price = json!({"field": "deal.price", "from": "Terms!Price"});
    let made = edit(
        file,
        json!([
            {"new_sheet": "Money", "text": TERMS},
            {"rename": "Document 1", "to": "Agreement"},
            {"document": "Agreement", "text": text},
            price,
            {"field": "deal.deposit", "type": "money", "currency": "GBP", "to": "= deal.price * 0.1"},
        ]),
    );
    let follows =
        "Agreement follows the sheets: deal.price empty -> £100.00, the table from `Payments`\n";
    assert!(made.contains(follows), "{made}");
    let read = || said(&["read", file, "Agreement"]);
    let table =
        "|= Day {from=Payments} |= Total |\n| 1 March 2027 | £60 |\n| 1 June 2027 | £40 |\n";
    assert!(read().contains(table), "{}", read());
    let check = || {
        let output = folio(&["check", file], "");
        assert!(!output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(!check().contains("Agreement"), "{}", check());

    // A comment stays with its words, and the parts are written together.
    let folio_now = Folio::open(Path::new(file)).unwrap();
    let document = folio_now.documents()[0].clone();
    let source = folio_now.main_text().unwrap();
    let at = source.find("1 June").unwrap();
    let thread = folio_package::CommentThread::new(
        folio_package::CommentAnchor::at(&source, at..at + 6).unwrap(),
        folio_package::Comment::new("Ana".into(), "Why?".into()).unwrap(),
    );
    let mut folio_now = folio_now;
    let documents = folio_now.documents().to_vec();
    folio_now
        .write_documents_with_comments(
            &documents,
            &[],
            None,
            &[(document.id(), &[thread.unwrap()])],
        )
        .unwrap();
    let changed = edit(
        file,
        json!([
            {"set": "Terms!B1", "to": "120"},
            {"rename": "Payments", "to": "Instalments"},
            {"add": "Instalments", "rows": "| 2027-01-01 | 5"},
        ]),
    );
    assert!(
        changed.contains("\nAgreement follows the sheets: deal.price £100.00 -> £120.00, the table from `Instalments`\nThe fields follow the sheets: deal.deposit £10.00 -> £12.00\n"),
        "{changed}"
    );
    assert!(read().contains("|= Day {from=Instalments} |= Total |\n"));
    let folio_now = Folio::open(Path::new(file)).unwrap();
    let source = folio_now.main_text().unwrap();
    let anchor = folio_now.comments(document.id()).unwrap().remove(0).anchor;
    assert_eq!(&source[anchor.start..anchor.end], "1 June");
    assert_eq!(anchor.start, source.find("1 June").unwrap());

    // What was there may go away, and is reported.
    let gone = edit(file, json!([{"delete": "Terms!1:1"}]));
    let line = "- Agreement, line 2 [1.1]: deal.price: The name `Price` in `Terms` does not stand for cells.\n";
    assert!(gone.contains(line), "{gone}");
    assert!(check().contains(line));

    // A new source has to be right.
    for (change, say) in [
        (
            json!({"field": "deal.fee", "from": "Terms!B9", "type": "number"}),
            "fields/deal.json: deal.fee: There are no cells `Terms!B9`.",
        ),
        (
            json!({"field": "deal.fee", "from": "Terms!B2", "type": "number"}),
            "`Terms!B2` has an error",
        ),
        (
            json!({"field": "deal.fee", "from": "Terms!A1", "to": "1"}),
            "not both",
        ),
        (
            json!({"field": "paper", "from": "Terms!A1"}),
            "is a setting of the page",
        ),
        (
            json!({"field": "deal.price", "to": "1"}),
            "comes from the sheets",
        ),
        (
            json!({"new_document": "B", "text": "\n| a {from=Nothing} |\n"}),
            "B, line 2: There is no section `Nothing`.",
        ),
    ] {
        let error = refused(file, change);
        assert!(error.contains(say), "{error}");
    }
    edit(
        file,
        json!([{"field": "deal.price", "from": ""}, {"field": "deal.price", "to": "7"}]),
    );

    // Another program changed the sheet and not the document.
    let mut entries = entries(file);
    let sheet = "Money.fsheet";
    let Entry::File(bytes) = &entries[sheet] else {
        panic!()
    };
    let other = String::from_utf8(bytes.to_vec())
        .unwrap()
        .replace("| 5", "| 6");
    Container::insert(&mut entries, sheet, other.as_bytes()).unwrap();
    let stamp = Container::open(Path::new(file)).unwrap().stamp();
    Container::write(Path::new(file), &entries, Some(stamp), Default::default()).unwrap();
    let found = check();
    let line = "Agreement, line 4: `Instalments` shows something else now.";
    assert!(found.contains(line), "{found}");
    edit(file, json!([{"field": "deal.fee", "to": "1"}]));
    assert!(read().contains("| 1 January 2027 | £6 |\n"));
}

#[test]
fn a_sheet_reads_a_document_of_its_folio() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let sheet = "::: table Papers\nPaper {file}\nDays {number} ? In how many days is it paid in [Paper]?\n\n| Agreement\n:::\n";
    edit(file, json!([{"new_sheet": "Papers", "text": sheet}]));
    let wrong = edit(file, json!({"set": "Papers!A2", "to": "Sale.fdoc"}));
    assert!(
        wrong.contains("documents of this folio are `Agreement`"),
        "{wrong}"
    );
    edit(file, json!({"set": "Papers!A2", "to": "Agreement"}));
    let printed = "1. Price\n1.1 The Buyer pays £450,000.00 within 30 days.\n";
    let asked = said(&["ask", file]);
    assert!(asked.contains(printed), "{asked}");
    let read = said(&["read", file, "Agreement", "--printed"]);
    assert!(read.contains(printed), "{read}");
    let answer = |quote: &str| json!({"answer": "Papers!B2", "to": "30", "quote": quote});
    let error = refused(file, answer("pays {{deal.price}} within 30 days"));
    assert!(error.contains("within 30 days"), "{error}");
    edit(
        file,
        answer("1.1 The Buyer pays £450,000.00 within 30 days"),
    );
    let check = |file: &str| String::from_utf8(folio(&["check", file], "").stdout).unwrap();
    assert!(!check(file).contains("Papers!"), "{}", check(file));

    // The price comes from another sheet, so its change reaches the answer.
    let price = json!([{"field": "deal.price", "from": "Terms!B1"}]);
    let old = "1 answer out of date";
    assert!(edit(file, price).contains(old));
    edit(file, answer("The Buyer pays £100.00 within 30 days"));
    assert!(!check(file).contains(old));
    let changed = edit(file, json!({"set": "Terms!B1", "to": "90"}));
    assert!(
        changed.contains(
            "In the sheets, because the documents changed:\n- Papers: 1 answer out of date"
        ),
        "{changed}"
    );
    edit(file, answer("The Buyer pays £90.00 within 30 days"));

    // Now the document shows what comes from it.
    edit(file, json!({"field": "deal.price", "from": "Papers!B2"}));
    let circle = "Papers!B2: `Agreement` shows what comes from this answer";
    assert!(check(file).contains(circle), "{}", check(file));
    refused(file, answer("The Buyer pays £30.00 within 30 days"));
}

const DECK: &str = "::: slide\n# Six buyers\n[row]\n  - Alder\n  - Beech\n  [table]\n    | Alder | {{deal.price}} |\n:::\n\n::: slide {hidden}\n# If they ask\nIts bank has not agreed.\n:::\n";

#[test]
fn a_presentation_is_read_searched_changed_and_checked() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let before = entries(file);
    let added = edit(
        file,
        json!({"new_presentation": "Board deck", "text": DECK}),
    );
    assert!(added.starts_with("Done.\nBoard deck: a new presentation\n"));
    assert!(!added.contains("Wrong since"), "{added}");
    assert_eq!(said(&["read", file, "board deck"]), DECK);
    assert!(said(&["show", file]).contains("Presentation Board deck: 2 slides\n"));
    assert_eq!(
        said(&["find", file, "bank", "Board deck"]),
        "Board deck, line 12 [hidden slide]: Its bank has not agreed.\n"
    );
    assert!(said(&["find", file, "Alder"]).contains("Board deck, line 4 [slide 1]:   - Alder\n"));

    // What is wrong since is said, with its slide.
    let changed = edit(
        file,
        json!([
            {"presentation": "Board deck", "old": "[row]", "new": "[row]{fill=accent}"},
            {"presentation": "Board deck", "old": "Six buyers", "new": "Five buyers"},
        ]),
    );
    assert!(changed.contains("Wrong since this edit"), "{changed}");
    assert!(
        changed.contains("Board deck, line 3 [slide 1]: `[row]` is shown as text"),
        "{changed}"
    );
    let output = folio(&["check", file], "");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Board deck, line 3 [slide 1]"));
    // Everything else has its bytes.
    let mut after = entries(file);
    after.remove("Board deck.fslides").unwrap();
    for (name, entry) in before.iter().filter(|(name, _)| *name != "info.json") {
        assert_eq!(after.get(name), Some(entry), "{name}");
    }

    for (change, why) in [
        (
            json!({"document": "Board deck", "old": "a", "new": "b"}),
            "is a presentation",
        ),
        (
            json!({"presentation": "Agreement", "old": "a", "new": "b"}),
            "is a document",
        ),
        (
            json!({"document": "Agreement", "old": "", "new": DECK}),
            "belong in a presentation",
        ),
        (json!({"new_presentation": "board deck"}), "already"),
    ] {
        let error = refused(file, change);
        assert!(error.contains(why), "{error}");
    }
    edit(
        file,
        json!([{"rename": "Board deck", "to": "Pitch"}, {"old": "Five buyers", "new": "Two buyers"}]),
    );
    assert!(said(&["read", file, "Pitch"]).contains("# Two buyers"));

    // Any part goes beside any other, and nothing else changes.
    let order = || {
        let folio = folio_package::Folio::open(Path::new(file)).unwrap();
        let parts = folio.parts().iter().map(|part| part.name().to_owned());
        parts.collect::<Vec<_>>()
    };
    let (was, before) = (order(), entries(file));
    let last = was.last().unwrap();
    let moved = edit(file, json!({"move": last, "before": was[0]}));
    assert!(
        moved.contains(&format!("{last} is before {} now", was[0])),
        "{moved}"
    );
    let mut now = was.clone();
    now.rotate_right(1);
    assert_eq!(order(), now);
    let changed = entries(file).into_iter();
    let changed = changed.filter(|(name, bytes)| before[name] != *bytes);
    assert_eq!(changed.count(), 1);
    edit(file, json!({"move": last, "after": now.last().unwrap()}));
    assert_eq!(order(), was);
    assert!(refused(file, json!({"move": last, "after": last})).contains("beside itself"));
    assert!(refused(file, json!({"move": last})).contains("before"));

    // What is in Support is not in a PDF or a Word file, unless it is asked for.
    edit(
        file,
        json!([{"new_document": "Workings", "text": "Kept aside\n"}, {"field": "deal.fee", "to": "5"}]),
    );
    edit(
        file,
        json!([{"move": "Workings", "to": "support"}, {"move": "deal", "after": "properties"}]),
    );
    assert_eq!(order().last().unwrap(), "Workings");
    let shown = said(&["show", file]);
    assert!(
        shown.contains("others: Workings, fields/deal.json"),
        "{shown}"
    );
    let word = folder.path().join("Out.docx");
    let word = word.to_str().unwrap();
    let texts = || {
        let file = folio_docx::import(&fs::read(word).unwrap()).unwrap();
        let texts = file.documents.into_iter().map(|one| one.source);
        texts.collect::<String>()
    };
    let made = said(&["export", file, word]);
    assert!(made.contains("not in it: Workings"), "{made}");
    assert!(!texts().contains("Kept aside"));
    said(&["export", file, word, "--name", "Workings", "--replace"]);
    assert_eq!(texts(), "Kept aside\n");
    edit(file, json!({"move": "Workings", "to": "main"}));
    assert!(!said(&["show", file]).contains("Workings, "));
    said(&["export", file, word, "--replace"]);
    assert!(texts().contains("Kept aside"));
    edit(file, json!({"delete": "Workings"}));
    edit(file, json!({"delete": "Pitch"}));
    assert!(!said(&["show", file]).contains("Presentation"));
}

#[test]
fn a_presentation_is_a_pdf_or_a_powerpoint_file_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let file = &deal(folder.path());
    let out = |name: &str| folder.path().join(name).to_str().unwrap().to_owned();
    edit(
        file,
        json!({"new_presentation": "Board deck", "text": DECK}),
    );
    let documents = said(&["export", file, &out("deal.pdf")]);
    assert!(
        documents.contains("The presentations and the sheets are not in it, and go in files of their own. A presentation goes"),
        "{documents}"
    );
    let slides = said(&["export", file, &out("deck.pdf"), "--name", "Board deck"]);
    assert!(
        slides.contains(
            "The documents and the sheets are not in it, and go in files of their own.\n"
        ),
        "{slides}"
    );
    let [deal, deck] = ["deal.pdf", "deck.pdf"].map(|name| fs::read(out(name)).unwrap());
    assert!(deck.starts_with(b"%PDF") && deck != deal);

    // PowerPoint files are made from the only one, and become folios.
    let powerpoint = &out("deck.pptx");
    let made = said(&["export", file, powerpoint]);
    assert!(
        made.contains(
            "The documents and the sheets are not in it, and go in files of their own.\n"
        ),
        "{made}"
    );
    said(&["import", powerpoint]);
    assert!(said(&["read", &out("deck.folio")]).contains("# Six buyers"));

    // One that is a file by itself stays that.
    let alone = &out("Pitch.fslides");
    assert!(folio(&["new", alone, "--text", "-"], DECK).status.success());
    edit(alone, json!({"old": "Six buyers", "new": "Two buyers"}));
    let text = fs::read_to_string(alone).unwrap();
    assert_eq!(text, DECK.replace("Six buyers", "Two buyers"));
    assert!(said(&["export", alone, &out("pitch.pdf")]).contains("Created"));
    let error = refused(alone, json!({"new_document": "Notes", "text": "One"}));
    assert!(error.contains("one presentation by itself"), "{error}");
}

/// What an assistant learns from is right.
#[test]
fn the_example_of_the_guide_for_slides_has_nothing_wrong() {
    let folder = tempfile::tempdir().unwrap();
    let guide = said(&["guide", "slides"]);
    let example = guide.split_once("EXAMPLE\n\n").unwrap().1;
    let example = example.split_once("\nSLIDES\n").unwrap().0;
    let file = folder.path().join("deck.folio");
    let made = folio(
        &["new", file.to_str().unwrap(), "--slides", "--text", "-"],
        example,
    );
    let made = String::from_utf8(made.stdout).unwrap();
    assert!(made.ends_with("Nothing is wrong.\n"), "{made}");
}

/// Fields and sheets are one calculation: a formula uses a field, and that can come from a cell.
#[test]
fn the_sheets_use_the_fields() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("deal.folio");
    let file = file.to_str().unwrap();
    assert!(folio(&["new", file, "--text", "-"], "").status.success());
    let sheet = "::: grid Fees {rows=4 columns=2}\nB1:B3 {money=GBP}\n\n| Tax | =deal.price*rate.tax\n| Costs | 50\n| All | =deal.total+B1\n| Close | =deal.signing+30\n:::\n";
    let made = edit(
        file,
        json!([
            {"new_sheet": "Money", "text": sheet},
            {"field": "deal.price", "type": "money", "currency": "GBP", "to": "1000"},
            {"field": "rate.tax", "type": "percent", "to": "20%"},
            {"field": "deal.signing", "type": "date", "to": "2027-01-01"},
            {"field": "deal.costs", "from": "Fees!B2"},
            {"field": "deal.total", "type": "money", "currency": "GBP", "to": "= deal.price + deal.costs"},
        ]),
    );
    assert!(!made.contains("Wrong"), "{made}");
    // `deal.total` is only in the sheets, so it is not one that nothing uses.
    assert!(!made.contains("deal.total}} yet"), "{made}");
    assert!(made.contains("Fees!B3: empty -> £1,250.00\n"), "{made}");
    let answer = edit(file, json!({"field": "deal.price", "to": "2000"}));
    let changed = "In the sheets, because the fields changed:\n- Fees!B1: £200.00 -> £400.00\n- Fees!B3: £1,250.00 -> £2,450.00\n";
    assert!(answer.contains(changed), "{answer}");
    // The results are saved with it, and the cell goes through the field to another cell.
    let checked = String::from_utf8(folio(&["check", file], "").stdout).unwrap();
    assert!(!checked.contains("Fees"), "{checked}");
    let answer = edit(file, json!({"set": "Fees!B2", "to": "60"}));
    assert!(
        answer.contains("Fees!B3: £2,450.00 -> £2,460.00\n"),
        "{answer}"
    );
    let answer = edit(file, json!({"set": "Fees!B2", "to": "=B3"}));
    let circle = "these need each other: Fees!B2 → Fees!B3 → deal.total → deal.costs → Fees!B2";
    assert!(answer.contains(circle), "{answer}");
}
