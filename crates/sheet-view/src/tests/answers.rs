//! Questions to AI in a table: asking, the answers that come, and going through
//! them. The assistant is a script that says when it is done, and the test
//! answers for it with the tools that it would have.
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui_kit::TestAppContext;
use serde_json::{Value, json};
use sheet_core::State;
use sheet_format::Cells;
use shell::agent::{Account, Assistant, Assistants, Connected, Problem, Provider};

use super::Desk;
use crate::{
    agent,
    answers::{Check, Sign},
    asking::{Over, Scope, Which, asked},
    commands::Command,
    found::Decision,
};

const PROGRAM: &str = r#"#!/bin/sh
pwd >> "$(dirname "$0")/asked"
while [ ! -e over ]; do
  if [ -e step ]; then
    rm step
    echo '{"type":"user","message":{"content":[{"tool_use_id":"t","type":"tool_result"}]}}'
  fi
  sleep 0.01
done
cat over
"#;

const CONTRACTS: &str = "\
::: table Contracts
Paper {file}
Law ? Which law governs [Paper]?
Price {number} ? What is the price in [Paper]?

";

/// A book with a paper for each record, and an assistant that waits.
struct Office<'a> {
    desk: Desk<'a>,
    program: PathBuf,
}

impl<'a> Office<'a> {
    fn open(cx: &'a mut TestAppContext, papers: usize) -> Self {
        Self::open_with(cx, papers, "")
    }

