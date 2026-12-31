use std::collections::BTreeSet;

use folio_format::settle::{Clash, Side as Kept};
use proptest::prelude::*;
use sheet_format::{Area, Cells, Comment, CommentAnchor, Find, FoundRow, Input, Paper, TabFile};

use super::*;
use crate::{
    About, Book, Moment, Paste,
    tests::{
        edits::{KINDS, act, start, values},
        tab, value,
    },
};

type Edit = (u8, u32, u32, u32);

/// More kinds of what people do, besides those of the other tests.
const MORE: u8 = 20;

fn cases(count: u32) -> ProptestConfig {
    let cases = std::env::var("CASES").map_or(count, |cases| cases.parse().unwrap());
    ProptestConfig {
        cases,
        max_shrink_iters: 3000,
        failure_persistence: None,
        ..Default::default()
    }
}

fn edits(count: usize) -> impl Strategy<Value = Vec<Edit>> {
    // Two of them only show something if both do them in one place.
    let last = KINDS + MORE - 1;
    let what = prop_oneof![5 => 0..=last, 1 => Just(KINDS + 17), 2 => Just(KINDS + 18)];
    let one = (what, 0u32..50, 0u32..50, 0u32..50);
    proptest::collection::vec(one, 1..count)
}

/// `name` is who does it, for the ids of comments.
fn does(book: &mut Book, name: &str, (what, a, b, c): Edit) {
    if what < KINDS {
        return act(book, (what, a, b, c));
    }
    let tabs = book.doc().tabs.len();
    let tab = b as usize % tabs;
    let sections: Vec<Id> = book.doc().sections().map(|section| section.id).collect();
    let id = sections.get(a as usize % sections.len().max(1)).copied();
    let texts = ["Rate", "Notes\n\nand more", "# Head\n", "a line \u{e9}\n"];
    let text = texts[c as usize % texts.len()];
    let threads: Vec<String> = {
        let tabs = book.doc().tabs.iter();
        let all = tabs.flat_map(|tab| tab.threads.iter());
        all.map(|thread| thread.id.clone()).collect()
    };
    let thread = threads.get(a as usize % threads.len().max(1)).cloned();
    let comment = |text: &str| Comment {
        id: format!("{name}{a}.{b}.{c}"),
        author: name.into(),
        created: "2026-12-25T10:00:00Z".into(),
        text: text.into(),
    };
    let blocks = book.doc().tabs[tab].blocks.len();
    let block = c as usize % blocks.max(1);
    let _ = book.change("Random", |book| match what - KINDS {
        0 => book
            .add_tab(
                c as usize % 4,
                Some(["Sheet", "Notes", "Model"][a as usize % 3]),
            )
            .map(|_| ()),
        1 => book.rename_tab(tab, ["Notes", "Plan", "Model"][a as usize % 3]),
        2 => book.delete_tab(tab),
        3 => book.move_tab(tab, c as usize % tabs),
        4 => {
            let new = sheet_format::Section::Text(sheet_format::Text {
                name: ["Text", "Notes"][a as usize % 2].into(),
                text: text.into(),
                ..Default::default()
            });
            book.add_section(tab, block, new).map(|_| ())
        }
        5 => {
            let mut texts = book.doc().tabs[tab].sections();
            let there = texts.find_map(|section| Some((section.id, section.words()?.to_owned())));
            let (id, old) = there.ok_or("no text")?;
            drop(texts);
            let at = (0..=old.len()).filter(|at| old.is_char_boundary(*at));
            let at = at.collect::<Vec<_>>();
            let at = at[a as usize % at.len()];
            let new = format!("{}{text}{}", &old[..at], &old[at..]);
            book.write_words(id, new)
        }
        6 => {
            let section = book.words_at(tab, block).ok_or("no text")?;
            book.delete_section(section)
        }
        7 => book.move_block((tab, block), (c as usize % tabs, a as usize % 5)),
        8 => {
            let id = id.ok_or("nothing")?;
            let cells = Cells::cell(b % 4 + 1, c % 3 + 1);
            book.add_thread(About::Cells(id, cells), comment("Why?"))
                .map(|_| ())
        }
        9 => {
            let anchor = CommentAnchor {
                start: 2,
                end: 6,
                quote: "Comp".into(),
                prefix: String::new(),
                suffix: String::new(),
                replaced: None,
            };
            book.add_thread(About::Text(tab, anchor), comment("What?"))
                .map(|_| ())
        }
        10 => book.reply(&thread.ok_or("none")?, comment("Yes")),
        11 => book.resolve(&thread.ok_or("none")?, b % 2 == 0),
        12 => {
            let thread = thread.ok_or("none")?;
            let there = book.thread(&thread).ok_or("none")?;
            let id = there.comments[b as usize % there.comments.len()].id.clone();
            match c % 2 {
                0 => book.delete_comment(&thread, &id),
                _ => book.change_comment(&thread, &id, "Changed"),
            }
        }
        13 => {
            let texts = [
                "[window B1:B4] {show=column at=C2:D5}",
                "[text] {at=B2:D4}\nHello",
                "[line] {at=B3 to=E9}",
                "[window Payments] {show=column columns=\"Client, Amount\" at=B2:D9}",
            ];
            let lines: Vec<&str> = texts[c as usize % texts.len()].lines().collect();
            let (thing, _) = slide_format::read_thing(&lines, 0).ok_or("no thing")?;
            let id = id.ok_or("nothing")?;
            let keys: Vec<i32> = book.things(id).iter().map(|there| there.key).collect();
            match (b % 3, keys.get(a as usize % keys.len().max(1))) {
                (1, Some(key)) => book.set_thing(id, *key, thing),
                (2, Some(key)) => match c % 2 {
                    0 => book.delete_things(id, &[*key]),
                    _ => book.order_things(id, &[*key], b % 2 == 0),
                },
                _ => book.add_thing(id, thing).map(|_| ()),
            }
        }
        15 => {
            let texts = [
                "=SUM('Open by client'[Due])+A2*B$3",
                "=SUM('By status'[Alder],Sellers!B2:B4)",
                "=COUNTA('Open by client'[Nope])+SUM(Sellers!A:B)+Sellers!C3",
                "='Open by client'[Client",
            ];
            let input = Input::parse(texts[a as usize % texts.len()]);
            book.set_input(id.ok_or("nothing")?, b % 4 + 1, c % 4 + 1, input)
        }
        // Something that can be told from all else, or a formula for the same column.
        17 => {
            let tables = book
                .doc()
                .sections()
                .filter(|there| there.table().is_some());
            let tables: Vec<(Id, u32)> = tables.map(|there| (there.id, there.size().0)).collect();
            let (id, rows) = *tables.get(a as usize % tables.len().max(1)).ok_or("none")?;
            let column = c % 4 + 1;
            let formulas = ["Amount*2", "7*2", "\"same\""];
            match b % 5 {
                0 | 1 => book.set_column_formula(id, column, Some(formulas[(b / 5) as usize % 3])),
                // The one after the last is a new record.
                _ => {
                    let typed = match a % 5 {
                        4 => "same".into(),
                        _ => format!("{name}typed{a}x{b}x{c}"),
                    };
                    book.set_input(id, b % rows + 2, column, Input::parse(&typed))
                }
            }
        }
        // The same in a few cells of a grid, which can be joined or show other results.
        18 => {
            let grids = book.doc().sections().filter(|there| there.grid().is_some());
            let grids: Vec<Id> = grids.map(|there| there.id).collect();
            let id = *grids.get(a as usize % grids.len().max(1)).ok_or("none")?;
            let (row, column) = (c % 4 + 2, c / 4 % 3 + 2);
            let cells = Cells {
                row,
                column,
                last_row: row + b / 10 % 2,
                last_column: column + 1,
            };
            match b % 10 {
                0 | 1 => book.merge(id, cells),
                2 | 3 => book.set_vary(id, cells, Some("A1"), (b > 25).then_some("A2")),
                4 => match b / 10 % 2 {
                    0 => book.unmerge(id, cells),
                    _ => book.set_vary(id, cells, None, None),
                },
                5 => match b / 10 {
                    0 => book.insert_rows(id, row, 1),
                    1 => book.delete_rows(id, row, 1),
                    2 => book.insert_columns(id, column, 1),
                    _ => book.delete_columns(id, column, 1),
                },
                _ => {
                    let typed = format!("{name}typed{a}x{b}x{c}");
                    book.set_input(id, row, column, Input::parse(&typed))
                }
            }
        }
        // What was found for the records of a table.
        19 => {
            let tables = book
                .doc()
                .sections()
                .filter(|there| there.table().is_some());
            let tables: Vec<(Id, u32)> = tables.map(|there| (there.id, there.size().0)).collect();
            let (id, rows) = *tables.get(a as usize % tables.len().max(1)).ok_or("none")?;
            let name_of = book.section(id)?.columns()[0].name.clone();
            let find = |text: &str| Find {
                values: [(name_of.clone(), text.to_owned())].into(),
                quote: text.into(),
                file: "Agreement".into(),
                ..Default::default()
            };
            let row = b / 10 % rows.max(2) + 1;
            let open = book.section(id)?.found().and_then(|found| {
                let mut open = found.rows.iter().filter(|there| there.row.is_none());
                open.next().map(|there| there.find.clone())
            });
            if b % 10 > 0 && book.section(id)?.table().unwrap().question.is_none() {
                book.set_table_question(id, Some("All, in [Agreement]"))?;
            }
            match b % 10 {
                0 => book.set_table_question(id, (c % 2 == 0).then_some("Each, in [Payments]")),
                1 => book.confirm_found(id, row),
                2 => book.add_found(id, &open.ok_or("none")?, row + 1),
                3 => book.leave_out(id, &open.ok_or("none")?),
                4 => book.change_to_found(id, row),
                5 => book.keep_found(id, row),
                6 => {
                    book.found_mut(id)?.search.read = vec![format!("{name}{c}")];
                    Ok(())
                }
                kind => {
                    let is_there = kind > 7 && (2..=rows).contains(&row);
                    let found = book.found_mut(id)?;
                    found.rows.push(FoundRow {
                        row: is_there.then_some(row),
                        find: find(&format!("{name}{a}")),
                        now: (is_there && c % 3 == 0).then(|| find(&format!("now {c}"))),
                        gone: is_there && c % 3 == 1,
                        ..Default::default()
                    });
                    found.sort();
                    Ok(())
                }
            }
        }
        14 => book.resize(id.ok_or("nothing")?, b % 9 + 1, c % 7 + 1),
        _ => match b % 4 {
            3 => {
                let breaks = |line: u32| [line % 6 + 2, line % 4 + 3].into_iter().collect();
                let paper = Paper {
                    area: Area::parse(["B1:C3", "A:B", "2:4"][a as usize % 3]),
                    rows: breaks(a),
                    columns: breaks(c),
                    ..Default::default()
                };
                book.set_paper(id.ok_or("nothing")?, paper)
            }
            0 => book.set_freeze(id.ok_or("nothing")?, Some((c % 3 + 1, a % 3 + 1))),
            1 => book.set_plain(id.ok_or("nothing")?, c % 2 == 0),
            _ => book
                .table_from(
                    id.ok_or("nothing")?,
                    Cells {
                        row: 1,
                        column: 1,
                        last_row: a % 3 + 2,
                        last_column: c % 3 + 1,
                    },
                    "Made",
                )
                .map(|_| ()),
        },
    });
}

/// What it says in the file, each written anew. Spelling by hand is only of the one who has it.
fn written(book: &mut Book) -> Vec<TabFile> {
    let now = book.now();
    book.write_anew();
    // Answers of a table that is not there any more wait only here.
    for tab in &mut book.doc_mut().tabs {
        tab.lost_answers = Default::default();
    }
    let files = book.files().unwrap();
    book.go_back_to(&now);
    let mut files = files;
    for file in &mut files {
        file.comments.sort_by(|a, b| a.id.cmp(&b.id));
    }
    files
}

/// The lines of a text without how somebody spells them.
fn plain(text: &str) -> Vec<String> {
    let lines = text.lines().map(|line| line.to_lowercase());
    lines
        .map(|line| line.replace(' ', "").replace("when=", "when"))
        .collect()
}

fn compare(one: &mut Book, other: &mut Book) -> Result<(), String> {
    let (mut a, mut b) = (written(one), written(other));
    // A formula that cannot be read can be in the words of the one who typed it.
    for (a, b) in a.iter_mut().zip(&mut b).filter(|(a, b)| a.text != b.text) {
        if plain(&a.text) == plain(&b.text) {
            b.text.clone_from(&a.text);
        }
    }
    for (a, b) in a.iter().zip(&b) {
        if a != b {
            let differ = |a: Vec<String>, b: Vec<String>| {
                let only: Vec<String> = a.into_iter().filter(|line| !b.contains(line)).collect();
                only.join("\n")
            };
            let rest = |file: &TabFile| {
                let mut all = vec![format!("{:?} {:?}", file.name, file.file)];
                all.extend(file.comments.iter().map(|there| format!("{there:?}")));
                all.extend(
                    file.answers
                        .of_cells
                        .iter()
                        .map(|there| format!("{there:?}")),
                );
                all.extend(file.answers.found.iter().map(|there| format!("{there:?}")));
                all.extend(file.answers.others.iter().map(|there| format!("{there:?}")));
                all
            };
            return Err(format!(
                "--- one\n{}\n--- other\n{}\n---\n{}",
                differ(rest(a), rest(b)),
                differ(rest(b), rest(a)),
                similar::TextDiff::from_lines(&a.text, &b.text).unified_diff()
            ));
        }
    }
    if a.len() != b.len() {
        return Err("not as many sheets".into());
    }
    same_sum(one, other).map_err(|error| format!("another sum {error}"))?;
    // What is saved is what is here.
    for book in [one, other] {
        let saved = Book::open(&book.files().unwrap());
        same_sum(book, &saved).map_err(|error| format!("saved with another sum {error}"))?;
    }
    Ok(())
}

fn same_sum(one: &Book, other: &Book) -> Result<(), String> {
    if one.check() == other.check() {
        return Ok(());
    }
    let (a, b) = (one.said(), other.said());
    let only = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter()
            .filter(|there| !b.contains(there))
            .take(5)
            .cloned()
            .collect()
    };
    Err(format!("{:#?}\n{:#?}", only(&a, &b), only(&b, &a)))
}

