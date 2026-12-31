use folio_format::Fields;
use sheet_format::{DocumentText, Documents};

use super::*;
use crate::tests::{book, value};

const TABLE: &str = "::: table Duties\n\
    ? Every duty, in [Agreement] and [Papers]\n\
    Clause\n\
    What\n\
    Days {number}\n\
    From {file}\n\
    Deal {in=Papers}\n\
    Risk ? How bad is it?\n\
    :::\n\n\
    ::: table Papers\n\
    Deal {key}\n\
    Paper {file}\n\n\
    | Lease | Rent.fdoc\n\
    :::\n";

fn give(book: &mut Book, agreement: &str) {
    let document = |file: &str, name: &str, text: &str| DocumentText {
        file: file.into(),
        name: name.into(),
        text: text.into(),
    };
    book.set_documents(Documents {
        lists: Default::default(),
        list: vec![
            document("Agreement.fdoc", "Agreement", agreement),
            document("Rent.fdoc", "Rent", "Pay the rent."),
        ],
        fields: Fields::default(),
    });
}

fn id(book: &Book) -> Id {
    book.doc().named("Duties").unwrap().id
}

fn find(book: &Book, file: &str, clause: &str, what: &str, days: &str) -> Find {
    let sought = book.sought(id(book)).unwrap();
    let values = json!({"clause": clause, "What": what, "Days": days});
    Find {
        values: book
            .values_found(&sought, values.as_object().unwrap())
            .unwrap(),
        quote: what.into(),
        file: file.into(),
        ..Default::default()
    }
}

fn put(book: &mut Book, finds: Vec<(Is, Find)>, still: &[u32]) -> u32 {
    let of = id(book);
    let sought = book.sought(of).unwrap();
    let new = NewFound {
        basis: book.basis_sought(&sought, true).unwrap(),
        by: "Claude".into(),
        finds,
        still: still.iter().copied().collect(),
        ..Default::default()
    };
    book.change("Find", |book| book.put_found(of, new)).unwrap()
}

/// The rows of the table, and what is said of them.
fn said(book: &Book) -> String {
    let there = book.section(id(book)).unwrap();
    let rows = (2..=there.size().0).map(|row| {
        let found = book.found_in(id(book), row);
        let mark = match found {
            None => " typed",
            Some(there) if there.now.is_some() => " changed",
            Some(there) if there.gone => " gone",
            Some(there) if there.confirmed => " right",
            Some(_) => "",
        };
        format!("{}{mark}", value(book, &format!("Duties!B{row}")))
    });
    let mut said: Vec<String> = rows.collect();
    let others = there.found().into_iter().flat_map(|found| &found.rows);
    said.extend(others.filter(|there| there.row.is_none()).map(|there| {
        let state = if there.left_out { "out" } else { "new" };
        format!("({} {state})", there.find.quote)
    }));
    said.join(", ")
}

fn first() -> Book {
    let mut book = book(TABLE);
    give(&mut book, "Pay in 30 days.\nSend reports.\nInsure.");
    let finds = vec![
        (
            Is::New,
            find(&book, "Agreement", "1", "Pay in 30 days", "30"),
        ),
        (Is::New, find(&book, "Agreement", "2", "Send reports", "")),
        (Is::New, find(&book, "Agreement", "3", "Insure", "n/a")),
        (Is::New, find(&book, "Rent.fdoc", "", "Pay the rent", "")),
        (Is::New, find(&book, "Rent.fdoc", "", "Pay the rent", "")),
    ];
    assert_eq!(put(&mut book, finds, &[]), 4);
    book
}