    /// With more in the sheet after the table.
    fn open_with(cx: &'a mut TestAppContext, papers: usize, more: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().canonicalize().unwrap();
        std::fs::create_dir(place.join("papers")).unwrap();
        let mut text = CONTRACTS.to_owned();
        for number in 1..=papers {
            let paper = format!("papers/{number:02}.txt");
            let words = format!("Contract {number}.\nEnglish law governs it.\n");
            std::fs::write(place.join(&paper), words).unwrap();
            text += &format!("| {paper} | | |\n");
        }
        text += ":::\n";
        text += more;
        let mut package = sheet_format::Package::default();
        package.tabs = vec![sheet_format::TabFile {
            file: "Sheet1.fsheet".into(),
            name: "Sheet1".into(),
            text,
            ..Default::default()
        }];
        let path = place.join("Deal.folio");
        package
            .save_as(&path, false, sheet_format::Publisher::default())
            .unwrap();
        let desk = Desk::open_in(cx, folder, package);
        let program = desk.path("assistant");
        std::fs::write(&program, PROGRAM).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let may_run = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&program, may_run).unwrap();
        }
        let assistant = Assistant {
            provider: Provider::Claude,
            program: program.clone(),
            tools: "folio".into(),
        };
        let connected = Connected {
            assistant,
            account: Account::default(),
            models: Vec::new(),
        };
        desk.cx.update(|cx| {
            let assistants = cx.global_mut::<Assistants>();
            assistants.set(Provider::Claude, Ok(connected));
            assistants.set(Provider::ChatGpt, Err(Problem::NotInstalled));
        });
        Self { desk, program }
    }

    /// Goes on until something is so.
    fn until(&mut self, what: &str, mut is_so: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        loop {
            self.desk.cx.run_until_parked();
            self.desk.draw();
            if is_so(self) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ask(&mut self, scope: impl FnOnce(sheet_core::Id) -> Scope, which: Which) {
        let scope = scope(self.table());
        self.desk
            .view(|view, window, cx| view.ask_questions(scope, which, window, cx));
    }

    fn table(&mut self) -> sheet_core::Id {
        self.desk.view(|view, _, _| {
            let mut sections = view.book.doc().sections();
            sections.next().unwrap().id
        })
    }

    /// The folders of the requests so far, once there are so many.
    fn requests(&mut self, count: usize) -> Vec<PathBuf> {
        let list = self.program.with_file_name("asked");
        let read = || std::fs::read_to_string(&list).unwrap_or_default();
        self.until("a request", |_| read().lines().count() >= count);
        read().lines().map(PathBuf::from).collect()
    }

    fn is_over(&mut self) -> bool {
        self.desk
            .view(|view, _, _| view.asking.as_ref().is_none_or(|run| !run.is_going()))
    }

    fn sign(&mut self, cell: &str) -> Option<Sign> {
        let cells = Cells::parse(cell).unwrap();
        let id = self.table();
        self.desk
            .view(|view, _, _| view.sign_at((id, cells.row, cells.column)))
    }

    /// The column `Law`, from the first record.
    fn laws(&mut self) -> Vec<String> {
        let id = self.table();
        self.desk.view(|view, _, _| {
            let rows = view.book.section(id).unwrap().size().0;
            (2..=rows)
                .map(|row| view.book.shown_text(id, row, 2))
                .collect()
        })
    }
}

/// Calls a tool as the program of a request does.
fn call(folder: &Path, tool: &str, arguments: Value) -> String {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": tool, "arguments": arguments}});
    let mut answer = Vec::new();
    agent::serve(folder, format!("{request}\n").as_bytes(), &mut answer).unwrap();
    let answer: Value = serde_json::from_slice(&answer).unwrap();
    answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The answer to a question of the column `Law`.
fn law(row: u32) -> Value {
    json!({"answer": format!("Contracts!B{row}"), "to": "English law",
        "quote": "English law governs it."})
}

fn give(folder: &Path, answers: Vec<Value>) -> String {
    let said = call(folder, "edit", json!({"changes": answers}));
    std::fs::write(folder.join("step"), "").unwrap();
    said
}

fn end(folder: &Path, failed: Option<&str>) {
    let line = match failed {
        None => json!({"type": "result", "is_error": false}),
        Some(why) => json!({"type": "result", "is_error": true, "result": why}),
    };
    // It is there at once with all that it says.
    std::fs::write(folder.join("new"), format!("{line}\n")).unwrap();
    std::fs::rename(folder.join("new"), folder.join("over")).unwrap();
}

#[gpui_kit::test]
#[cfg_attr(windows, ignore = "the assistant is a shell script")]
fn answers_come_in_batches_and_each_is_one_step(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 23);
    let before = office.desk.text();
    assert_eq!(office.sign("B2"), Some(Sign::ToAsk));
    assert_eq!(office.sign("B1"), Some(Sign::Question));
    office.ask(|id| Scope::Column(id, 2), Which::Open);
    // Two of ten records, and one of three.
    let folders = office.requests(3);
    assert_eq!(office.sign("B2"), Some(Sign::AtWork));
    let asked = call(&folders[0], "ask", json!({}));
    assert!(asked.contains("Which law governs"), "{asked}");
    // The second one is first, and waits for its turn.
    let rows = |from: u32, to: u32| (from..=to).map(law).collect::<Vec<_>>();
    let mut of_rows = vec![(2, 11), (12, 21), (22, 24)];
    let mut in_order = Vec::new();
    for folder in &folders {
        let request: Value =
            serde_json::from_slice(&std::fs::read(folder.join("request.json")).unwrap()).unwrap();
        let first = request["batch"]["cells"][0][0].as_u64().unwrap() as u32;
        in_order.push((first, folder.clone()));
    }
    in_order.sort();
    let folders: Vec<_> = in_order.into_iter().map(|(_, folder)| folder).collect();
    let (from, to) = of_rows.remove(1);
    give(&folders[1], rows(from, to));
    end(&folders[1], None);
    office.until("the second is held", |office| {
        office.desk.wait(0);
        !folders[1].exists()
    });
    assert!(office.laws().iter().all(String::is_empty));
    // It cannot answer what is not asked, nor change anything else.
    let said = give(&folders[0], vec![law(12)]);
    assert!(said.contains("is not asked"), "{said}");
    let said = give(&folders[0], vec![json!({"set": "Contracts!A2", "to": "x"})]);
    assert!(!said.contains("\"changed\""), "{said}");
    give(&folders[0], rows(2, 4));
    office.until("some of the first", |office| {
        office.laws()[2] == "English law"
    });
    assert_eq!(office.sign("B2"), None);
    assert_eq!(office.sign("B5"), Some(Sign::AtWork));
    give(&folders[0], rows(5, 11));
    end(&folders[0], None);
    office.until("the first two", |office| {
        office.laws().iter().filter(|law| !law.is_empty()).count() == 20
    });
    let done = office.desk.text();
    office.desk.run(Command::Undo);
    assert_eq!(
        office.laws().iter().filter(|law| !law.is_empty()).count(),
        10
    );
    office.desk.run(Command::Undo);
    assert_eq!(office.desk.text(), before);
    office.desk.run(Command::Redo);
    office.desk.run(Command::Redo);
    assert_eq!(office.desk.text(), done);
    // What somebody took back does not come again when it is given again.
    give(&folders[2], rows(22, 22));
    office.until("one of the last", |office| {
        office.laws()[20] == "English law"
    });
    office.desk.run(Command::Undo);
    give(&folders[2], rows(22, 24));
    end(&folders[2], None);
    office.until("the end", Office::is_over);
    assert_eq!(office.laws()[20..], ["", "English law", "English law"]);
    office.desk.view(|view, _, _| {
        let run = view.asking.as_ref().unwrap();
        assert_eq!((run.total, run.answered, run.failed.len()), (23, 23, 0));
        assert_eq!(run.over, Some(Over::Done));
        let id = view.book.doc().sections().next().unwrap().id;
        let question = view.book.question(id, 2).unwrap();
        let there = view.book.answered(&question, 24);
        assert_eq!(there.state, State::Answered);
        assert_eq!(there.source.unwrap().by, "Claude");
        assert_eq!(
            there.source.unwrap().quote.as_deref(),
            Some("English law governs it.")
        );
    });
}

#[gpui_kit::test]
#[cfg_attr(windows, ignore = "the assistant is a shell script")]
fn a_question_without_an_answer_is_asked_once_more_and_then_named(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 2);
    office.ask(|id| Scope::Column(id, 2), Which::Open);
    let first = office.requests(1).remove(0);
    give(&first, vec![law(2)]);
    end(&first, None);
    let second = office.requests(2).remove(1);
    let asked = call(&second, "ask", json!({}));
    assert!(
        asked.contains("02.txt") && !asked.contains("01.txt"),
        "{asked}"
    );
    end(&second, None);
    office.until("the end", Office::is_over);
    office.desk.view(|view, _, _| {
        let run = view.asking.as_ref().unwrap();
        assert_eq!((run.answered, run.failed.len()), (1, 1));
        assert_eq!(run.failed[0].0.1, 3);
    });
    assert_eq!(office.sign("B3"), Some(Sign::ToAsk));
}