/// The cells that show something else.
fn other_results(one: &Book, other: &Book) -> Vec<((String, u32, u32, String), String)> {
    // A loop that does not settle has no results to compare.
    if !one.settled || !other.settled {
        return Vec::new();
    }
    let both = values(one).into_iter().zip(values(other));
    let differ = both.filter(|(a, b)| a != b).take(5);
    differ.map(|(a, b)| (a, b.3)).collect()
}

fn through_the_wire(change: &BookChange) -> BookChange {
    let text = serde_json::to_string(change).unwrap();
    let back: BookChange = serde_json::from_str(&text).unwrap();
    assert_eq!(back, *change, "{text}");
    assert_eq!(serde_json::to_string(&back).unwrap(), text);
    back
}

fn together(book: &mut Book, name: &str, edits: &[Edit]) {
    let _ = book.change("Random", |book| {
        for edit in edits {
            does(book, name, *edit);
        }
        Ok(())
    });
}

/// The name of a section can be one that a cell could have too.
#[test]
fn a_chart_follows_a_section_called_like_a_cell() {
    let mut mine = start(false, true);
    let id = mine.doc().named("By status").unwrap().id;
    let rename = |book: &mut Book, id, name| {
        let done = book.change("Rename", |book| book.rename_section(id, name));
        done.unwrap();
    };
    rename(&mut mine, id, "Q1");
    let mut again = Book::open(&mine.files().unwrap());
    let id = again.doc().named("Q1").unwrap().id;
    rename(&mut again, id, "Quarter");
    assert!(again.text(0).unwrap().contains("[window Quarter] {"));
}

/// A chart that somebody adds to a section of charts, changes, moves and deletes there.
#[test]
fn charts_of_a_section_come_to_others() {
    let mut mine = start(false, true);
    let mut theirs = Book::open(&mine.files().unwrap());
    let id = mine.doc().named("Drawn").unwrap().id;
    let chart = |text: &str| slide_format::read_thing(&[text], 0).unwrap().0;
    let mut send = |mine: &mut Book, does: &dyn Fn(&mut Book) -> crate::Result<()>| {
        let before = mine.now();
        mine.change("Chart", |book| does(book)).unwrap();
        let sent = through_the_wire(&mine.difference(&before));
        theirs.receive(&sent).unwrap();
        compare(mine, &mut theirs).unwrap();
    };
    let added = std::cell::Cell::new(0);
    send(&mut mine, &|book| {
        added.set(book.add_thing(id, chart("[window Terms!A2:B3] {show=column}"))?);
        Ok(())
    });
    assert!(mine.text(0).unwrap().contains("[window Terms!A2:B3]"));
    let key = added.get();
    send(&mut mine, &|book| {
        book.set_thing(id, key, chart("[window Terms!A2:B4] {show=pie}"))
    });
    send(&mut mine, &|book| book.order_things(id, &[key], false));
    send(&mut mine, &|book| book.delete_things(id, &[key]));
}

proptest! {
    #![proptest_config(cases(60))]

    /// What one does comes to another who has the same.
    #[test]
    fn a_change_says_all_that_was_done(
        reports: bool,
        first in edits(6),
        steps in proptest::collection::vec(edits(4), 1..4),
    ) {
        let mut mine = start(false, reports);
        together(&mut mine, "a", &first);
        let mut theirs = Book::open(&mine.files().unwrap());
        let mut quiet = Book::open(&mine.files().unwrap());
        quiet.set_calculates(false);
        same_sum(&mine, &theirs).map_err(TestCaseError::fail)?;
        for step in &steps {
            let before = mine.now();
            together(&mut mine, "a", step);
            let done = mine.now();
            let change = mine.difference(&before);
            let sent = through_the_wire(&change);
            theirs.receive(&sent).unwrap();
            quiet.receive(&sent).unwrap();
            if let Err(error) = compare(&mut mine, &mut theirs) {
                return Err(TestCaseError::fail(format!("{step:?}\n{}\n{error}", serde_json::to_string(&sent).unwrap())));
            }
            // The looks of a report are in the order of its columns, if it has them.
            let texts = [&mut theirs, &mut quiet].map(|book| {
                let mut lines = plain(&book.text(0).unwrap());
                lines.sort_unstable();
                lines.join("\n")
            });
            let diff = similar::TextDiff::from_lines(&texts[0], &texts[1]);
            let diff = diff.unified_diff().to_string();
            prop_assert!(diff.is_empty(), "without results {:?}\n{}", step, diff);
            same_sum(&theirs, &quiet).map_err(|error| TestCaseError::fail(format!("quiet {error}")))?;
            // The one who did it can take it as the others do.
            mine.at_once(&before, &change).unwrap();
            if let Err(error) = compare(&mut mine, &mut theirs) {
                return Err(TestCaseError::fail(format!("at once {step:?}\n{error}")));
            }
            let differ = other_results(&mine, &theirs);
            prop_assert!(differ.is_empty(), "{:?} {:#?}", step, differ);
            prop_assert!(mine.difference(&done).is_empty() || change.has_structure() || !change.is_plain());
        }
    }
}

proptest! {
    #![proptest_config(cases(60))]

    /// Undoing what one did leaves what others did since, and gives back what was there before
    /// if nobody did anything.
    #[test]
    fn a_step_is_undone_for_everybody(
        reports: bool,
        first in edits(4),
        step in edits(4),
        others in proptest::collection::vec(edits(3), 0..3),
    ) {
        undone(reports, &first, &step, &others).map_err(TestCaseError::fail)?;
    }
}

fn undone(
    reports: bool,
    first: &[Edit],
    step: &[Edit],
    others: &[Vec<Edit>],
) -> Result<(), String> {
    let mut mine = start(false, reports);
    together(&mut mine, "a", first);
    let mut earlier = Book::open(&mine.files().unwrap());
    let mut theirs = Book::open(&mine.files().unwrap());
    let before = mine.now();
    together(&mut mine, "a", step);
    let done = mine.difference(&before);
    mine.at_once(&before, &done).unwrap();
    let after = mine.now();
    theirs.receive(&through_the_wire(&done)).unwrap();
    for one in others {
        let from = theirs.now();
        together(&mut theirs, "b", one);
        let change = theirs.difference(&from);
        theirs.at_once(&from, &change).unwrap();
        mine.receive(&through_the_wire(&change)).unwrap();
    }
    let is_alone = mine.difference(&after).is_empty();
    let undo = mine.reversal(&before, &after);
    let now = mine.now();
    mine.receive(&undo).unwrap();
    theirs.receive(&through_the_wire(&undo)).unwrap();
    compare(&mut mine, &mut theirs)?;
    if is_alone {
        compare(&mut mine, &mut earlier).map_err(|error| format!("not as before: {error}"))?;
        // And again.
        let undone = mine.now();
        mine.go_back_to(&now);
        let mut then = Book::open(&mine.files().unwrap());
        mine.go_back_to(&undone);
        let redo = mine.reversal(&now, &undone);
        mine.receive(&redo).unwrap();
        compare(&mut mine, &mut then).map_err(|error| format!("not done again: {error}"))?;
    }
    Ok(())
}

/// The server of a room, with all states of its book.
struct Server {
    book: Book,
    states: Vec<BookState>,
    changes: Vec<(usize, BookChange)>,
}

/// The app of somebody in it.
struct App {
    book: Book,
    /// How many changes of the server it has.
    known: usize,
    /// The state with these.
    base: BookState,
    /// What it sent, and the state with that.
    sent: Option<(BookChange, BookState)>,
    /// What it did since.
    waits: BookChange,
}

/// The same book as if it was opened from its files.
fn again(book: &mut Book) -> Book {
    let mut again = Book::open(&book.files().unwrap());
    again.set_calculates(book.calculates);
    again
}

impl Server {
    /// It has the files from the beginning and all changes since.
    fn starts_again(&mut self, files: &[TabFile]) {
        let mut book = Book::open(files);
        book.set_calculates(self.book.calculates);
        self.states = vec![book.now()];
        for (_, change) in &self.changes {
            book.receive(&through_the_wire(change)).unwrap();
            self.states.push(book.now());
        }
        self.book = book;
    }

    fn take(&mut self, app: usize, known: usize, change: &BookChange) {
        let mut change = through_the_wire(change);
        for at in known..self.changes.len() {
            let (from, onto) = (&self.states[at], &self.states[at + 1]);
            change = self.book.rebase(from, &change, onto);
        }
        self.book.receive(&change).unwrap();
        self.states.push(self.book.now());
        self.changes.push((app, change));
    }
}

impl App {
    /// It has the files as the server knew them, and what waits.
    fn starts_again(&mut self) {
        self.book.go_back_to(&self.base);
        self.book = again(&mut self.book);
        self.base = self.book.now();
        if let Some((sent, state)) = &mut self.sent {
            *sent = through_the_wire(sent);
            self.book.receive(sent).unwrap();
            *state = self.book.now();
        }
        self.waits = through_the_wire(&self.waits);
        self.book.receive(&self.waits).unwrap();
    }

    fn edit(&mut self, name: &str, edits: &[Edit]) {
        together(&mut self.book, name, edits);
        let from = self.sent.as_ref().map_or(&self.base, |(_, state)| state);
        self.waits = self.book.difference(from);
        self.book.at_once(from, &self.waits).unwrap();
    }

    fn send(&mut self, index: usize, server: &mut Server) {
        if self.sent.is_some() || self.waits.is_empty() {
            return;
        }
        let change = std::mem::take(&mut self.waits);
        server.take(index, self.known, &change);
        self.sent = Some((change, self.book.now()));
    }

    /// Takes the next change from the server.
    fn hear(&mut self, index: usize, server: &Server) -> bool {
        let Some((of, change)) = server.changes.get(self.known) else {
            return false;
        };
        self.known += 1;
        if *of == index {
            let (sent, state) = self.sent.take().unwrap();
            assert_eq!(sent, *change, "both move it to the same");
            self.base = state;
            return true;
        }
        let theirs = through_the_wire(change);
        self.book.go_back_to(&self.base);
        self.book.receive(&theirs).unwrap();
        let mut from = std::mem::replace(&mut self.base, self.book.now());
        let mut onto = self.base.clone();
        if let Some((sent, state)) = &mut self.sent {
            *sent = self.book.rebase(&from, sent, &onto);
            self.book.receive(sent).unwrap();
            from = std::mem::replace(state, self.book.now());
            onto = state.clone();
        }
        self.waits = self.book.rebase(&from, &self.waits, &onto);
        self.book.receive(&self.waits).unwrap();
        true
    }
}

/// Who, what they do, and an edit. They edit most, then send or hear of others, and sometimes a
/// program ends and starts again.
type Event = (usize, u8, Edit);

fn events(n: usize) -> impl Strategy<Value = Vec<Event>> {
    let edit = (0u8..KINDS + MORE, 0u32..50, 0u32..50, 0u32..50);
    proptest::collection::vec((0usize..3, 0u8..24, edit), 1..n)
}