#[test]
fn the_first_time_the_records_go_in_the_table() {
    let mut empty = book(TABLE);
    give(&mut empty, "Pay.");
    let sought = empty.sought(id(&empty)).unwrap();
    assert_eq!(
        (sought.problem.clone(), &sought.columns[..]),
        (None, &[1, 2, 3][..])
    );
    assert_eq!(empty.searched(&sought), Searched::ToAsk);
    let wrong = |values: Value| {
        empty
            .values_found(&sought, values.as_object().unwrap())
            .unwrap_err()
    };
    assert!(wrong(json!({"Clause": "1", "What": "x"})).contains("`Days` is missing"));
    assert!(wrong(json!({"Risk": "1"})).contains("Clause, What, Days"));
    assert!(wrong(json!({"Clause": "1", "What": "x", "Days": "a few"})).contains("a number"));
    assert!(wrong(json!({"Clause": "", "What": "", "Days": null})).contains("leave it out"));

    let mut book = first();
    let text = TABLE.replacen(
        "bad is it?\n:::",
        "bad is it?\n\n\
         | 1 | Pay in 30 days | 30 | Agreement | | |\n\
         | 2 | Send reports | | Agreement | | |\n\
         | 3 | Insure | | Agreement | | |\n\
         | | Pay the rent | | Rent.fdoc | Lease | |\n:::",
        1,
    );
    assert_eq!(book.text(0).unwrap(), text);
    assert_eq!(book.searched(&sought), Searched::Done);
    // It is in the file, with where each is from.
    let files = book.files().unwrap();
    let found = &files[0].answers.found[0];
    assert_eq!((found.section.as_str(), found.rows.len()), ("Duties", 4));
    let again = Book::open(&files);
    assert_eq!(said(&again), said(&book));
    // One step takes it all back.
    book.undo();
    assert_eq!(
        (
            book.text(0).unwrap(),
            book.files().unwrap()[0].answers.is_empty()
        ),
        (TABLE.into(), true)
    );
    book.redo();
    assert_eq!(
        (book.text(0).unwrap(), book.files().unwrap()),
        (text, files)
    );
    // Another name of a table or of a column changes nothing, and another text does.
    book.change("Name", |book| {
        let papers = book.doc().named("Papers").unwrap().id;
        book.rename_section(papers, "Contracts")?;
        book.rename_column(id(book), 2, "Who does what")
    })
    .unwrap();
    let sought = book.sought(id(&book)).unwrap();
    assert!(sought.text.ends_with("[Contracts]"));
    assert_eq!(book.searched(&sought), Searched::Done);
    assert_eq!(
        book.found_in(id(&book), 3).unwrap().find.values["Who does what"],
        "Send reports"
    );
    give(&mut book, "Pay in 45 days.");
    assert_eq!(book.searched(&sought), Searched::OutOfDate);
}

#[test]
fn later_nothing_changes_by_itself() {
    let mut book = first();
    let of = id(&book);
    book.change("Edit", |book| {
        book.confirm_found(of, 4)?;
        // The last one is not wanted, and a person writes one of the others anew.
        book.delete_records(of, 5, 1)?;
        book.set_input(of, 3, 2, Input::Text("Tell us".into()))?;
        book.insert_records(of, 5, 1)?;
        book.set_input(of, 5, 2, Input::Text("Mine".into()))
    })
    .unwrap();
    assert_eq!(
        said(&book),
        "Pay in 30 days, Tell us, Insure right, Mine typed, (Pay the rent out)"
    );

    give(&mut book, "Pay in 45 days.\nSend reports.\nKeep secrets.");
    let text = book.text(0).unwrap();
    let finds = vec![
        (
            Is::Row(2),
            find(&book, "Agreement", "1", "Pay in 45 days", "45"),
        ),
        // The same words, told in another way.
        (
            Is::Row(3),
            find(&book, "Agreement", "2", "Send all reports", ""),
        ),
        (Is::New, find(&book, "Agreement", "4", "Keep secrets", "")),
        (
            Is::LeftOut(0),
            find(&book, "Rent.fdoc", "", "Pay all the rent", ""),
        ),
    ];
    assert_eq!(put(&mut book, finds, &[3]), 0);
    assert_eq!(book.text(0).unwrap(), text);
    let open = "Pay in 30 days changed, Tell us, Insure gone, Mine typed, (Keep secrets new), (Pay all the rent out)";
    assert_eq!(said(&book), open);
    assert_eq!(said(&Book::open(&book.files().unwrap())), open);

    // Each is decided by itself, and can be undone.
    let new = find(&book, "Agreement", "4", "Keep secrets", "");
    let out = find(&book, "Rent.fdoc", "", "Pay all the rent", "");
    book.change("Decide", |book| {
        book.change_to_found(of, 2)?;
        book.keep_found(of, 4)?;
        book.add_found(of, &new, 4)?;
        book.leave_out(of, &out)
    })
    .unwrap();
    assert_eq!(value(&book, "Duties!C2"), "45");
    assert_eq!(value(&book, "Duties!D4"), "Agreement");
    assert_eq!(
        said(&book),
        "Pay in 45 days right, Tell us, Keep secrets right, Insure typed, Mine typed, (Pay all the rent out)"
    );
    book.undo();
    assert_eq!(said(&book), open);
    book.redo();

    // What was left out comes back only by hand, and then as any other.
    book.change("Bring back", |book| book.add_found(of, &out, 7))
        .unwrap();
    assert!(said(&book).ends_with("Mine typed, Pay all the rent right"));
    assert_eq!(value(&book, "Duties!E7"), "Lease");
    // One that was kept with other words is not suggested again.
    give(&mut book, "Pay in 60 days.");
    let finds = vec![(
        Is::Row(2),
        find(&book, "Agreement", "1", "Pay in 60 days", "60"),
    )];
    put(&mut book, finds.clone(), &[3, 4, 7]);
    book.change("Keep", |book| book.keep_found(of, 2)).unwrap();
    put(&mut book, finds, &[2, 3, 4, 7]);
    assert!(
        said(&book).starts_with("Pay in 45 days right, Tell us, Keep secrets right"),
        "{}",
        said(&book)
    );
}