#[gpui_kit::test]
#[cfg_attr(windows, ignore = "the assistant is a shell script")]
fn a_run_stops_and_keeps_what_was_answered(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 12);
    office.ask(|id| Scope::Column(id, 2), Which::Open);
    let folders = office.requests(2);
    for folder in &folders {
        let first = call(folder, "ask", json!({}));
        let row = if first.contains("01.txt") { 2 } else { 12 };
        give(folder, vec![law(row)]);
    }
    office.until("the first", |office| office.laws()[0] == "English law");
    office.desk.view(|view, _, cx| view.stop_asking(cx));
    office.until("nothing is asked", |_| {
        folders.iter().all(|folder| !folder.exists())
    });
    assert_eq!(office.sign("B3"), Some(Sign::ToAsk));
    office.desk.view(|view, _, _| {
        let run = view.asking.as_ref().unwrap();
        assert_eq!(run.over, Some(Over::Stopped));
        assert!(run.answered >= 1);
    });
}

#[gpui_kit::test]
#[cfg_attr(windows, ignore = "the assistant is a shell script")]
fn a_program_that_only_fails_ends_the_run(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 1);
    office.ask(Scope::Table, Which::Open);
    for count in 1..=2 {
        let folder = office.requests(count).remove(count - 1);
        end(&folder, Some("You are out of messages"));
    }
    office.until("the end", Office::is_over);
    office.desk.view(|view, _, _| {
        let run = view.asking.as_ref().unwrap();
        assert_eq!((run.answered, run.failed.len()), (0, 2));
        assert!(run.failed[0].1.contains("out of messages"));
    });
}