fn in_a_room(reports: bool, quiet: bool, first: &[Edit], events: &[Event]) -> Result<(), String> {
    let mut book = start(false, reports);
    together(&mut book, "z", first);
    let files = book.files().unwrap();
    // Who does not calculate has the same, without results.
    let open = |is_quiet: bool| {
        let mut book = Book::open(&files);
        book.set_calculates(!is_quiet);
        book
    };
    let book = open(quiet);
    let mut server = Server {
        states: vec![book.now()],
        changes: Vec::new(),
        book,
    };
    let mut apps: Vec<App> = (0..3)
        .map(|index| {
            let book = open(quiet && index == 2);
            App {
                known: 0,
                base: book.now(),
                sent: None,
                waits: BookChange::default(),
                book,
            }
        })
        .collect();
    for (who, what, edit) in events {
        let app = &mut apps[*who];
        match what {
            // Only what it hears goes in a book without results.
            0..=11 if !app.book.calculates => {}
            0..=11 => app.edit(["a", "b", "c"][*who], &[*edit]),
            12..=17 => app.send(*who, &mut server),
            18..=22 => _ = app.hear(*who, &server),
            _ if edit.0 % 2 == 0 => app.starts_again(),
            _ => server.starts_again(&files),
        }
    }
    let is_quiet = |apps: &[App], server: &Server| {
        let mut apps = apps.iter();
        apps.all(|app| {
            app.known == server.changes.len() && app.sent.is_none() && app.waits.is_empty()
        })
    };
    while !is_quiet(&apps, &server) {
        for (index, app) in apps.iter_mut().enumerate() {
            app.send(index, &mut server);
            while app.hear(index, &server) {}
        }
    }
    // Results have to be there to be the same.
    let mut whole = again(&mut server.book);
    whole.set_calculates(true);
    for (index, app) in apps.iter_mut().enumerate() {
        same_sum(&server.book, &app.book).map_err(|error| format!("app {index}: {error}"))?;
        if quiet && index == 2 {
            continue;
        }
        compare(&mut whole, &mut app.book).map_err(|error| format!("app {index}: {error}"))?;
        let differ = other_results(&whole, &app.book);
        if !differ.is_empty() {
            return Err(format!("app {index}: {differ:#?}"));
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(cases(60))]

    /// Whatever people do at the same time, all have the same in the end.
    #[test]
    fn everybody_comes_to_the_same(
        reports: bool,
        quiet: bool,
        first in edits(4),
        events in events(std::env::var("EVENTS").map_or(24, |n| n.parse().unwrap())),
    ) {
        in_a_room(reports, quiet, &first, &events).map_err(TestCaseError::fail)?;
    }
}

/// Changes one of the values in a change: a number, a text, or how many there are of something.
fn spoil(value: &mut serde_json::Value, at: &mut u32, how: u32) -> bool {
    use serde_json::Value;
    let is_it = *at == 0;
    *at = at.wrapping_sub(1);
    match value {
        Value::Number(number) if is_it => {
            let now = number.as_u64().unwrap_or(0);
            let numbers = [
                0,
                1,
                now + 1,
                now.saturating_sub(1),
                70_000,
                u64::from(u32::MAX),
            ];
            *value = numbers[how as usize % numbers.len()].into();
        }
        Value::String(text) if is_it => {
            let texts = [
                "",
                "Payments",
                "A1:XFD1048576",
                "Z99",
                "=A1",
                "\u{100000}",
                "\u{100009}",
            ];
            *text = texts[how as usize % texts.len()].into();
        }
        Value::Array(all) if is_it && !all.is_empty() => {
            let one = all[how as usize / 2 % all.len()].clone();
            match how % 2 {
                0 => all.push(one),
                _ => _ = all.remove(how as usize / 2 % all.len()),
            }
        }
        Value::Array(all) => return all.iter_mut().any(|value| spoil(value, at, how)),
        Value::Object(all) => return all.values_mut().any(|value| spoil(value, at, how)),
        _ => return is_it,
    }
    true
}

proptest! {
    #![proptest_config(cases(60))]

    /// Whatever comes over the wire, a server says no or goes on.
    #[test]
    fn a_wrong_change_does_no_harm(
        reports: bool,
        step in edits(5),
        other in edits(3),
        wrong in proptest::collection::vec((0u32..60, 0u32..50), 1..4),
    ) {
        let mut book = start(false, reports);
        let from = book.now();
        together(&mut book, "a", &step);
        let mut wire = serde_json::to_value(book.difference(&from)).unwrap();
        book.go_back_to(&from);
        // As the one of a server.
        book.set_calculates(false);
        for (at, how) in wrong {
            spoil(&mut wire, &mut { at }, how);
        }
        let Ok(change) = serde_json::from_value::<BookChange>(wire) else {
            return Ok(());
        };
        for is_moved in [false, true] {
            book.go_back_to(&from);
            let change = match is_moved {
                true => {
                    together(&mut book, "b", &other);
                    book.rebase(&from, &change, &book.now())
                }
                false => change.clone(),
            };
            let before = book.check();
            if book.receive(&change).is_err() {
                prop_assert_eq!(book.check(), before);
            }
            let _ = book.files();
        }
    }
}

const PLAN: &str = "\
::: grid Plan {rows=3 columns=3}
| 1 | 10 | =A1+B1
| 2 | 20 | =A2*B2
| 3 | 30 | =SUM(B1:B3)
:::

::: table Deals
Client
Amount {number}
Twice = Amount*2

| Alder | 5
| Birch | 3
| Cedar | 9
:::

::: text Words
Some words here.
:::
";

type Act = fn(&mut Book) -> crate::Result<()>;

fn plan(book: &Book) -> Id {
    book.doc().sections().next().unwrap().id
}

fn deals(book: &Book) -> Id {
    book.doc().named("Deals").unwrap().id
}

fn put(book: &mut Book, id: Id, cell: &str, text: &str) -> crate::Result<()> {
    let cell = Cells::parse(cell).unwrap();
    book.set_input(id, cell.row, cell.column, Input::parse(text))
}

fn say(book: &mut Book, words: &str) -> crate::Result<()> {
    let id = book.doc().named("Words").unwrap().id;
    book.write_words(id, words.into())
}

fn title(book: &mut Book, words: &str) {
    let id = book.doc().named("Introduction").unwrap().id;
    book.write_words(id, words.into()).unwrap();
}

fn bold(book: &mut Book, cells: &str) -> crate::Result<()> {
    let mut look = sheet_format::Look::default();
    look.set(sheet_format::Attribute::Bold, "yes");
    let cells = sheet_format::Area::parse(cells).unwrap();
    book.set_look(plan(book), cells, &look)
}

fn says(wrong: &mut Vec<String>, what: &str, text: &str, (there, not): (&[&str], &[&str])) {
    let missing = there.iter().filter(|line| !text.contains(**line));
    let extra = not.iter().filter(|line| text.contains(**line));
    let lines: Vec<&&str> = missing.chain(extra).collect();
    if !lines.is_empty() {
        wrong.push(format!("{what}: {lines:?} in\n{text}"));
    }
}

/// Two people do something at the same time, and the first one comes first. Some of the lines
/// that there are then, and some that there are not.
#[test]
fn what_people_do_at_the_same_time_keeps_its_sense() {
    let cases: &[(&str, Act, Act, &[&str], &[&str])] = &[
        (
            "typing below a new row",
            |book| book.insert_rows(plan(book), 1, 1),
            |book| put(book, plan(book), "B2", "25"),
            &["| 2 | 25 | =A3*B3"],
            &[],
        ),
        (
            "a formula that reads a row which somebody deletes",
            |book| book.delete_rows(plan(book), 2, 1),
            |book| put(book, plan(book), "A1", "=B2+B3"),
            &["| =#REF!+B2 | 10 | =A1+B1"],
            &[],
        ),
        (
            "a range from which somebody deletes a row",
            |book| book.delete_rows(plan(book), 2, 1),
            |book| put(book, plan(book), "A1", "=SUM(B1:B3)"),
            &["| =SUM(B1:B2) | 10 | =A1+B1"],
            &[],
        ),
        (
            "typing in a row that somebody deletes",
            |book| book.delete_rows(plan(book), 2, 1),
            |book| put(book, plan(book), "B2", "lost"),
            &["| 3 | 30 | =SUM(B1:B2)"],
            &["lost"],
        ),
        (
            "deleting a row in which somebody types",
            |book| put(book, plan(book), "B2", "lost"),
            |book| book.delete_rows(plan(book), 2, 1),
            &["| 3 | 30 | =SUM(B1:B2)"],
            &["lost"],
        ),
        (
            "a formula with the old name of a section",
            |book| book.rename_section(deals(book), "Sales"),
            |book| put(book, plan(book), "A1", "=SUM(Deals[Amount])"),
            &["| =SUM(Sales[Amount]) | 10 | =A1+B1"],
            &["Deals"],
        ),
        (
            "a formula with the old name of a column",
            |book| book.rename_column(deals(book), 2, "Price"),
            |book| put(book, plan(book), "A1", "=SUM(Deals[Amount])"),
            &["| =SUM(Deals[Price]) | 10 | =A1+B1", "Twice = Price*2"],
            &["Amount"],
        ),
        (
            "typing in a record that a sort moves",
            |book| {
                let cells = Cells::parse("A2:C4").unwrap();
                book.sort(deals(book), cells, &[(2, false)])
            },
            |book| put(book, deals(book), "B3", "4"),
            &["| Birch | 4\n| Alder | 5\n| Cedar | 9"],
            &[],
        ),
        (
            "two columns with the same name",
            |book| book.add_column(deals(book), 3, Some("Due")),
            |book| book.add_column(deals(book), 3, Some("Due")),
            &["Amount {number}\nDue\nDue 2\nTwice"],
            &[],
        ),
        (
            "a value and a look of one cell",
            |book| bold(book, "B2"),
            |book| put(book, plan(book), "B2", "25"),
            &["| 2 | **25** | =A2*B2"],
            &[],
        ),
        (
            "two values for one cell",
            |book| put(book, plan(book), "B2", "first"),
            |book| put(book, plan(book), "B2", "second"),
            &["| 2 | second | =A2*B2"],
            &["first"],
        ),
        (
            "rows at the same place",
            |book| {
                book.insert_rows(plan(book), 2, 1)?;
                put(book, plan(book), "A2", "first")
            },
            |book| {
                book.insert_rows(plan(book), 2, 1)?;
                put(book, plan(book), "A2", "second")
            },
            &["| first\n| second\n| 2 | 20 | =A4*B4"],
            &[],
        ),
        (
            "a section that somebody deletes",
            |book| book.delete_section(deals(book)),
            |book| put(book, deals(book), "B2", "77"),
            &["Some words here."],
            &["77", "Deals"],
        ),
        (
            "two words in one text",
            |book| say(book, "Some good words here."),
            |book| say(book, "Some words here and there."),
            &["Some good words here and there."],
            &[],
        ),
        (
            "a name that two give",
            |book| book.set_name(plan(book), "Rate", "A1"),
            |book| {
                book.set_name(plan(book), "Rate", "B1")?;
                put(book, plan(book), "A3", "=Rate")
            },
            &["Rate = A1", "Rate_2 = B1", "| =Rate_2 | 30"],
            &[],
        ),
    ];
    let mut wrong = Vec::new();
    for (what, first, second, there, not_there) in cases {
        let start = Book::open(&[tab(PLAN)]).files().unwrap();
        let mut both = Book::open(&start);
        let from = both.now();
        both.change("First", first).unwrap();
        let first = both.difference(&from);
        both.go_back_to(&from);
        both.change("Second", second).unwrap();
        let second = both.difference(&from);
        both.go_back_to(&from);
        both.receive(&first).unwrap();
        let onto = both.now();
        let second = both.rebase(&from, &second, &onto);
        both.receive(&second).unwrap();
        let text = both.text(0).unwrap();
        says(&mut wrong, what, &text, (there, not_there));
    }
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
}

/// A cell has only the number of its formula. After going back, a new formula gets the number that
/// another one had, and the results can be the same too.
#[test]
fn another_formula_with_the_same_number_is_told() {
    let mut book = Book::open(&[tab(PLAN)]);
    let id = plan(&book);
    let from = book.now();
    let read = |formula: &'static str| {
        move |book: &mut Book| book.set_input(id, 1, 3, Input::parse(formula))
    };
    book.change("One", read("=A1*7")).unwrap();
    let shown = book.now();
    let mut theirs = Book::open(&book.files().unwrap());
    book.go_back_to(&from);
    book.change("Other", read("=A1+6")).unwrap();
    let change = book.difference(&shown);
    theirs.receive(&through_the_wire(&change)).unwrap();
    compare(&mut book, &mut theirs).unwrap();
}

/// Somebody deletes the rows where another one puts a what-if table.
#[test]
fn a_grid_grows_for_what_is_put_where_rows_were() {
    let rate = "::: grid Rate {rows=1 columns=2}\n| 1 | =A1*2\n:::\n\n";
    let more = "::: grid More {rows=5 columns=3}\n| 1\n|\n|\n|\n| | | 7\n:::\n";
    let mut book = Book::open(&[tab(&format!("{rate}{more}"))]);
    let more = book.doc().named("More").unwrap().id;
    let from = book.now();
    let vary = Cells::parse("B4:C5").unwrap();
    book.change("What if", |book| {
        book.set_vary(more, vary, Some("Rate!A1"), None)
    })
    .unwrap();
    let change = book.difference(&from);
    book.go_back_to(&from);
    book.change("Rows", |book| book.delete_rows(more, 5, 1))
        .unwrap();
    let change = book.rebase(&from, &change, &book.now());
    book.receive(&change).unwrap();
    let mut again = Book::open(&book.files().unwrap());
    compare(&mut book, &mut again).unwrap();
}

/// Who does not calculate has no results, and yet the same size.
#[test]
fn results_do_not_hold_a_grid_open() {
    let mut book = Book::open(&[tab(
        "::: grid Plan {rows=2 columns=3}\n| 1\n| 2 | =A1:A2*2\n:::\n",
    )]);
    let mut quiet = Book::open(&book.files().unwrap());
    quiet.set_calculates(false);
    let id = plan(&book);
    let (sum, from) = (book.check(), book.now());
    book.change("Type", |book| book.set_input(id, 3, 1, Input::parse("3")))
        .unwrap();
    let after = book.now();
    quiet.receive(&book.difference(&from)).unwrap();
    let undo = book.reversal(&from, &after);
    book.receive(&undo).unwrap();
    quiet.receive(&undo).unwrap();
    assert_eq!([book.check(), quiet.check()], [sum; 2]);
}

/// What held the last column of a grid open is gone. When all comes again as a file, the column
/// stays, since the file has it.
#[test]
fn a_file_that_comes_again_keeps_the_size_of_its_grids() {
    let mut book = Book::open(&[tab(
        "::: grid Plan {rows=3 columns=2}\n| 1 | 2\n|\n| 3\n:::\n",
    )]);
    let id = plan(&book);
    let from = book.now();
    let input = Input::parse("12");
    book.change("Type", |book| book.set_input(id, 3, 3, input))
        .unwrap();
    let change = book.difference(&from);
    book.go_back_to(&from);
    book.change("Rows", |book| book.delete_rows(id, 3, 1))
        .unwrap();
    let change = book.rebase(&from, &change, &book.now());
    book.receive(&change).unwrap();
    let sum = book.check();
    let files = book.files().unwrap();
    book.set_files("", files).unwrap();
    assert_eq!(book.check(), sum);
}

#[test]
fn two_tabs_at_once_have_names_and_files_of_their_own() {
    let mut book = Book::open(&[tab(PLAN)]);
    let from = book.now();
    let add = |book: &mut Book| book.add_tab(1, Some("Costs")).map(|_| ());
    book.change("First", add).unwrap();
    let first = book.difference(&from);
    book.go_back_to(&from);
    book.change("Second", add).unwrap();
    let second = book.difference(&from);
    book.go_back_to(&from);
    book.receive(&first).unwrap();
    let second = book.rebase(&from, &second, &book.now());
    book.receive(&second).unwrap();
    let files = book.files().unwrap();
    let mut names: Vec<(String, String)> = files
        .iter()
        .map(|file| (file.name.to_lowercase(), file.file.to_lowercase()))
        .collect();
    assert_eq!(names.len(), 3);
    names.sort();
    assert!(
        names
            .windows(2)
            .all(|two| two[0].0 != two[1].0 && two[0].1 != two[1].1),
        "{names:?}"
    );
}

/// A formula that reads a grid was typed while there was none. It gives all its values once
/// there is, as after opening the file.
#[test]
fn a_formula_waits_for_the_grid_that_it_reads() {
    let mut book = Book::open(&[tab(&format!("{PLAN}\n::: grid Other\n| 5\n| 6\n:::\n"))]);
    let id = plan(&book);
    let other = book.doc().named("Other").unwrap().id;
    let before = book.now();
    book.change("Delete", |book| book.delete_section(other))
        .unwrap();
    let after = book.now();
    let input = Input::parse("=Other!A1:A2*2");
    book.change("Type", |book| book.set_input(id, 1, 5, input))
        .unwrap();
    let undo = book.reversal(&before, &after);
    book.receive(&undo).unwrap();
    let again = Book::open(&book.files().unwrap());
    assert!(other_results(&book, &again).is_empty());
}

/// What took the place of a report has its number. The report comes back beside it.
#[test]
fn a_report_comes_back_beside_the_one_in_its_place() {
    let report = |what: &str| format!("{PLAN}\n::: report Note\n{what}\n:::\n");
    let mut book = Book::open(&[tab(&report("? Who owes?\n---\nAlder"))]);
    let before = book.now();
    book.set_tab_text(0, &report("select Client from Deals"))
        .unwrap();
    let after = book.now();
    let note = book.doc().named("Note").unwrap().id;
    book.change("Width", |book| book.set_width(note, 1, 1, Some(77.0)))
        .unwrap();
    let mut theirs = Book::open(&book.files().unwrap());
    let undo = book.reversal(&before, &after);
    book.receive(&undo).unwrap();
    theirs.receive(&through_the_wire(&undo)).unwrap();
    assert!(book.doc().named("Note 2").is_some());
    compare(&mut book, &mut theirs).unwrap();
}