#[test]
fn what_cannot_be_asked_says_why() {
    let mut book = book(TABLE);
    give(&mut book, "Pay.");
    let of = id(&book);
    let mut problem = |question: &str| {
        book.change("Ask", |book| book.set_table_question(of, Some(question)))
            .unwrap();
        let problem = book.sought(of).unwrap().problem;
        let findings = book.findings();
        let is_said = findings
            .iter()
            .any(|finding| Some(&finding.message) == problem.as_ref());
        assert_eq!(is_said, problem.is_some());
        problem.unwrap_or_default()
    };
    assert!(problem("Every duty").contains("in brackets"));
    assert!(problem("Every duty, in [Other]").contains("`Other`"));
    assert!(problem("Every duty, in [Duties]").contains("without a column"));
    assert_eq!(problem("Every duty, in [Papers] and [Agreement]"), "");
    // A document that shows the table cannot be where it comes from.
    give(&mut book, "| a {from=\"Duties[What]\"} |");
    assert!(
        book.sought(of)
            .unwrap()
            .problem
            .unwrap()
            .contains("shows this table")
    );
}

#[test]
fn what_was_left_unread_is_added_to_the_rest() {
    let mut book = book(TABLE);
    give(&mut book, "Pay in 30 days.\nSend reports.\nInsure.");
    let of = id(&book);
    let part = |from: &str| Unread {
        file: "Agreement".into(),
        pages: None,
        from: Some(from.into()),
    };
    let read = |book: &mut Book, find: Find, unread: Vec<Unread>| {
        let new = NewFound {
            basis: book.basis_sought(&book.sought(of).unwrap(), true).unwrap(),
            finds: vec![(Is::New, find)],
            unread,
            still: (2..=book.section(of).unwrap().size().0).collect(),
            ..Default::default()
        };
        book.change("Find", |book| book.put_found(of, new)).unwrap();
    };
    let one = find(&book, "Agreement", "1", "Pay in 30 days", "30");
    read(&mut book, one, vec![part("Send"), part("Insure")]);
    // The part that was read first is not missing now.
    let two = find(&book, "Agreement", "2", "Send reports", "");
    read(&mut book, two, vec![part("Pay"), part("Insure")]);
    let unread = |book: &Book| {
        let there = book.section(of).unwrap().found().unwrap();
        there.search.unread.clone()
    };
    assert_eq!(unread(&book), [part("Insure")]);
    let three = find(&book, "Agreement", "3", "Insure", "");
    read(&mut book, three, vec![part("Pay"), part("Send")]);
    assert_eq!(unread(&book), []);
    assert_eq!(said(&book), "Pay in 30 days, Send reports, Insure");
}

#[test]
fn an_empty_table_gets_the_columns_that_fit_its_question() {
    let mut book = book("::: table Rows\n? Every duty, in [Agreement]\nWhat\n:::\n");
    let of = book.doc().named("Rows").unwrap().id;
    let set = |book: &mut Book, columns: &[&str]| {
        let columns: Vec<String> = columns.iter().map(|line| (*line).into()).collect();
        book.change("Columns", |book| {
            book.set_sought_columns(of, "Duties", &columns)
        })
    };
    for wrong in ["Paper {file}", "Risk ? How bad?", "Sum = 1", ""] {
        assert!(set(&mut book, &["What", wrong]).is_err(), "{wrong}");
    }
    let before = book.files().unwrap();
    let columns = [
        "Who",
        "What",
        "Days {number}",
        "Risk {choice=\"Low, High\"}",
    ];
    set(&mut book, &columns).unwrap();
    let text = "::: table Duties\n? Every duty, in [Agreement]\nWho\nWhat\nDays {number}\n\
        Risk {choice=\"Low, High\"}\n:::\n";
    assert_eq!(book.files().unwrap()[0].text, text);
    book.undo();
    assert_eq!(book.files().unwrap(), before);
}