#[gpui_kit::test]
fn one_goes_from_answer_to_answer(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 5);
    let id = office.table();
    office.desk.view(|view, _, cx| {
        let change = |answer: Value| {
            let mut change = answer;
            change["by"] = "Claude".into();
            change
        };
        let second = json!({"answer": "Contracts!B3", "to": "English law",
            "no_quote": "Judged from the whole."});
        let third = json!({"answer": "Contracts!B4", "not_found": true, "note": "Nothing."});
        let changes = [law(2), second, third, law(5), law(6)].map(change);
        let changes = json!({"changes": changes, "by": "Claude"});
        sheet_tools::call(&mut view.book, "edit", &changes).unwrap();
        view.changed_outside(cx);
    });
    std::fs::write(office.desk.path("papers/04.txt"), "French law governs it.").unwrap();
    office
        .desk
        .view(|view, _, cx| view.read_documents(true, cx));
    office.until("the file is read", |office| {
        office.sign("B5") == Some(Sign::OutOfDate)
    });
    assert_eq!(office.sign("B3"), Some(Sign::NoSource));
    assert_eq!(office.sign("B4"), Some(Sign::NotFound));
    office.desk.view(|view, _, _| {
        let kinds: Vec<_> = view
            .to_check()
            .iter()
            .map(|(check, at)| (*check, at.1))
            .collect();
        let expected = [
            (Check::OutOfDate, 5),
            (Check::NoSource, 3),
            (Check::NotFound, 4),
            (Check::Unconfirmed, 2),
            (Check::Unconfirmed, 6),
        ];
        assert_eq!(kinds, expected);
    });
    office.desk.select("Contracts!A2");
    let row = |office: &mut Office, command| {
        office.desk.run(command);
        office.desk.view(|view, _, _| view.active().unwrap().1)
    };
    assert_eq!(row(&mut office, Command::NextAnswer), 5);
    assert_eq!(row(&mut office, Command::NextAnswer), 3);
    assert_eq!(row(&mut office, Command::PreviousAnswer), 5);
    let text = office.desk.text();
    // Confirming goes on to the next one.
    assert_eq!(row(&mut office, Command::ConfirmAnswer), 3);
    assert_eq!(office.sign("B5"), Some(Sign::Confirmed));
    assert_eq!(office.desk.text(), text);
    office.desk.run(Command::Undo);
    assert_eq!(office.sign("B5"), Some(Sign::OutOfDate));
    // What one types is one's own.
    office.desk.select("Contracts!B2");
    office.desk.write("Scots law");
    office.desk.keys("enter");
    assert_eq!(office.sign("B2"), Some(Sign::Typed));
    office.desk.view(|view, _, _| {
        assert_eq!(
            asked(&view.book, &Scope::Column(id, 2), Which::Answered).count(),
            4
        );
        assert_eq!(
            asked(&view.book, &Scope::Column(id, 2), Which::Open).count(),
            1
        );
    });
}

#[gpui_kit::test]
fn files_that_are_let_go_on_documents_get_a_record_each(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 2);
    let id = office.table();
    let desk = &mut office.desk;
    let before = desk.text();
    let mail = desk.path("mail");
    std::fs::create_dir(&mail).unwrap();
    std::fs::write(mail.join("b.txt"), "b").unwrap();
    std::fs::write(mail.join("a.txt"), "a").unwrap();
    std::fs::write(mail.join("list.xlsx"), "").unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("c.txt"), "c").unwrap();
    let files = vec![
        outside.path().join("c.txt"),
        mail,
        desk.path("papers/01.txt"),
    ];
    let at = desk.view(|view, _, _| view.cell_rect(id, (2, 2)).unwrap().center());
    desk.view(|view, window, cx| view.drop_files(files, at, window, cx));
    office.until("the files are there", |office| office.laws().len() == 5);
    let desk = &mut office.desk;
    let text = desk.text();
    for path in ["papers/c.txt", "mail/a.txt", "mail/b.txt"] {
        assert_eq!(text.matches(path).count(), 1, "{path} {text}");
    }
    assert_eq!(text.matches("papers/01.txt").count(), 1);
    assert_eq!(
        std::fs::read_to_string(desk.path("papers/c.txt")).unwrap(),
        "c"
    );
    let notice = desk.notice().unwrap();
    assert!(
        notice.contains("papers") && notice.contains("already"),
        "{notice}"
    );
    desk.run(Command::Undo);
    assert_eq!(desk.text(), before);
}