/// Terms is written anew while somebody gives another sheet the same name of a cell. What
/// used the name of Terms goes on with it.
#[test]
fn a_name_that_comes_again_keeps_what_uses_it() {
    let text = |rate: &str| {
        let terms =
            format!("::: grid Terms {{rows=1 columns=2}}\nname Rate = B1\n\n| | {rate}\n:::\n");
        let other = "::: grid Other {rows=1 columns=2}\n| | 7\n:::\n";
        format!("{terms}\n{other}\n::: grid Uses\n| =Rate*2\n:::\n")
    };
    let mut book = Book::open(&[tab(&text("3"))]);
    let before = book.now();
    book.set_tab_text(0, &text("4")).unwrap();
    let change = book.difference(&before);
    book.go_back_to(&before);
    let other = book.doc().named("Other").unwrap().id;
    book.change("Name", |book| book.set_name(other, "Rate", "B1"))
        .unwrap();
    let change = book.rebase(&before, &change, &book.now());
    book.receive(&through_the_wire(&change)).unwrap();
    let uses = book.doc().named("Uses").unwrap().id;
    assert_eq!(book.shown_text(uses, 1, 1), "8");
    let opened = again(&mut book);
    same_sum(&book, &opened).unwrap();
}

/// A what-if table is not in the file while the cell that it tries values in is not there, so
/// a change does not tell of it either.
#[test]
fn a_what_if_table_without_its_cell_is_not_told() {
    let other = "::: grid Other {rows=1 columns=1}\n| 5\n:::\n";
    let mut book = Book::open(&[tab(&format!("{PLAN}\n{other}"))]);
    let mut theirs = Book::open(&book.files().unwrap());
    let id = plan(&book);
    let cells = Cells::parse("F3:H4").unwrap();
    let before = book.now();
    book.change("Vary", |book| {
        book.set_vary(id, cells, Some("Other!A1"), None)?;
        let text = book.text(0)?;
        book.set_tab_text(0, &text.replace("grid Other", "grid New"))
    })
    .unwrap();
    let change = book.difference(&before);
    theirs.receive(&through_the_wire(&change)).unwrap();
    compare(&mut book, &mut theirs).unwrap();
}

/// The rows and columns that stay in view can be more than there are, also after undoing.
#[test]
fn what_stays_in_view_does_not_hold_a_grid_open() {
    let text = "::: grid Plan {rows=2 columns=2 freeze=B3}\n| 1 | 2\n:::\n";
    let mut book = Book::open(&[tab(text)]);
    let id = plan(&book);
    let before = book.now();
    book.change("Type", |book| book.set_input(id, 3, 1, Input::parse("9")))
        .unwrap();
    let after = book.now();
    let undo = book.reversal(&before, &after);
    book.receive(&undo).unwrap();
    assert_eq!(book.text(0).unwrap(), text);
}

/// One formula for many cells, about a column that is not there yet. Each cell has it for itself.
#[test]
fn a_formula_for_many_cells_waits_for_what_it_reads() {
    let fill = |text: &str| text.replace("| 1 | 10", "E1:E3 = SUM(Deals[Later],A1)\n\n| 1 | 10");
    let start = PLAN.replace("columns=3", "columns=5");
    let book = Book::open(&[tab(&fill(&start))]);
    assert_eq!(
        book.input(plan(&book), 3, 5).write(),
        "=SUM(Deals[Later],A3)"
    );

    // Who has no results does not know the columns that a report makes of them.
    let mut mine = self::start(false, true);
    let mut quiet = Book::open(&mine.files().unwrap());
    quiet.set_calculates(false);
    let before = mine.now();
    let payments = mine.doc().named("Payments").unwrap().id;
    mine.change("Type", |book| {
        book.set_input(payments, 2, 2, Input::parse("Cedar"))
    })
    .unwrap();
    let id = mine.doc().named("Sellers").unwrap().id;
    mine.change("Fill", |book| {
        book.set_input(id, 1, 6, Input::parse("=SUM('By status'[Cedar],A1)"))?;
        book.fill(
            id,
            Cells::cell(1, 6),
            Cells::parse("F1:F4").unwrap(),
            crate::Filling::Usual,
        )
    })
    .unwrap();
    let change = mine.difference(&before);
    quiet.receive(&through_the_wire(&change)).unwrap();
    let id = quiet.doc().named("Sellers").unwrap().id;
    let last = quiet.input(id, 4, 6).write();
    assert_eq!(last, "=SUM('By status'[Cedar],A4)");
    same_sum(&mine, &quiet).unwrap();
}

/// The same words were typed in two cells before they could be read. Each says what it said, and
/// the second one is no copy of the first one, whose references would move.
#[test]
fn what_could_not_be_read_stays_as_it_was_typed() {
    let mut book = Book::open(&[tab(PLAN)]);
    let id = plan(&book);
    let text = "=SUM(Deals[Later],B1:B2)";
    for column in [5, 6] {
        let input = Input::parse(text);
        book.change("Type", |book| book.set_input(id, 1, column, input))
            .unwrap();
    }
    let now = book.text(0).unwrap();
    book.set_tab_text(
        0,
        &now.replace("Amount {number}\n", "Amount {number}\nLater\n"),
    )
    .unwrap();
    assert!(book.doc().named("Deals").unwrap().columns()[2].name == "Later");
    for column in [5, 6] {
        assert_eq!(book.input(id, 1, column).write(), text);
    }
}

/// One makes a column text while another types a number in it. It is text for everybody, also for
/// who reads the file later.
#[test]
fn a_number_typed_in_a_column_that_becomes_text_is_text() {
    let open = || Book::open(&[tab(PLAN)]);
    let (mut one, mut other) = (open(), open());
    let (before, id) = (one.now(), deals(&one));
    let column = 2;
    assert!(matches!(one.value(id, 2, column), Input::Number(..)));
    one.change("Look", |book| {
        book.replace_column_look(id, column, sheet_format::Look::default())
    })
    .unwrap();
    let look = one.difference(&before);
    let (before, id) = (other.now(), deals(&other));
    other
        .change("Type", |book| {
            book.set_input(id, 2, column, Input::parse("77"))
        })
        .unwrap();
    let typed = other.difference(&before);
    for (first, second) in [(&look, &typed), (&typed, &look)] {
        let mut book = open();
        let base = book.now();
        book.receive(&through_the_wire(first)).unwrap();
        let now = book.now();
        let second = book.rebase(&base, &through_the_wire(second), &now);
        book.receive(&second).unwrap();
        assert_eq!(
            book.value(deals(&book), 2, column),
            Input::Text("77".into())
        );
        let read = Book::open(&book.files().unwrap());
        same_sum(&book, &read).unwrap();
    }
}

/// A copy of a sheet uses the name of a cell in another one, and the text of that one and of the
/// first sheet are written anew.
#[test]
fn a_copy_follows_a_name_that_is_written_anew() {
    let terms = "::: grid Terms {rows=1 columns=2}\nname Rate = B1\n\n| | 3\n:::\n";
    let plan = |name: &str| {
        format!(
            "::: grid {name} {{rows=1 columns=2}}\nB {{bold}} when B1>Rate\n\n| {name}!A1 | 5\n:::\n"
        )
    };
    let text = format!("{terms}\n{}\n{}", plan("Plan"), plan("Copy of Plan"));
    let mut book = Book::open(&[tab(&text)]);
    let new = text.replacen("| 3", "| 4", 1).replacen("| 5", "| 6", 1);
    book.set_tab_text(0, &new).unwrap();
    book.write_anew();
    assert!(!book.text(0).unwrap().contains("_n"));
    let opened = again(&mut book);
    same_sum(&book, &opened).unwrap();
}

#[test]
fn undoing_leaves_what_others_did() {
    let cases: &[(&str, Act, Act, &[&str], &[&str])] = &[
        (
            "a value in another cell",
            |book| put(book, plan(book), "B1", "mine"),
            |book| put(book, plan(book), "B2", "theirs"),
            &["| 1 | 10 |", "| 2 | theirs |"],
            &["mine"],
        ),
        (
            "a value over mine",
            |book| put(book, plan(book), "B1", "mine"),
            |book| put(book, plan(book), "B1", "theirs"),
            &["| 1 | theirs |"],
            &["mine"],
        ),
        (
            "a look on my value",
            |book| put(book, plan(book), "B1", "mine"),
            |book| bold(book, "B1"),
            &["| 1 | **10** |"],
            &["mine"],
        ),
        (
            "a row above my value",
            |book| put(book, plan(book), "B1", "mine"),
            |book| book.insert_rows(plan(book), 1, 1),
            &["| 1 | 10 | =A2+B2"],
            &["mine"],
        ),
        (
            "something in my row",
            |book| book.insert_rows(plan(book), 2, 2),
            |book| put(book, plan(book), "B2", "theirs"),
            &["| 1 | 10 | =A1+B1\n| | theirs\n| 2 | 20 | =A3*B3"],
            &[],
        ),
        (
            "a row that I deleted",
            |book| book.delete_rows(plan(book), 2, 1),
            |book| put(book, plan(book), "B1", "theirs"),
            &["| 1 | theirs | =A1+B1\n| 2 | 20 | =A2*B2\n| 3 | 30 | =SUM(B1:B3)"],
            &[],
        ),
        (
            "a formula with my new name",
            |book| book.rename_section(deals(book), "Sales"),
            |book| put(book, plan(book), "A1", "=SUM(Sales[Amount])"),
            &["| =SUM(Deals[Amount]) |", "table Deals"],
            &["Sales"],
        ),
        (
            "something in my section",
            |book| {
                let text = "::: grid New {rows=2 columns=2}\n:::\n";
                let tab = sheet_format::Tab::parse(text);
                let sheet_format::Part::Section(new, _) = tab.parts.into_iter().next().unwrap()
                else {
                    panic!("a section");
                };
                book.add_section(0, 1, *new).map(|_| ())
            },
            |book| {
                let id = book.doc().named("New").unwrap().id;
                put(book, id, "A1", "theirs")
            },
            &["grid New", "| theirs"],
            &[],
        ),
    ];
    let mut wrong = Vec::new();
    for (what, mine, theirs, there, not_there) in cases {
        let mut book = Book::open(&[tab(PLAN)]);
        let before = book.now();
        book.change("Mine", mine).unwrap();
        let after = book.now();
        book.change("Theirs", theirs).unwrap();
        let undo = book.reversal(&before, &after);
        book.receive(&undo).unwrap();
        let text = book.text(0).unwrap();
        says(&mut wrong, what, &text, (there, not_there));
    }
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
}

/// Each undo takes back one step of one's own, in whatever order things came.
#[test]
fn the_history_is_of_ones_own_steps() {
    let mut mine = Book::open(&[tab("::: grid A\n| 1 | 2 | 3\n:::\n")]);
    let mut theirs = Book::open(&mine.files().unwrap());
    let id = mine.doc().sections().next().unwrap().id;
    let put = |book: &mut Book, column: u32, text: &str| {
        let before = book.now();
        let input = Input::parse(text);
        book.change("Type", |book| book.set_input(id, 1, column, input))
            .unwrap();
        through_the_wire(&book.difference(&before))
    };
    let row = |book: &mut Book| book.text(0).unwrap().lines().nth(1).unwrap().to_owned();
    put(&mut mine, 1, "one");
    put(&mut mine, 1, "uno");
    let before = theirs.now();
    theirs.receive_files(mine.files().unwrap()).unwrap();
    assert!(!theirs.is_at(&before) && theirs.steps() == (None, None));
    let change = put(&mut theirs, 2, "two");
    mine.receive(&change).unwrap();
    put(&mut mine, 3, "three");
    assert_eq!(row(&mut mine), "| uno | two | three");
    let mut seen = Vec::new();
    while mine.undo().is_some() {
        seen.push(row(&mut mine));
    }
    let back = ["| uno | two | 3", "| one | two | 3", "| 1 | two | 3"];
    assert_eq!(seen, back);
    // Again, after others did something once more.
    theirs.receive_files(mine.files().unwrap()).unwrap();
    let change = put(&mut theirs, 2, "dos");
    mine.receive(&change).unwrap();
    seen.clear();
    while mine.redo().is_some() {
        seen.push(row(&mut mine));
    }
    let again = ["| one | dos | 3", "| uno | dos | 3", "| uno | dos | three"];
    assert_eq!(seen, again);
    // What others wrote over it since stays.
    theirs.receive_files(mine.files().unwrap()).unwrap();
    let change = put(&mut theirs, 3, "tres");
    mine.receive(&change).unwrap();
    mine.undo().unwrap();
    assert_eq!(row(&mut mine), "| uno | dos | tres");
    mine.undo().unwrap();
    assert_eq!(row(&mut mine), "| one | dos | tres");
}

#[test]
fn everybody_sees_the_same_time_and_chance() {
    let one = "::: grid A {rows=3 columns=2}\n| =RAND() | =NOW()\n| =RAND()+RAND()*A1 | =TODAY()\n\
               | =RANDBETWEEN(1,1000000) | =B!A1\n:::\n";
    let other = "::: grid B {rows=1 columns=1}\n| =RAND()+A!A2\n:::\n";
    let texts = [format!("{one}\n{other}"), format!("{other}\n{one}")];
    let mut moment = Moment {
        seconds: 1_800_000_000,
        zone: "Asia/Tokyo".into(),
        seed: 7,
    };
    let mut books = texts.map(|text| Book::open(&[tab(&text)]));
    let cells = ["A!A1", "A!A2", "A!A3", "A!B1", "A!B2", "A!B3"];
    let mut seen = Vec::new();
    for seed in [7, 8] {
        moment.seed = seed;
        let shown = books.each_mut().map(|book| {
            book.set_moment(Some(moment.clone())).unwrap();
            cells.map(|cell| value(book, cell))
        });
        assert_eq!(shown[0], shown[1]);
        seen.push(shown[0].clone());
    }
    assert_ne!(seen[0][0], seen[1][0]);
    assert_eq!(seen[0][3], seen[1][3]);
    // The day has begun in Tokyo.
    assert_eq!(seen[0][4], "46402");
    moment.zone = "Nowhere".into();
    assert!(books[0].set_moment(Some(moment)).is_err());
}