#[gpui_kit::test]
fn a_question_is_written_without_the_format(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 1);
    let desk = &mut office.desk;
    let before = desk.text();
    // One for a new column beside the active one.
    desk.select("Contracts!A2");
    desk.run(Command::ColumnQuestion);
    desk.write("Risk");
    desk.keys("tab");
    desk.write("How risky is [pap");
    desk.keys("enter");
    desk.write("?");
    desk.keys("enter");
    let text = desk.text();
    assert!(text.contains("\nRisk ? How risky is [Paper]?\n"), "{text}");
    assert_eq!(desk.at(), "Contracts!B1 Risk");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), before);
    // Another name for one that is there.
    desk.select("Contracts!C2");
    desk.run(Command::ColumnQuestion);
    desk.keys("secondary-a");
    desk.write("Amount");
    desk.keys("enter");
    let changed = before.replace("Price {number}", "Amount {number}");
    assert_eq!(desk.text(), changed);
    desk.run(Command::ColumnQuestion);
    desk.keys("tab");
    desk.keys("secondary-a");
    desk.write("How much?");
    desk.keys("enter");
    let changed = changed.replace("What is the price in [Paper]?", "How much?");
    assert_eq!(desk.text(), changed);
}

#[gpui_kit::test]
#[cfg_attr(windows, ignore = "the assistant is a shell script")]
fn the_text_of_a_report_is_written_after_what_it_reads(cx: &mut TestAppContext) {
    let more = "
::: report Laws
select Law, count(*) as Contracts from Contracts group by Law
:::

::: report Note
? Which law governs most, from [Laws]?
:::

::: report Theirs
? Sum up [Contracts].
---
I wrote this.
:::
";
    let mut office = Office::open_with(cx, 1, more);
    let before = office.desk.text();
    let id = |office: &mut Office, name: &str| {
        let doc = |view: &mut crate::BookView| view.book.doc().named(name).unwrap().id;
        office.desk.view(|view, _, _| doc(view))
    };
    let (note, theirs) = (id(&mut office, "Note"), id(&mut office, "Theirs"));
    let count = |office: &mut Office, scope: Scope, which| {
        let count = |view: &mut crate::BookView| asked(&view.book, &scope, which).count();
        office.desk.view(|view, _, _| count(view))
    };
    // Two questions of the table and the text; the one of a person is only
    // asked again when somebody says it of that text.
    assert_eq!(count(&mut office, Scope::Book, Which::Open), 3);
    assert_eq!(count(&mut office, Scope::Table(note), Which::Open), 3);
    assert_eq!(count(&mut office, Scope::Table(theirs), Which::Answered), 0);

    office.ask(|_| Scope::Table(note), Which::Open);
    let first = office.requests(1).remove(0);
    let price = json!({"answer": "Contracts!C2", "not_found": true});
    give(&first, vec![law(2), price]);
    end(&first, None);
    let second = office.requests(2).remove(1);
    let said = call(&second, "ask", json!({}));
    assert!(
        said.contains("Which law governs most") && said.contains("English law"),
        "{said}"
    );
    // Only the text that was asked for can be written, and nothing else.
    for change in [
        json!({"answer": "Theirs", "to": "Gone", "replace": true}),
        json!({"set": "Contracts!B2", "to": "Gone"}),
        json!({"confirm": "Note"}),
    ] {
        call(&second, "edit", json!({"changes": [change]}));
    }
    assert!(!second.join("answers.jsonl").exists());
    let said = give(
        &second,
        vec![json!({"answer": "Note", "to": "English law,\n:::\nin 4,100."})],
    );
    assert!(said.contains("4,100"), "{said}");
    end(&second, None);
    office.until("the end", Office::is_over);
    let written = office.desk.text();
    let text = "from [Laws]?\n---\nEnglish law,\n\\:::\nin 4,100.\n:::\n";
    assert!(
        written.contains(text) && written.contains("I wrote this."),
        "{written}"
    );
    let checks = |office: &mut Office| {
        office.desk.view(|view, _, _| {
            let list = view.to_check();
            let notes = list.iter().filter(|(_, at)| at.0 == note);
            notes.map(|(check, _)| *check).collect::<Vec<_>>()
        })
    };
    assert_eq!(checks(&mut office), [Check::Numbers]);

    // It is one step.
    office.desk.run(Command::Undo);
    let answered = office.desk.text();
    assert_eq!(
        answered,
        written.replace("---\nEnglish law,\n\\:::\nin 4,100.\n", "")
    );
    office.desk.run(Command::Undo);
    assert_eq!(office.desk.text(), before);
    office.desk.run(Command::Redo);
    office.desk.run(Command::Redo);
    assert_eq!(office.desk.text(), written);

    let select = |office: &mut Office, id| {
        office
            .desk
            .view(|view, window, cx| view.select_section(id, window, cx));
    };
    select(&mut office, note);
    office.desk.run(Command::ConfirmAnswer);
    assert_eq!(checks(&mut office), []);
    office.desk.run(Command::Undo);
    office.desk.view(|view, _, cx| {
        let table = view.book.doc().named("Contracts").unwrap().id;
        view.edit("step-text", cx, |book| {
            book.set_input(table, 2, 2, sheet_format::Input::Text("French law".into()))
        });
    });
    assert_eq!(checks(&mut office), [Check::OutOfDate]);

    // What a person wrote stays, but for the button that says so.
    select(&mut office, theirs);
    office.desk.run(Command::AskAgain);
    assert!(office.desk.notice().unwrap().contains("Replace This Text"));
    assert!(office.is_over());
    office.ask(|_| Scope::Table(theirs), Which::All);
    let third = office.requests(3).remove(2);
    give(
        &third,
        vec![json!({"answer": "Theirs", "to": "One contract."})],
    );
    end(&third, None);
    office.until("the end", Office::is_over);
    assert!(office.desk.text().contains("---\nOne contract.\n:::"));
}