#[test]
fn what_is_watched_or_selected_is_found_in_another_state() {
    let mut book = Book::open(&[tab(PLAN)]);
    let before = book.now();
    let kept = book.watch("Plan!B3");
    let left = book.watch("Plan!A1");
    let from = book.now();
    book.change("Rows", |book| {
        book.insert_rows(plan(book), 2, 1)?;
        book.rename_section(deals(book), "Sales")
    })
    .unwrap();
    book.unwatch(left);
    let new = book.watch("Plan!B4");
    let sales = book.watch("Sales!Amount");
    let onto = book.now();
    let cells = |text: &str| Cells::parse(text).unwrap();
    let moved = |section: &str, at: &str| book.moved_cells(&from, section, cells(at), &onto);
    assert_eq!(
        moved("Plan", "B1:B3"),
        Some(("Plan".into(), cells("B1:B4")))
    );
    assert_eq!(moved("Plan", "A2"), Some(("Plan".into(), cells("A3"))));
    assert_eq!(moved("Deals", "B2"), Some(("Sales".into(), cells("B2"))));
    assert_eq!(moved("Nothing", "B2"), None);
    let places = |book: &Book| [kept, left, new, sales].map(|key| book.watched(key));
    let here = places(&book);
    assert_eq!(here[0].as_deref(), Some("Plan!B4"));
    for state in [&from, &before] {
        book.go_back_to(state);
        let there = places(&book);
        assert_eq!(there[0].as_deref(), Some("Plan!B3"));
        assert_eq!(there[1], None);
        assert_eq!(there[2].as_deref(), Some("Plan!B3"));
        book.go_back_to(&onto);
        assert_eq!(places(&book), here);
    }
}

#[test]
fn a_change_that_only_comments_is_known() {
    let mut book = Book::open(&[tab(PLAN)]);
    let before = book.now();
    let comment = Comment {
        id: "one".into(),
        author: "A".into(),
        created: "2026-12-25T10:00:00Z".into(),
        text: "Why?".into(),
    };
    let about = About::Cells(plan(&book), Cells::cell(1, 1));
    book.change("Comment", |book| book.add_thread(about, comment))
        .unwrap();
    assert!(book.difference(&before).is_comments());
    book.change("Type", |book| put(book, plan(book), "A1", "5"))
        .unwrap();
    let both = book.difference(&before);
    assert!(!both.is_comments() && both.only_comments().is_comments());
    assert!(!BookChange::default().is_comments());
}

/// How long it takes: `cargo test --release -p sheet-core how_long -- --ignored --nocapture`.
#[test]
#[ignore = "it measures"]
fn how_long_it_takes() {
    let time = |what: &str, act: &mut dyn FnMut()| {
        let start = std::time::Instant::now();
        act();
        println!("  {what}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
    };
    for rows in [1_000, 10_000, 50_000] {
        let mut text = format!("::: grid Plan {{rows={rows} columns=10}}\n");
        for row in 1..=rows {
            for column in 0..9 {
                text += &format!("| {} ", (row * 7 + column * 13) % 9973);
            }
            text += &format!("| =SUM(A{row}:I{row})\n");
        }
        text += ":::\n";
        let mut mine = Book::open(&[tab(&text)]);
        let mut theirs = Book::open(&[tab(&text)]);
        println!("{} cells", rows * 10);
        let mut lines = String::from("::: grid Pasted {rows=5000 columns=10}\n");
        for row in 1..=5000 {
            for column in 0..10 {
                lines += &format!("| {} ", (row * 31 + column * 17) % 99991);
            }
            lines += "\n";
        }
        lines += ":::\n";
        let from = Book::open(&[tab(&lines)]);
        let pasted = from.copy(plan(&from), Cells::parse("A1:J5000").unwrap());
        let pasted = pasted.unwrap();
        for what in ["typing a cell", "a new row", "50,000 cells pasted"] {
            println!(" {what}");
            let before = mine.now();
            let mut change = BookChange::default();
            time("done", &mut || {
                mine.change("Do", |book| match what {
                    "typing a cell" => put(book, plan(book), "B500", "12"),
                    "a new row" => book.insert_rows(plan(book), 500, 1),
                    _ => book
                        .paste(plan(book), Cells::cell(1, 12), &pasted, Paste::default())
                        .map(|_| ()),
                })
                .unwrap();
            });
            time("difference", &mut || change = mine.difference(&before));
            time("at once", &mut || mine.at_once(&before, &change).unwrap());
            let wire = serde_json::to_vec(&change).unwrap();
            println!("  {} bytes", wire.len());
            let from = theirs.now();
            time("receive", &mut || theirs.receive(&change).unwrap());
            let mut quiet = Book::open(&[tab(&text)]);
            quiet.set_calculates(false);
            time("receive without results", &mut || {
                _ = quiet.receive(&change)
            });
            let onto = theirs.now();
            let one = BookChange {
                sections: vec![SectionChange {
                    name: "Plan".into(),
                    cells: vec![(Cells::cell(700, 2), vec![Content::Empty(())])],
                    ..Default::default()
                }],
                ..Default::default()
            };
            time("rebase of a cell over it", &mut || {
                _ = theirs.rebase(&from, &one, &onto)
            });
            time("check", &mut || _ = theirs.check());
            time("files", &mut || _ = theirs.files().unwrap());
            if what == "50,000 cells pasted" {
                let mut row = BookChange::default();
                theirs.go_back_to(&from);
                theirs
                    .change("Row", |book| book.insert_rows(plan(book), 500, 1))
                    .unwrap();
                time("difference of a new row", &mut || {
                    row = theirs.difference(&from)
                });
                let onto = theirs.now();
                time("rebase of these over a new row", &mut || {
                    row = theirs.rebase(&from, &change, &onto)
                });
                theirs.receive(&row).unwrap();
            }
        }
    }
}

#[test]
fn the_last_tab_goes() {
    let text = "::: grid Terms {rows=2 columns=2}\n| Price | 12\n| Twice | =B1*2\n:::\n";
    let file = sheet_format::TabFile {
        id: "one".into(),
        file: "Price.fsheet".into(),
        name: "Price".into(),
        text: text.into(),
        ..Default::default()
    };
    let mut book = Book::open(&[file]);
    let before = book.now();
    book.receive_files(Vec::new()).unwrap();
    assert!(book.doc().tabs.is_empty());
    let change = book.difference(&before);
    book.go_back_to(&before);
    book.receive(&change).unwrap();
    assert!(book.doc().tabs.is_empty());
}

/// What two files with the same beginning say together, and what had to be chosen.
fn brought_together(
    base: &[TabFile],
    mine: &[TabFile],
    theirs: &[TabFile],
    side: Option<Kept>,
) -> (Vec<TabFile>, Vec<String>) {
    chosen(base, mine, theirs, false, &mut |clash| {
        side.unwrap_or_else(|| clash.usual())
    })
}

/// The files that come out, and what was asked.
fn chosen(
    base: &[TabFile],
    mine: &[TabFile],
    theirs: &[TabFile],
    is_review: bool,
    choose: &mut dyn FnMut(&Clash) -> Kept,
) -> (Vec<TabFile>, Vec<String>) {
    let mut book = Book::open(&common(base, mine, theirs));
    let start = book.now();
    let mut state = |files: &[TabFile]| {
        book.go_back_to(&start);
        book.follow_files(files.to_vec()).unwrap();
        let there = book.files().unwrap();
        for (file, there) in files.iter().zip(&there) {
            let diff = similar::TextDiff::from_lines(&file.text, &there.text);
            assert!(file.text == there.text, "followed\n{}", diff.unified_diff());
        }
        book.now()
    };
    let (mine, theirs) = (state(mine), state(theirs));
    let mut asked = Vec::new();
    let mut ask = |clash: Clash| {
        let text = |text: &Option<String>| text.clone().unwrap_or_else(|| "-".into());
        let (base, mine, theirs) = (text(&clash.base), text(&clash.mine), text(&clash.theirs));
        asked.push(format!(
            "{} {}: {base} | {mine} | {theirs}",
            clash.what, clash.place
        ));
        choose(&clash)
    };
    book.bring_together(&start, &mine, &theirs, is_review, &mut ask)
        .unwrap();
    (book.files().unwrap(), asked)
}

fn texts(files: &[TabFile]) -> Vec<&str> {
    files.iter().map(|file| file.text.as_str()).collect()
}

#[test]
fn two_files_come_together() {
    /// What there is and what there is not, if nobody chooses and if theirs is chosen.
    type Says = (&'static [&'static str], &'static [&'static str]);
    let cases: &[(&str, Act, Act, &[&str], Says, Says)] = &[
        (
            "a row that came, and a formula",
            |book| {
                book.insert_rows(plan(book), 2, 1)?;
                put(book, plan(book), "A2", "new")
            },
            |book| put(book, plan(book), "C3", "=SUM(B1:B3)*2"),
            &[],
            (
                &["| 1 | 10 | =A1+B1\n| new\n| 2 | 20 | =A3*B3\n| 3 | 30 | =SUM(B1:B4)*2"],
                &[],
            ),
            (&["| new\n", "=SUM(B1:B4)*2"], &[]),
        ),
        (
            "one cell",
            |book| put(book, plan(book), "B2", "21"),
            |book| {
                book.insert_rows(plan(book), 1, 1)?;
                put(book, plan(book), "B3", "22")
            },
            &["cell Plan!B2: 20 | 21 | 22"],
            (&["| 2 | 21 | =A3*B3"], &["22"]),
            (&["| 2 | 22 | =A3*B3"], &["21"]),
        ),
        (
            "the same in one cell",
            |book| put(book, plan(book), "C2", "=A2+B2"),
            |book| {
                book.insert_rows(plan(book), 1, 1)?;
                put(book, plan(book), "C3", "=A3+B3")
            },
            &[],
            (&["C2:C3 = A2+B2"], &[]),
            (&["C2:C3 = A2+B2"], &[]),
        ),
        (
            "a cell that one emptied",
            |book| put(book, plan(book), "B2", ""),
            |book| put(book, plan(book), "B2", "22"),
            &["cell Plan!B2: 20 | - | 22"],
            (&["| 2 | 22 | =A2*B2"], &[]),
            (&["| 2 | 22 | =A2*B2"], &[]),
        ),
        (
            "a row that mine deleted",
            |book| book.delete_rows(plan(book), 1, 2),
            |book| put(book, plan(book), "B2", "22"),
            &["row Plan!2:2: 2 · 20 · 40 | - | 2 · 22 · 44"],
            (&["columns=3}\n| 2 | 22 | =A1*B1\n| 3"], &["=A1+B1"]),
            (&["columns=3}\n| 2 | 22 | =A1*B1\n| 3"], &["=A1+B1"]),
        ),
        (
            "a record of a table that theirs sorted",
            |book| put(book, deals(book), "B3", "4"),
            |book| {
                let cells = Cells::parse("A1:B4").unwrap();
                book.sort(deals(book), cells, &[(1, true)])
            },
            &[],
            (&["| Cedar | 9\n| Birch | 4\n| Alder | 5"], &["| Birch | 3"]),
            (&["| Cedar | 9\n| Birch | 4\n| Alder | 5"], &["| Birch | 3"]),
        ),
        (
            "a row that theirs moved",
            |book| put(book, plan(book), "A5", "=B1"),
            |book| book.move_rows(plan(book), 1, 1, 4).map(drop),
            &[],
            (
                &["| 3 | 30 | =SUM(B1:B5)\n|\n| =B5\n| 1 | 10 | =A5+B5"],
                &["#REF"],
            ),
            (
                &["| 3 | 30 | =SUM(B1:B5)\n|\n| =B5\n| 1 | 10 | =A5+B5"],
                &["#REF"],
            ),
        ),
        (
            "a record that theirs deleted",
            |book| put(book, deals(book), "B3", "4"),
            |book| book.delete_rows(deals(book), 3, 1),
            &["row Deals!3:3: Birch · 3 · 6 | Birch · 4 · 8 | -"],
            (&["| Alder | 5\n| Birch | 4\n| Cedar"], &[]),
            (&["| Alder | 5\n| Cedar"], &["Birch"]),
        ),
        (
            "a section that theirs deleted",
            |book| put(book, deals(book), "B3", "4"),
            |book| book.delete_section(deals(book)),
            &["section Deals: Deals | Deals | -"],
            (&["::: table Deals", "| Birch | 4", "Some words here."], &[]),
            (&["Some words here."], &["Deals"]),
        ),
        (
            "one look, and another one",
            |book| {
                look(book, "A1:B2", "color=red")?;
                bold(book, "C1")
            },
            |book| look(book, "B2:C3", "color=blue fill=gray"),
            &["look Plan!B2: - | color=#c62828 | color=#1d5fbf"],
            (
                &[
                    "B2:C3 {color=#1d5fbf fill=#6b7280}\nA1:B2 {color=#c62828}",
                    "**=A1+B1**",
                ],
                &[],
            ),
            (
                &["B2:C3 {color=#1d5fbf fill=#6b7280}\nA1:B1", "**=A1+B1**"],
                &[],
            ),
        ),
        (
            "other names for one section, and for one column",
            |book| {
                book.rename_section(deals(book), "Sales")?;
                let sales = book.doc().named("Sales").unwrap().id;
                book.rename_column(sales, 2, "Price")
            },
            |book| {
                book.rename_column(deals(book), 2, "Sum")?;
                book.rename_section(deals(book), "Bargains")
            },
            &[
                "section Deals: Deals | Sales | Bargains",
                "column Deals[Amount]: Amount | Price | Sum",
            ],
            (
                &["::: table Sales\nClient\nPrice {number}\nTwice = Price*2"],
                &[],
            ),
            (
                &["::: table Bargains\nClient\nSum {number}\nTwice = Sum*2"],
                &[],
            ),
        ),
        (
            "a column that names records, and another name for their table",
            |book| book.rename_section(plan(book), "Model"),
            |book| {
                let mut look = sheet_format::Look::default();
                look.set(sheet_format::Attribute::In, "Plan");
                book.set_column_look(deals(book), 1, &look)
            },
            &[],
            (&["Client {in=Model}"], &["Plan"]),
            (&["Client {in=Model}"], &["Plan"]),
        ),
        (
            "the formula of a column",
            |book| book.set_column_formula(deals(book), 3, Some("Amount*3")),
            |book| book.set_column_formula(deals(book), 3, Some("Amount*4")),
            &["formula Deals[Twice]: =Amount*2 | =Amount*3 | =Amount*4"],
            (&["Twice = Amount*3"], &[]),
            (&["Twice = Amount*4"], &[]),
        ),
        (
            "a name that both have, and one that one gives something else",
            |book| {
                book.set_name(plan(book), "Rate", "A1")?;
                put(book, plan(book), "B1", "=Rate")
            },
            |book| {
                book.set_name(plan(book), "Rate", "A1")?;
                put(book, plan(book), "B3", "=Rate")
            },
            &[],
            (&["Rate = A1", "| 1 | =Rate", "| 3 | =Rate"], &["Rate_2"]),
            (&["Rate = A1", "| 1 | =Rate", "| 3 | =Rate"], &["Rate_2"]),
        ),
        (
            "a section that one moved, with something else in it",
            |book| book.move_block(book.doc().place(deals(book)).unwrap(), (0, 0)),
            |book| put(book, deals(book), "B3", "4"),
            &[],
            (&["Birch | 4\n| Cedar | 9\n:::\n\n::: grid Plan"], &[]),
            (&["Birch | 4\n| Cedar | 9\n:::\n\n::: grid Plan"], &[]),
        ),
        (
            "the words around",
            |book| say(book, "Some lines here."),
            |book| say(book, "Some texts here, today."),
            &["words Words: Some words here. | Some lines here. | Some texts here, today."],
            (&["Some lines here, today."], &["texts"]),
            (&["Some texts here, today."], &["lines"]),
        ),
    ];
    let start = Book::open(&[tab(PLAN)]).files().unwrap();
    let after = |act: &Act| {
        let mut book = Book::open(&start);
        book.change("One", act).unwrap();
        book.files().unwrap()
    };
    let mut wrong = Vec::new();
    for (what, mine, theirs, asked, usual, other) in cases {
        let (mine, theirs) = (after(mine), after(theirs));
        for (side, says_so) in [(None, usual), (Some(Kept::Theirs), other)] {
            let (files, questions) = brought_together(&start, &mine, &theirs, side);
            says(&mut wrong, what, &files[0].text, *says_so);
            if questions != *asked {
                wrong.push(format!("{what} {side:?}: {questions:#?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn look(book: &mut Book, cells: &str, words: &str) -> crate::Result<()> {
    let mut look = sheet_format::Look::default();
    for word in words.split(' ') {
        let (name, value) = word.split_once('=').unwrap();
        look.set(sheet_format::Attribute::named(name).unwrap(), value);
    }
    let cells = sheet_format::Area::parse(cells).unwrap();
    book.set_look(plan(book), cells, &look)
}

proptest! {
    #![proptest_config(cases(60))]

    #[test]
    fn any_two_files_come_together(mine in edits(8), theirs in edits(8), side in 0_usize..3) {
        come_together(&mine, &theirs, side)?;
    }
}

/// What came out wrong once.
#[test]
fn these_two_files_come_together() {
    let cases: [(&[Edit], &[Edit]); 18] = [
        // A page that starts after the last row of the sheet.
        (
            &[(KINDS + 13, 0, 0, 0), (KINDS + 16, 42, 3, 0)],
            &[(30, 18, 17, 12)],
        ),
        // A question for a column of which theirs calculates the values.
        (&[(40, 5, 45, 7)], &[(27, 17, 0, 7)]),
        // A link of which mine deleted the first row.
        (&[(11, 31, 7, 0)], &[(23, 0, 0, 0), (46, 16, 38, 14)]),
        // A formula in a spelling of mine, of a report that mine took a column from.
        (&[(53, 8, 2, 0), (12, 44, 0, 8)], &[(32, 1, 0, 0)]),
        // Something typed in a column that the other one made calculated.
        (&[(71, 6, 2, 0)], &[(71, 30, 5, 12)]),
        (&[(71, 6, 40, 26)], &[(71, 6, 2, 34)]),
        (&[(71, 19, 5, 21)], &[(71, 1, 2, 21)]),
        (&[(71, 25, 2, 34)], &[(71, 13, 35, 2)]),
        // Something typed where the other one joined cells or laid a what-if table.
        (&[(72, 22, 46, 18)], &[(72, 22, 32, 37)]),
        (&[(72, 25, 30, 30)], &[(72, 46, 26, 10)]),
        (&[(72, 16, 42, 3)], &[(72, 34, 6, 3)]),
        (&[(72, 46, 26, 8)], &[(72, 7, 12, 4)]),
        (&[(72, 0, 2, 42)], &[(72, 9, 6, 34)]),
        // Both joined some of the same cells.
        (&[(72, 16, 30, 0)], &[(72, 28, 10, 4)]),
        // A column of mine in the cells that mine joined.
        (&[(10, 37, 0, 38), (72, 19, 10, 37)], &[(72, 19, 6, 17)]),
        // More rows come together under it than either of them had there.
        (&[(72, 21, 30, 12)], &[(72, 3, 6, 1)]),
        (&[(72, 40, 25, 12), (37, 31, 3, 23)], &[(72, 1, 6, 39)]),
        // A column that mine deleted has another name in theirs, also where a question names it.
        (&[(12, 29, 0, 7)], &[(0, 29, 18, 0)]),
    ];
    for (index, (mine, theirs)) in cases.into_iter().enumerate() {
        if let Err(error) = come_together(mine, theirs, 0) {
            panic!("{index}: {error}");
        }
    }
}

fn come_together(mine: &[Edit], theirs: &[Edit], side: usize) -> Result<(), TestCaseError> {
    let start = start(false, false).files().unwrap();
    let after = |name: &str, edits: &[Edit]| {
        let mut book = Book::open(&start);
        together(&mut book, name, edits);
        book.files().unwrap()
    };
    let (mine, theirs) = (after("a", mine), after("b", theirs));
    let number = side;
    let side = [None, Some(Kept::Mine), Some(Kept::Theirs)][side];
    let (files, asked) = brought_together(&start, &mine, &theirs, side);
    // What somebody typed goes only if they were asked, and stays if they chose it.
    let typed = |files: &[TabFile]| -> BTreeSet<String> {
        let texts = texts(files).join("\n");
        let words = texts.split(|letter: char| !letter.is_alphanumeric());
        let typed = words.filter(|word| word.contains("typed"));
        typed.map(str::to_owned).collect()
    };
    let is_said = |word: &String, asked: &[String]| {
        let is_whole = |asked: &str| asked.starts_with("section ") || asked.starts_with("part ");
        asked
            .iter()
            .any(|asked| is_whole(asked) || asked.contains(word) || asked.contains('…'))
    };
    for (of, own) in [(Kept::Mine, &mine), (Kept::Theirs, &theirs)] {
        let there = typed(&files);
        for word in typed(own).difference(&there) {
            let is_lost = side == Some(of) || !is_said(word, &asked);
            prop_assert!(!is_lost, "{} is lost\n{}", word, asked.join("\n"));
        }
    }
    // Every other one of all that is asked.
    let mut number = number;
    let (mixed, asked) = chosen(&start, &mine, &theirs, true, &mut |_| {
        number += 1;
        [Kept::Mine, Kept::Theirs][number % 2]
    });
    let there = typed(&mixed);
    for word in typed(&mine).union(&typed(&theirs)) {
        let is_lost = !there.contains(word) && !is_said(word, &asked);
        prop_assert!(!is_lost, "review: {} is lost\n{}", word, asked.join("\n"));
    }
    let again = Book::open(&files).files().unwrap();
    let diff = |a: &[TabFile], b: &[TabFile]| {
        let (a, b) = (texts(a).join("\n===\n"), texts(b).join("\n===\n"));
        similar::TextDiff::from_lines(&a, &b)
            .unified_diff()
            .to_string()
    };
    prop_assert!(texts(&again) == texts(&files), "{}", diff(&files, &again));
    // Whoever takes all of theirs has what comes out so anyway, and whoever refuses all has
    // their own.
    let (all, _) = chosen(&start, &mine, &theirs, true, &mut |_| Kept::Theirs);
    let (files, _) = brought_together(&start, &mine, &theirs, Some(Kept::Theirs));
    let anew = |files: &[TabFile]| {
        let mut book = Book::open(files);
        book.write_anew();
        book.files().unwrap()
    };
    let (all, files) = (anew(&all), anew(&files));
    prop_assert!(texts(&all) == texts(&files), "all\n{}", diff(&files, &all));
    let (none, asked) = chosen(&start, &mine, &theirs, true, &mut |_| Kept::Mine);
    let sheets = |files: &[TabFile]| -> Vec<(String, String)> {
        let book = Book::open(files);
        let tabs = book.doc().tabs.iter();
        let all = tabs.flat_map(|tab| tab.sections().map(|one| (one.name.clone(), tab.id.clone())));
        let mut all: Vec<_> = all.collect();
        all.sort();
        all
    };
    // That a section went to another sheet is not asked.
    let is_known = |(name, tab): &(String, String)| {
        sheets(&start)
            .iter()
            .all(|(there, of)| there != name || of == tab)
    };
    // What mine deleted has no lines that a formula could follow.
    let is_there =
        |(name, _): &(String, String)| sheets(&mine).iter().any(|(there, _)| there == name);
    let is_asked = sheets(&theirs).iter().all(is_known) && sheets(&start).iter().all(is_there);
    // Nor are empty lines beside a section that goes or stays, and an object that is refused
    // can leave the empty rows that it stood in.
    let has_order = asked.iter().any(|asked| asked.starts_with("order "));
    let lines = |files: &[TabFile]| -> Vec<String> {
        let lines = texts(files).into_iter().flat_map(str::lines);
        let lines = lines.filter(|line| !line.is_empty() && *line != "|");
        let size = |line: &str| match line.split_once(" {rows=") {
            Some((head, _)) if line.starts_with("::: grid") => head.to_owned(),
            // How wide a grid is can be said in a row, too.
            _ if line.starts_with('|') => line.trim_end_matches([' ', '|']).to_owned(),
            _ => line.to_owned(),
        };
        let mut lines: Vec<String> = lines.map(size).collect();
        // New words can come to stand beside another section than the one that moved.
        if has_order {
            lines.sort();
        }
        lines
    };
    prop_assert!(
        !is_asked || lines(&none) == lines(&mine),
        "none\n{}\n{}",
        diff(&mine, &none),
        asked.join("\n")
    );
    let (same, asked) = brought_together(&start, &mine, &mine, side);
    prop_assert!(texts(&same) == texts(&mine), "{}", diff(&mine, &same));
    prop_assert!(asked.is_empty(), "{:?}", asked);
    Ok(())
}

/// Whoever refuses the new name of something that they deleted has all that names it as it was,
/// and whoever takes it has what comes out without a review.
#[test]
fn what_names_something_that_mine_deleted_says_what_it_said() {
    let texts_of = [
        "::: table Deals
Title
Value {number}
Risk ? How risky is [Title]?
Size = LEN(Title)
{bold} when Title=\"Loan\"
check Title<>\"\"

| Lease | 40 | Low
| Loan | 7 | High
:::

::: report Listed
Title {bold}

select Title, Value from Deals where Deals.Title <> 'x'
:::

::: chart Drawn
[window Deals] {show=line}
    [series Deals[Title]]
:::

::: report Said
? Who has what, from [Deals]?
:::

::: grid Plan {rows=2 columns=2}
A1 {link=\"#Deals\"}
B2 {choice=\"=Deals[Title]\"}
A1:B2 {bold} when COUNTA(Deals[Title])>1
name Titles = Deals[Title]
check COUNTA(Deals[Title])=2
[window Deals] {show=table at=E1:G3}
[window Plan!A1:B2] {show=line at=E5:G9}
    [series Deals[Title]]

| =COUNTA(Deals[Title]) | =Deals!B2
| =COUNTA(Titles) | Loan
:::
",
        "::: grid Else {rows=1 columns=1}\n| =COUNTA(Deals[Title])\n:::\n",
    ];
    let files = texts_of.map(|text| TabFile {
        text: text.into(),
        id: text.len().to_string(),
        file: format!("{}.fsheet", text.len()),
        name: text.len().to_string(),
        ..TabFile::default()
    });
    let start = Book::open(&files).files().unwrap();
    let after = |act: Act| {
        let mut book = Book::open(&start);
        book.change("", act).unwrap();
        book.files().unwrap()
    };
    let mine: [Act; 5] = [
        |book| book.delete_column(deals(book), 1),
        |book| book.delete_section(deals(book)),
        |book| book.remove_tab(0),
        |book| book.rename_column(deals(book), 1, "Own"),
        |book| book.rename_section(deals(book), "Own"),
    ];
    let theirs: [Act; 3] = [
        |book| book.rename_column(deals(book), 1, "New"),
        |book| book.rename_section(deals(book), "New"),
        |book| {
            let id = deals(book);
            book.rename_column(id, 1, "New")?;
            book.rename_section(id, "New")
        },
    ];
    for (a, mine) in mine.into_iter().map(after).enumerate() {
        for (b, theirs) in theirs.into_iter().map(after).enumerate() {
            let taken = |is_review: bool, side: Kept| {
                chosen(&start, &mine, &theirs, is_review, &mut |_| side).0
            };
            let none = taken(true, Kept::Mine);
            assert_eq!(texts(&none), texts(&mine), "{a} {b}: none");
            let all = taken(true, Kept::Theirs);
            let plain = taken(false, Kept::Theirs);
            assert_eq!(texts(&all), texts(&plain), "{a} {b}: all");
        }
    }
}

/// The entries of a section that comes from a file are found again among those from before.
#[test]
fn a_check_follows_the_columns_that_one_moved() {
    let start = start(false, false).files().unwrap();
    let after = |edit: &dyn Fn(&mut Book, Id) -> crate::book::Result<()>| {
        let mut book = Book::open(&start);
        let id = book.doc().named("Sellers").unwrap().id;
        book.change("", |book| edit(book, id)).unwrap();
        book.files().unwrap()
    };
    let mine = after(&|book, id| book.move_columns(id, 3, 2, 1).map(drop));
    let theirs = after(&|book, id| book.insert_columns(id, 5, 1));
    let (files, asked) = chosen(&start, &mine, &theirs, false, &mut |clash| clash.usual());
    assert_eq!(asked, Vec::<String>::new());
    let text = texts(&files).join("\n");
    assert!(text.contains("check A4=SUM(A2:A3)"), "{text}");
}

#[test]
fn an_empty_cell_that_was_bold_holds_the_same_in_its_file() {
    let text = "::: grid Terms {rows=1 columns=2}\n| **Price** | 1\n:::\n";
    let mut book = Book::open(&[TabFile {
        file: "Terms.fsheet".into(),
        name: "Terms".into(),
        text: text.into(),
        ..TabFile::default()
    }]);
    let id = book.doc().named("Terms").unwrap().id;
    book.change("", |book| book.clear(id, Cells::cell(1, 1)))
        .unwrap();
    let saved = Book::open(&book.files().unwrap());
    same_sum(&book, &saved).unwrap();
}

#[test]
fn a_file_can_change_a_cell_and_take_away_the_column_that_it_used() {
    let text = |column: &str, cells: [&str; 2], formula: &str| {
        let [first, second] = cells;
        format!(
            "::: table Payments\n{column}Client\n\n| {first}\n| {second}\n:::\n\n\
             ::: report Open\nselect * from Payments\n:::\n\n\
             ::: grid Uses {{rows=1 columns=1}}\n| {formula}\n:::\n"
        )
    };
    let start = text("Due\n", ["5 | Ana", "6 | Bo"], "=SUM(Open[Due])");
    let end = text("", ["Ana", "Bo"], "=Nope");
    let file = |text: &str| {
        vec![TabFile {
            text: text.into(),
            id: "one".into(),
            file: "Main.fsheet".into(),
            name: "Main".into(),
            ..Default::default()
        }]
    };
    let mut book = Book::open(&file(&start));
    book.set_files("", file(&end)).unwrap();
    assert_eq!(texts(&book.files().unwrap()), [end.as_str()]);
}

#[test]
fn a_new_sheet_can_have_the_name_that_another_one_leaves() {
    let start = start(false, false).files().unwrap();
    let name = start[0].name.clone();
    let after = |edit: &dyn Fn(&mut Book)| {
        let mut book = Book::open(&start);
        edit(&mut book);
        book.files().unwrap()
    };
    let mine = after(&|book| {
        book.rename_tab(0, "Plan of old").unwrap();
        let at = book.doc().tabs.len();
        book.add_tab(at, Some(&name)).unwrap();
        book.move_tab(at, 0).unwrap();
    });
    let theirs = after(&|book| title(book, "# Another title"));
    let (files, _) = chosen(&start, &mine, &theirs, false, &mut |clash| clash.usual());
    let names =
        |files: &[TabFile]| -> Vec<String> { files.iter().map(|file| file.name.clone()).collect() };
    assert_eq!(names(&files), names(&mine));
    assert_eq!(names(&files)[0], name);
}
/// Two sections that take each other's name need a third one, which nobody else may have.
#[test]
fn no_name_is_that_of_another_for_a_moment() {
    let swapped = [("A", "B"), ("B", "A")].map(|(a, b)| (a.to_owned(), b.to_owned()));
    let all = super::make::renames(swapped.into_iter(), |name| name == "A 2");
    let all: Vec<_> = all.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(all, [("A", "A 3"), ("B", "A"), ("A 3", "B")]);
}

/// Who refuses a report that came in the place of a changed one does not get both.
#[test]
fn a_replaced_report_is_asked_about_once() {
    let start = start(false, false).files().unwrap();
    let after = |name: &str, edit: Edit| {
        let mut book = Book::open(&start);
        together(&mut book, name, &[edit]);
        book.files().unwrap()
    };
    let (mine, theirs) = (after("a", (32, 32, 0, 6)), after("b", (41, 18, 41, 17)));
    for (side, has, has_not) in [
        (Kept::Mine, "Client {width=77}", "? Who owes"),
        (Kept::Theirs, "? Who owes", "Client {width=77}"),
    ] {
        let (files, asked) = chosen(&start, &mine, &theirs, true, &mut |_| side);
        let text = texts(&files).join("\n");
        assert!(text.contains(has) && !text.contains(has_not), "{text}");
        assert!(!text.contains("Open by client 2"), "{text}");
        assert_eq!(asked.len(), 1, "{asked:?}");
    }
}

/// What one typed, what the other one did, what is asked if mine typed, and which words there are
/// if what was typed stays, and if it does not.
type TypedCase = (
    &'static str,
    Act,
    Act,
    &'static [&'static str],
    [&'static str; 2],
);

/// Whoever typed, with a review and without one.
fn typed_apart(text: &str, cases: &[TypedCase]) {
    let start = Book::open(&[tab(text)]).files().unwrap();
    let after = |act: &Act| {
        let mut book = Book::open(&start);
        book.change("One", act).unwrap();
        book.files().unwrap()
    };
    let turned = |asked: &str| {
        let (place, texts) = asked.split_once(": ").unwrap();
        let texts: Vec<&str> = texts.split(" | ").collect();
        format!("{place}: {} | {} | {}", texts[0], texts[2], texts[1])
    };
    let mut wrong = Vec::new();
    for (what, types, calculates, asked, [typed, calculated]) in cases {
        let (types, calculates) = (after(types), after(calculates));
        for is_mine in [true, false] {
            let (mine, theirs) = match is_mine {
                true => (&types, &calculates),
                false => (&calculates, &types),
            };
            let asked: Vec<String> = match is_mine {
                true => asked.iter().map(|asked| (*asked).to_owned()).collect(),
                false => asked.iter().map(|asked| turned(asked)).collect(),
            };
            for (is_review, side) in [
                (false, Kept::Mine),
                (false, Kept::Theirs),
                (true, Kept::Mine),
                (true, Kept::Theirs),
            ] {
                let what = format!("{what}, typed by mine: {is_mine}, {is_review}, {side:?}");
                let (files, questions) = chosen(&start, mine, theirs, is_review, &mut |_| side);
                let text = &files[0].text;
                if is_review && side == Kept::Mine {
                    if *text != mine[0].text {
                        wrong.push(format!("{what}: {questions:#?}\n{text}"));
                    }
                    continue;
                }
                let (there, not) = match is_mine == (side == Kept::Mine) {
                    true => (typed, calculated),
                    false => (calculated, typed),
                };
                let not: &[&str] = if there == not { &[] } else { &[not] };
                says(&mut wrong, &what, text, (&[there], not));
                let is_said = match is_review {
                    true => asked.iter().all(|asked| questions.contains(asked)),
                    false => questions == asked,
                };
                if !is_said {
                    wrong.push(format!("{what}: {questions:#?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What one typed in a column and the formula that the other one gave it cannot both stay.
#[test]
fn what_was_typed_does_not_go_for_a_formula_without_a_word() {
    const TABLE: &str = "\
::: table Deals
Client
Amount {number}
Due
Paid {number}
Twice = Amount*2

| Alder | 5 | 1 | 1
| Birch | 3 | 2 | 2
| Cedar | 9 | 3 | 3
:::
";
    let due: Act = |book| book.set_column_formula(deals(book), 3, Some("Amount*2"));
    let paid: Act = |book| book.set_column_formula(deals(book), 4, Some("Amount*2"));
    let cases: &[TypedCase] = &[
        (
            "one value",
            |book| put(book, deals(book), "C3", "77"),
            due,
            &["formula Deals[Due]: 2 | 77 | =Amount*2"],
            ["| Birch | 3 | 77 | 2", "Due = Amount*2"],
        ),
        (
            "a number",
            |book| put(book, deals(book), "D3", "77"),
            paid,
            &["formula Deals[Paid]: 2 | 77 | =Amount*2"],
            ["| Birch | 3 | 2 | 77", "Paid {number} = Amount*2"],
        ),
        (
            "several values",
            |book| {
                let cells = ["C2", "C3", "C4"].into_iter().zip(["71", "72", "73"]);
                cells
                    .into_iter()
                    .try_for_each(|(cell, text)| put(book, deals(book), cell, text))
            },
            due,
            &["formula Deals[Due]: 1\n2\n3 | 71\n72\n73 | =Amount*2"],
            ["| Birch | 3 | 72 | 2", "Due = Amount*2"],
        ),
        (
            "what the formula gives, and something else",
            |book| {
                put(book, deals(book), "C2", "10")?;
                put(book, deals(book), "C3", "77")
            },
            due,
            &["formula Deals[Due]: 2 | 77 | =Amount*2"],
            [
                "| Alder | 5 | 10 | 1\n| Birch | 3 | 77 | 2",
                "Due = Amount*2",
            ],
        ),
        (
            "a new record",
            |book| {
                put(book, deals(book), "A5", "Dogwood")?;
                put(book, deals(book), "C5", "77")
            },
            due,
            &["formula Deals[Due]: - | 77 | =Amount*2"],
            ["| Dogwood | | 77", "Due = Amount*2"],
        ),
        (
            "what the formula gives",
            |book| put(book, deals(book), "C3", "6"),
            due,
            &[],
            ["Due = Amount*2"; 2],
        ),
        (
            "the number that the formula gives",
            |book| put(book, deals(book), "D3", "6"),
            paid,
            &[],
            ["Paid {number} = Amount*2"; 2],
        ),
        (
            "what the formula gave before the other one changed what it reads",
            |book| put(book, deals(book), "C3", "6"),
            |book| {
                put(book, deals(book), "B3", "4")?;
                book.set_column_formula(deals(book), 3, Some("Amount*2"))
            },
            &["formula Deals[Due]: 2 | 6 | =Amount*2"],
            ["| Birch | 4 | 6 | 2", "Due = Amount*2"],
        ),
        (
            "another formula",
            |book| book.set_column_formula(deals(book), 3, Some("Amount*3")),
            due,
            &["formula Deals[Due]: - | =Amount*3 | =Amount*2"],
            ["Due = Amount*3", "Due = Amount*2"],
        ),
        (
            "a value for the formula that the other one changed",
            |book| {
                book.set_column_formula(deals(book), 5, None)?;
                put(book, deals(book), "E3", "77")
            },
            |book| book.set_column_formula(deals(book), 5, Some("Amount*3")),
            &["formula Deals[Twice]: =Amount*2 | 77 | =Amount*3"],
            ["| Birch | 3 | 2 | 2 | 77", "Twice {number} = Amount*3"],
        ),
    ];
    typed_apart(TABLE, cases);
}

/// What one typed in cells that the other one joined, or in which the other one shows a formula for
/// other values, cannot stay beside that.
#[test]
fn what_was_typed_in_a_grid_does_not_go_without_a_word() {
    const GRID: &str = "\
::: grid Plan {rows=6 columns=5}
| 1 | 10 | 3 | 4 | 9
| 2 | =A1+B1 | 5 |
| 3 | 30 | | 8
| 4 | 40 |
:::
";
    let join: Act = |book| book.merge(plan(book), Cells::parse("C2:D3").unwrap());
    let empty: Act = |book| book.merge(plan(book), Cells::parse("C4:D5").unwrap());
    let table: Act = |book| {
        let cells = Cells::parse("C3:D4").unwrap();
        book.set_vary(plan(book), cells, Some("A1"), Some("B1"))
    };
    let cases: &[TypedCase] = &[
        (
            "one value",
            |book| put(book, plan(book), "D2", "77"),
            join,
            &["merge Plan!C2:D3: - | 77 | C2:D3"],
            ["77", "merge"],
        ),
        (
            "where something was",
            |book| put(book, plan(book), "D3", "77"),
            join,
            &["merge Plan!C2:D3: 8 | 77 | C2:D3"],
            ["77", "merge"],
        ),
        (
            "several",
            |book| {
                put(book, plan(book), "D2", "71")?;
                put(book, plan(book), "C3", "72")?;
                put(book, plan(book), "D3", "73")
            },
            join,
            &["merge Plan!C2:D3: 8 | 71\n72\n73 | C2:D3"],
            ["72", "merge"],
        ),
        (
            "the first",
            |book| put(book, plan(book), "C4", "77"),
            empty,
            &[],
            ["77", "77"],
        ),
        (
            "moved to the first",
            |book| put(book, plan(book), "D5", "77"),
            empty,
            &[],
            ["77", "77"],
        ),
        (
            "one of two is seen",
            |book| {
                put(book, plan(book), "D4", "71")?;
                put(book, plan(book), "D5", "72")
            },
            empty,
            &["merge Plan!C4:D5: - | 72 | C4:D5"],
            ["72", "merge"],
        ),
        (
            "two alike",
            |book| {
                put(book, plan(book), "D4", "71")?;
                put(book, plan(book), "D5", "71")
            },
            empty,
            &["merge Plan!C4:D5: - | 71 | C4:D5"],
            ["| 71\n| | | | 71", "merge"],
        ),
        (
            "both the first",
            |book| put(book, plan(book), "C2", "77"),
            |book| {
                put(book, plan(book), "C2", "78")?;
                book.merge(plan(book), Cells::parse("C2:D3").unwrap())
            },
            &["cell Plan!C2: 5 | 77 | 78"],
            ["77", "78"],
        ),
        (
            "a row in it",
            |book| {
                book.insert_rows(plan(book), 3, 1)?;
                put(book, plan(book), "D3", "77")
            },
            join,
            &["merge Plan!C2:D3: - | 77 | C2:D3"],
            ["77", "merge"],
        ),
        (
            "a row went from it",
            |book| {
                put(book, plan(book), "D3", "77")?;
                book.delete_rows(plan(book), 2, 1)
            },
            join,
            &[],
            ["77", "77"],
        ),
        (
            "rows above",
            |book| {
                book.insert_rows(plan(book), 1, 2)?;
                put(book, plan(book), "D4", "77")
            },
            join,
            &["merge Plan!C2:D3: - | 77 | C2:D3"],
            ["77", "merge"],
        ),
        (
            "a table",
            |book| put(book, plan(book), "D3", "77"),
            table,
            &["what-if Plan: 8 | 77 | C3:D4 =A1 =B1"],
            ["77", "vary"],
        ),
        (
            "a table, several",
            |book| {
                put(book, plan(book), "C3", "71")?;
                put(book, plan(book), "D3", "72")?;
                put(book, plan(book), "C4", "73")?;
                put(book, plan(book), "D4", "74")
            },
            table,
            &["what-if Plan: 8 | 71\n72\n73\n… | C3:D4 =A1 =B1"],
            ["72", "vary"],
        ),
        (
            "a column in a table",
            |book| {
                book.insert_columns(plan(book), 4, 1)?;
                put(book, plan(book), "D4", "77")
            },
            table,
            &["what-if Plan: - | 77 | C3:D4 =A1 =B1"],
            ["77", "vary"],
        ),
        (
            "beside a table",
            |book| put(book, plan(book), "E4", "77"),
            table,
            &[],
            ["77", "77"],
        ),
    ];
    typed_apart(GRID, cases);
}

/// A grid in which some cells are joined, and others are a what-if table.
const JOINED: &str = "\
::: grid Plan {rows=8 columns=6}
B2:C2 {merge}
vary C5:D6 {across=A1 down=B1}

| 1 | 10 | 3 | 4 | 9 | 8
| 2 | 5 | | 6
| 3 | 30 | 31 | 32 | 33
| 4 | =A1*B1 | 7 | 8
| 5 | 9
| 6 | 9
:::
";

fn cells(name: &str) -> Cells {
    Cells::parse(name).unwrap()
}

#[test]
fn what_was_typed_does_not_go_for_a_change_of_a_join_or_a_what_if_table_without_a_word() {
    let wider: Act = |book| book.set_vary(plan(book), cells("C5:E6"), Some("A1"), Some("B1"));
    let cases: &[TypedCase] = &[
        (
            "a wider join",
            |book| put(book, plan(book), "D2", "77"),
            |book| book.merge(plan(book), cells("B2:D2")),
            &["merge Plan!B2:D2: 6 | 77 | B2:D2"],
            ["77", "B2:D2"],
        ),
        (
            "a join that moved",
            |book| put(book, plan(book), "D3", "77"),
            |book| {
                let id = plan(book);
                book.move_cells(id, cells("B2:C2"), id, (3, 3)).map(drop)
            },
            &["merge Plan!C3:D3: 32 | 77 | C3:D3"],
            ["77", "C3:D3"],
        ),
        (
            "a wider table",
            |book| put(book, plan(book), "E5", "77"),
            wider,
            &["what-if Plan: - | 77 | C5:E6 =A1 =B1"],
            ["77", "C5:E6"],
        ),
        (
            "a row in a wider table",
            |book| {
                book.insert_rows(plan(book), 6, 1)?;
                put(book, plan(book), "E6", "77")
            },
            wider,
            &["what-if Plan: - | 77 | C5:E6 =A1 =B1"],
            ["77", "C5:E7"],
        ),
        (
            "a join under a table",
            |book| {
                put(book, plan(book), "D3", "77")?;
                book.merge(plan(book), cells("D3:E3"))
            },
            |book| book.set_vary(plan(book), cells("D3:E3"), Some("A1"), None),
            &["what-if Plan: 32 | 77 | D3:E3 =A1 ="],
            ["77", "vary D3:E3"],
        ),
        (
            "a join that stays",
            |book| {
                book.unmerge(plan(book), cells("B2:C2"))?;
                put(book, plan(book), "C2", "77")
            },
            |book| put(book, plan(book), "E2", "78"),
            &[],
            ["| 2 | 5 | 77 | 6 | 78"; 2],
        ),
    ];
    typed_apart(JOINED, cases);
}

/// Where what is asked depends on who did it or on what was said before.
#[test]
fn what_is_asked_of_joined_cells_until_nothing_is_lost() {
    type Case = (Act, Act, Kept, &'static [&'static str], &'static str);
    let formula: Act = |book| put(book, plan(book), "D8", "=A1*2");
    let empty: Act = |book| book.merge(plan(book), cells("C7:D8"));
    let apart: Act = |book| {
        book.unmerge(plan(book), cells("B2:C2"))?;
        put(book, plan(book), "C2", "77")
    };
    let wider: Act = |book| book.merge(plan(book), cells("B2:D2"));
    let one: Act = |book| {
        put(book, plan(book), "E5", "77")?;
        book.merge(plan(book), cells("E5:F5"))
    };
    let two: Act = |book| {
        put(book, plan(book), "E7", "77")?;
        book.merge(plan(book), cells("E7:F7"))
    };
    let other: Act = |book| {
        put(book, plan(book), "E5", "78")?;
        book.merge(plan(book), cells("E5:E6"))
    };
    let more: Act = |book| {
        put(book, plan(book), "D7", "41")?;
        book.merge(plan(book), cells("D7:F7"))
    };
    let cases: &[Case] = &[
        // One took them apart and typed in the second one, and the other one joined more of them.
        (
            apart,
            wider,
            Kept::Mine,
            &["merge Plan!B2:C2: B2:C2 | - | B2:D2"],
            "| 2 | 5 | 77 | 6",
        ),
        (
            apart,
            wider,
            Kept::Theirs,
            &[
                "merge Plan!B2:C2: B2:C2 | - | B2:D2",
                "merge Plan!B2:D2: - | 77 | B2:D2",
            ],
            "B2:D2 {merge}",
        ),
        (
            wider,
            apart,
            Kept::Mine,
            &[
                "merge Plan!B2:D2: B2:C2 | B2:D2 | -",
                "merge Plan!B2:D2: - | B2:D2 | 77",
            ],
            "B2:D2 {merge}",
        ),
        (
            wider,
            apart,
            Kept::Theirs,
            &["merge Plan!B2:D2: B2:C2 | B2:D2 | -"],
            "| 2 | 5 | 77 | 6",
        ),
        // Both joined cells.
        (
            one,
            other,
            Kept::Mine,
            &[
                "cell Plan!E5: - | 77 | 78",
                "merge Plan!E5:F5: - | E5:F5 | E5:E6",
            ],
            "E5:F5 {merge}",
        ),
        (
            one,
            other,
            Kept::Theirs,
            &[
                "cell Plan!E5: - | 77 | 78",
                "merge Plan!E5:F5: - | E5:F5 | E5:E6",
            ],
            "E5:E6 {merge}",
        ),
        (
            two,
            more,
            Kept::Mine,
            &["merge Plan!E7:F7: - | E7:F7 | D7:F7"],
            "| | | | 41 | 77",
        ),
        (
            two,
            more,
            Kept::Theirs,
            &[
                "merge Plan!E7:F7: - | E7:F7 | D7:F7",
                "merge Plan!D7:F7: - | 77 | D7:F7",
            ],
            "D7:F7 {merge}",
        ),
        // A formula goes to the first of them only if the one that typed it is mine.
        (formula, empty, Kept::Theirs, &[], "| | | =A1*2"),
        (
            empty,
            formula,
            Kept::Mine,
            &["merge Plan!C7:D8: - | C7:D8 | =A1*2"],
            "C7:D8 {merge}",
        ),
        (
            empty,
            formula,
            Kept::Theirs,
            &["merge Plan!C7:D8: - | C7:D8 | =A1*2"],
            "| | | | =A1*2",
        ),
    ];
    let start = Book::open(&[tab(JOINED)]).files().unwrap();
    let after = |act: &Act| {
        let mut book = Book::open(&start);
        book.change("One", act).unwrap();
        book.files().unwrap()
    };
    for (mine, theirs, side, expected, there) in cases {
        let (mine, theirs) = (after(mine), after(theirs));
        let (files, asked) = chosen(&start, &mine, &theirs, false, &mut |_| *side);
        assert_eq!(asked, *expected);
        assert!(files[0].text.contains(there), "{}", files[0].text);
    }
}

/// Works in a file while somebody else has it, and gives both files after it.
fn done_by_one(tab: TabFile, act: impl Fn(&mut Book) -> crate::Result<()>) -> [String; 2] {
    let mut mine = Book::open(&[tab]);
    let mut theirs = Book::open(&mine.files().unwrap());
    let before = mine.now();
    mine.change("One", act).unwrap();
    let change = mine.difference(&before);
    theirs.receive(&through_the_wire(&change)).unwrap();
    same_sum(&mine, &theirs).unwrap();
    let files = [mine.files().unwrap(), theirs.files().unwrap()];
    let again = Book::open(&files[0]).files().unwrap();
    assert_eq!(texts(&again), texts(&files[0]));
    files.map(|files| texts(&files).join("\n"))
}

/// A formula that nobody can read has its words as they are, also beside one that says the same.
#[test]
fn formulas_that_cannot_be_read_are_no_block() {
    let text = "::: grid A {rows=4 columns=1}\n| 1\n|\n|\n|\n:::\n";
    let [mine, theirs] = done_by_one(tab(text), |book| {
        let id = book.doc().named("A").unwrap().id;
        let mut cells = ["A2", "A3", "A4"].into_iter();
        cells.try_for_each(|cell| put(book, id, cell, "=SUM(Nope[+A1"))
    });
    assert_eq!(mine.matches("A1").count(), 3, "{mine}");
    assert_eq!(mine, theirs);
}

/// The file has no place for the look of an empty cell of a table.
#[test]
fn an_emptied_cell_of_a_table_looks_as_its_column() {
    let text = "::: table T\nA\nB\n\n| **x** | **1**\n| y | 2\n:::\n";
    let [mine, theirs] = done_by_one(tab(text), |book| {
        let id = book.doc().named("T").unwrap().id;
        book.clear(id, Cells::parse("A2:B2").unwrap())
    });
    assert_eq!(mine, theirs);
}

/// Who refuses that the only sheet is another one keeps the one that was there.
#[test]
fn a_new_sheet_in_the_place_of_the_only_one_is_refused() {
    let start = Book::open(&[tab(PLAN)]).files().unwrap();
    let mut book = Book::open(&start);
    book.change("One", |book| {
        book.add_tab(1, Some("Other"))?;
        book.delete_tab(0)
    })
    .unwrap();
    let theirs = book.files().unwrap();
    for (side, name) in [(Kept::Mine, "Model"), (Kept::Theirs, "Other")] {
        let (files, asked) = chosen(&start, &start, &theirs, true, &mut |_| side);
        let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, [name], "{asked:?}");
    }
}

/// Also if the other one only took something out of it.
#[test]
fn a_sheet_that_one_deleted_and_the_other_changed_is_asked_about() {
    let start = start(false, false).files().unwrap();
    let after = |name: &str, edits: &[Edit]| {
        let mut book = Book::open(&start);
        together(&mut book, name, edits);
        book.files().unwrap()
    };
    let mine = after("a", &[(KINDS, 0, 0, 1), (KINDS + 2, 0, 0, 0)]);
    let less = after("b", &[(29, 5, 0, 0)]);
    let mut book = Book::open(&start);
    title(&mut book, "# Completion statement");
    for theirs in [less, book.files().unwrap()] {
        let both = [texts(&mine)[0], texts(&theirs)[0]];
        for is_review in [false, true] {
            for (side, expected) in [(Kept::Mine, &both[..1]), (Kept::Theirs, &both[..])] {
                let (files, asked) = chosen(&start, &mine, &theirs, is_review, &mut |_| side);
                assert_eq!(asked, ["part Model: Model | - | Model"]);
                assert_eq!(texts(&files), expected);
            }
        }
    }
}

/// A question and a formula for one report, each from somebody else, do not both stay.
#[test]
fn a_report_has_a_question_or_a_formula() {
    let empty = Book::open(&[tab(PLAN)]).files().unwrap();
    let report = |what: &str| {
        let mut files = empty.clone();
        files[0].text += &format!("\n::: report R\n{what}\n:::\n");
        files
    };
    let start = report("select * from Deals");
    let (mine, theirs) = (report("select Client from Deals"), report("= Plan!A1:B3"));
    for (a, b) in [(&mine, &theirs), (&theirs, &mine)] {
        for (side, chosen) in [(Kept::Mine, a), (Kept::Theirs, b)] {
            let (files, asked) = brought_together(&start, a, b, Some(side));
            assert_eq!(texts(&files), texts(chosen), "{asked:?}");
            assert_eq!(asked.len(), 1, "{asked:?}");
        }
    }
}

#[test]
fn unknown_words_of_the_same_cells_are_said_together() {
    let follows = |mine: &mut Book, theirs: &mut Book, act: &dyn Fn(&mut Book)| {
        let before = mine.now();
        act(mine);
        let change = through_the_wire(&mine.difference(&before));
        theirs.receive(&change).unwrap();
        compare(mine, theirs).unwrap();
        mine.at_once(&before, &change).unwrap();
        compare(mine, theirs).unwrap();
    };
    // A word is put before others that are on another line about the same row.
    let mut mine = start(false, false);
    together(&mut mine, "a", &[(0, 2, 0, 0)]);
    let mut theirs = Book::open(&mine.files().unwrap());
    for _ in 0..2 {
        follows(&mut mine, &mut theirs, &|book| {
            together(book, "a", &[(53, 48, 0, 0)]);
        });
    }

    let cases: [(&str, Act, &str); 2] = [
        // Two areas become the same one.
        (
            "A2:A3 {glow=3}\nA2:A4 {pages=2}",
            |book| book.delete_rows(plan(book), 4, 1),
            "A2:A3 {glow=3 pages=2}",
        ),
        // One goes, where the file had them in another order.
        (
            "A2 {pages=2}\n1:1 {glow=3}\n1:1 {pages=3}",
            |book| book.clear_looks(plan(book), Area::parse("A2").unwrap()),
            "1:1 {glow=3 pages=3}",
        ),
    ];
    for (looks, act, expected) in cases {
        let text = format!("::: grid A {{rows=4 columns=2}}\n{looks}\n\n| 1\n| 2\n| 3\n| 4\n:::\n");
        let mut mine = crate::tests::book(&text);
        // The file is written anew, and the other one starts from it.
        bold(&mut mine, "B1").unwrap();
        let mut theirs = Book::open(&mine.files().unwrap());
        follows(&mut mine, &mut theirs, &|book| {
            book.change("Edit", act).unwrap();
        });
        let text = theirs.text(0).unwrap();
        let mut lines = text
            .lines()
            .filter(|line| line.contains("glow") || line.contains("pages"));
        assert_eq!(lines.next(), Some(expected), "{looks}: {text}");
        assert_eq!(lines.next(), None, "{looks}: {text}");
    }
}

#[test]
fn a_cell_beside_a_new_one_gives_it_the_look_that_is_saved() {
    let mut mine = start(false, false);
    together(&mut mine, "a", &[(47, 19, 18, 20), (9, 31, 7, 0)]);
    let mut theirs = Book::open(&mine.files().unwrap());
    let before = mine.now();
    together(&mut mine, "a", &[(0, 0, 0, 0)]);
    theirs.receive(&mine.difference(&before)).unwrap();
    compare(&mut mine, &mut theirs).unwrap();

    // The first row and the columns have a look, and B1 has none or only that of the row.
    let cases: [(&str, Act, &str); 2] = [
        (
            "{bold=no format=\"none\"}",
            |book| book.insert_rows(plan(book), 2, 1),
            "B2",
        ),
        (
            "{format=\"none\"}",
            |book| book.insert_columns(plan(book), 3, 1),
            "C1",
        ),
    ];
    for (own, act, new) in cases {
        let text = format!(
            "::: grid A {{rows=2 columns=3}}\nB:C {{format=\"0.00\"}}\n1:1 {{bold}}\nB1 {own}\n\n| 1 | 2 | 3\n| 4 | 5 | 6\n:::\n"
        );
        let mut book = crate::tests::book(&text);
        book.change("Insert", act).unwrap();
        let saved = Book::open(&book.files().unwrap());
        let cell = Cells::parse(new).unwrap();
        let look = |book: &Book, row, column| book.look(plan(book), row, column);
        let expected = look(&book, 1, 2);
        assert_eq!(look(&book, cell.row, cell.column), expected, "{new}");
        assert_eq!(look(&saved, cell.row, cell.column), expected, "{new} saved");
        same_sum(&book, &saved).unwrap();
    }
}