/// Says what a part of the documents has: a value for the only column, and the
/// words, which can be of a row that is there.
fn found(folder: &Path, records: &[(&str, &str, Option<u32>)]) -> String {
    let asked = call(folder, "ask", json!({}));
    let part = asked.split("\nPART ").nth(1).unwrap();
    let part: u32 = part.split(' ').next().unwrap().parse().unwrap();
    let rows = records.iter().map(|(what, quote, row)| {
        let mut record = json!({"values": {"What": what}, "quote": quote});
        if let Some(row) = row {
            record["row"] = (*row).into();
        }
        record
    });
    let rows: Vec<Value> = rows.collect();
    give(
        folder,
        vec![json!({"found": "Duties", "part": part, "rows": rows})],
    )
}

#[gpui_kit::test]
#[cfg_attr(windows, ignore = "the assistant is a shell script")]
fn records_are_found_in_documents_and_found_again(cx: &mut TestAppContext) {
    let mut office = Office::open(cx, 2);
    let before = office.desk.text();
    // The table with the documents is what is read.
    office.desk.select("Contracts!B2");
    office.desk.run(Command::FindRows);
    office.desk.write("Every duty");
    office.desk.keys("enter");
    let columns = office.requests(1).remove(0);
    let asked = call(&columns, "ask", json!({}));
    assert!(asked.contains("Every duty, in [Contracts]"), "{asked}");
    let said = give(
        &columns,
        vec![json!({"name": "Duties", "columns": ["Paper {file}"]})],
    );
    assert!(said.contains("name only what a document says"), "{said}");
    give(
        &columns,
        vec![json!({"name": "Duties", "columns": ["What"]})],
    );
    end(&columns, None);

    // One of the two parts says nothing, and is read once more.
    let folders = office.requests(3);
    let first = |folder: &PathBuf| call(folder, "ask", json!({})).contains("Contract 1.");
    let (one, two) = match first(&folders[1]) {
        true => (&folders[1], &folders[2]),
        false => (&folders[2], &folders[1]),
    };
    end(one, None);
    let said = found(two, &[("Law", "Spanish law governs it.", None)]);
    assert!(said.contains("is not in this part"), "{said}");
    found(two, &[("Obey 2", "English law governs it.", None)]);
    end(two, None);
    let again = office.requests(4).remove(3);
    assert!(first(&again));
    let edit = give(&again, vec![json!({"set": "Duties!A1", "to": "x"})]);
    assert!(edit.contains("only what you found"), "{edit}");
    assert!(!office.desk.text().contains("Obey"));
    found(
        &again,
        &[
            ("Be the first", "Contract 1.", None),
            ("Obey 1", "English law governs it.", None),
        ],
    );
    end(&again, None);
    office.until("the end", Office::is_over);
    let table = "\n::: table Duties\n? Every duty, in [Contracts]\nWhat\n\n\
        | Be the first\n| Obey 1\n| Obey 2\n:::\n";
    let text = office.desk.text();
    assert!(text.ends_with(table), "{text}");
    office.desk.run(Command::Undo);
    assert_eq!(office.desk.text(), before);
    office.desk.run(Command::Redo);
    assert_eq!(office.desk.text(), text);

    // Another document: only a person changes the table.
    let paper = office.desk.path("papers/01.txt");
    std::fs::write(
        paper,
        "Contract 1.\nIrish law governs it.\nThe client pays each month.\n",
    )
    .unwrap();
    office
        .desk
        .view(|view, _, cx| view.read_documents(true, cx));
    let id = office
        .desk
        .view(|view, _, _| view.book.doc().named("Duties").unwrap().id);
    office.until("it is out of date", |office| {
        office.desk.view(|view, _, _| {
            let there = view.records_of(id).unwrap();
            there.state == sheet_core::Searched::OutOfDate
        })
    });
    office
        .desk
        .view(|view, window, cx| view.find_records(id, window, cx));
    let folders = office.requests(6).split_off(4);
    for folder in &folders {
        let said = match first(folder) {
            true => found(
                folder,
                &[
                    ("Be the first", "Contract 1.", Some(2)),
                    ("Obey Ireland", "Irish law governs it.", Some(3)),
                    ("Pay", "The client pays each month.", None),
                ],
            ),
            false => found(folder, &[("Obey 2", "English law governs it.", Some(4))]),
        };
        assert!(said.contains("taken"), "{said}");
        end(folder, None);
    }
    office.until("the end", Office::is_over);
    assert_eq!(office.desk.text(), text);
    let open = |office: &mut Office| {
        office.desk.view(|view, _, _| {
            let rows = view.found_of(id).unwrap().rows.iter();
            let open = rows.filter(|row| row.is_open());
            open.map(|row| (row.row, row.now.as_ref().unwrap_or(&row.find).clone()))
                .collect::<Vec<_>>()
        })
    };
    let suggested = open(&mut office);
    assert_eq!(suggested.len(), 2, "{suggested:?}");
    for of in suggested {
        let decision = match of.0 {
            Some(_) => Decision::Change,
            None => Decision::Add,
        };
        office
            .desk
            .view(|view, window, cx| view.decide(id, of, decision, window, cx));
    }
    office.until("it is added", |office| open(office).is_empty());
    // It stands where its document has it.
    let text = office.desk.text();
    let rows = "\n| Be the first\n| Obey Ireland\n| Pay\n| Obey 2\n:::\n";
    assert!(text.ends_with(rows), "{text}");
    office.desk.select("Duties!A2");
    assert!(office.desk.view(|view, _, _| view.can_confirm()));
    office.desk.run(Command::ConfirmAnswer);
    assert_eq!(office.desk.at(), "Duties!A5 Obey 2");
    let sign = office.desk.view(|view, _, _| view.row_sign(id, 2));
    assert_eq!(sign, Some(Sign::Confirmed));
}
