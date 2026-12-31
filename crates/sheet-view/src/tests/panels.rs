//! What one does in the panels beside the page, and what a new sheet starts with.
use gpui_kit::TestAppContext;
use sheet_core::Book;

use super::{Desk, SELLERS, one_sheet};
use crate::{Command, Panel};

#[gpui_kit::test]
fn a_comment_stays_with_its_cell(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!B3");
    desk.run(Command::NewComment);
    desk.write("Is this right?");
    desk.keys(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    // The text of the tab stays as it was, and the caret goes back to the cell.
    assert_eq!(desk.text(), SELLERS);
    assert_eq!(desk.at(), "Sellers!B3 6000");
    assert!(desk.with(|host, _, _| host.panel == Some(Panel::Comments)));
    desk.select("Sellers!A1");
    desk.run(Command::InsertRowAbove);
    let threads = |desk: &mut Desk| {
        desk.view(|view, _, _| {
            let threads = view.book.files().unwrap()[0].comments.clone();
            let threads = threads.iter().map(|thread| {
                let anchor = serde_json::to_string(&thread.anchor).unwrap();
                format!("{anchor} {}", thread.comments[0].text)
            });
            threads.collect::<Vec<_>>()
        })
    };
    assert_eq!(
        threads(&mut desk),
        [r#"{"section":"Sellers","cells":"B4"} Is this right?"#]
    );
    // From one comment to the next, in the order of the page, and around.
    desk.select("Terms!B1");
    desk.run(Command::NewComment);
    desk.write("Per share?");
    desk.keys(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    for (command, place) in [
        (Command::NextComment, "Sellers!B4 6000"),
        (Command::NextComment, "Terms!B1 12.5"),
        (Command::PreviousComment, "Sellers!B4 6000"),
        (Command::PreviousComment, "Terms!B1 12.5"),
    ] {
        desk.run(command);
        assert_eq!(desk.at(), place, "{command:?}");
    }
    desk.run(Command::DeleteRows);
    desk.select("Sellers!B4");
    desk.run(Command::DeleteRows);
    assert_eq!(threads(&mut desk), [""; 0]);
}

/// Words of the second of two texts, in a file with the line ends of Windows.
#[gpui_kit::test]
fn a_comment_stays_with_its_words(cx: &mut TestAppContext) {
    let text = SELLERS.replace("What the payments", "So far.\n\nWhat the payments");
    let text = text.replace('\n', "\r\n");
    let mut desk = Desk::open(cx, &text);
    desk.view(|view, window, cx| {
        let words = view.book.doc().tabs[0].sections().last().unwrap().words();
        let at = words.unwrap().find("payments are").unwrap();
        view.show_words(6, at..at + "payments are".len(), window, cx);
    });
    desk.run(Command::NewComment);
    desk.write("Which?");
    desk.keys(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    assert_eq!(desk.text(), text);
    // What is before it grows, and the comment is about the same words.
    desk.select("Terms!B1");
    desk.write("1234567");
    desk.keys("enter");
    let changed = text.replace("share | 12.5", "share | 1234567");
    assert_eq!(desk.text(), changed);
    desk.view(|view, _, _| {
        let file = &view.book.files().unwrap()[0];
        let sheet_format::Anchor::Text { text: words } = &file.comments[0].anchor else {
            panic!("{:?}", file.comments[0]);
        };
        let there = words.resolve(&changed).unwrap();
        assert_eq!(
            (&changed[there], &*words.quote),
            ("payments are", "payments are")
        );
    });
}

/// Someone added a row in the text, and says in the panel that it is right.
#[gpui_kit::test]
fn the_size_of_a_grid_is_said_to_be_right(cx: &mut TestAppContext) {
    let text = "::: grid Sellers {rows=1 columns=1}\n| 1\n| 2\n:::\n";
    let mut desk = Desk::open(cx, text);
    desk.show(Panel::Checks);
    let count = |desk: &mut Desk| desk.view(|view, _, _| view.book.findings().len());
    assert_eq!(count(&mut desk), 1);
    desk.click(("accept-size", 0usize));
    assert_eq!(count(&mut desk), 0);
    assert_eq!(desk.text(), text.replace("rows=1", "rows=2"));
    desk.view(|view, window, cx| view.undo(false, window, cx));
    assert_eq!((count(&mut desk), desk.text()), (1, text.into()));
}

#[gpui_kit::test]
fn a_name_is_changed_and_taken_away_in_the_list(cx: &mut TestAppContext) {
    let text = "::: grid A {rows=2 columns=2}\nname Rate = B1\n\n| 1 | 0.2\n| =Rate*2\n:::\n";
    let mut desk = Desk::open(cx, text);
    desk.show(Panel::Names);
    desk.click(("name", 0usize));
    assert_eq!(desk.at(), "A!B1 0.2");
    desk.click(("name-change", 0usize));
    desk.keys(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    desk.write("tax");
    desk.keys("enter");
    let changed = text.replace("Rate", "tax");
    assert_eq!(desk.text(), changed);
    desk.click(("name-delete", 0usize));
    // What uses it says so.
    assert_eq!(desk.text(), changed.replace("name tax = B1\n\n", ""));
    desk.run(Command::Undo);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), text);
}

#[test]
fn every_template_starts_with_nothing_wrong() {
    for template in crate::templates() {
        let mut book = Book::open(&one_sheet(&template.value.text).tabs);
        assert_eq!(book.text(0).unwrap(), template.value.text);
        assert_eq!(book.findings(), [], "{}", template.name);
    }
}

/// The dictionary of the system is not there in a test, so that it is told which words are wrong.
#[gpui_kit::test]
fn the_spelling_of_all_cells_is_beside_the_page(cx: &mut TestAppContext) {
    let text = "::: grid Costs {rows=5 columns=2}\n\n\
        | Recieved goods | 3\n| goods recieved, recieved | 4\n| Recieved | =\"wrongg\"\n\
        | Goods | wrongg\n:::\n\n\
        ::: table Clients\nName\nStatuss\nSort {choice=\"wrongg, Open\"}\n\n\
        | recieved | Open | wrongg\n:::\n";
    let mut desk = Desk::open(cx, text);
    desk.with(|_, _, cx| {
        cx.global_mut::<crate::Look>().spelling = Some(folio_editor::SpellingOptions {
            check: true,
            ignore: "Ignore".into(),
            learn: "Learn".into(),
            cut: "Cut".into(),
            copy: "Copy".into(),
            paste: "Paste".into(),
        });
    });
    for (text, words) in [
        ("Recieved goods", &["Recieved"][..]),
        ("goods recieved, recieved", &["recieved", "recieved"]),
        ("Recieved", &["Recieved"]),
        ("wrongg", &["wrongg"]),
        ("Statuss", &["Statuss"]),
        ("recieved", &["recieved"]),
    ] {
        desk.view(|view, _, _| view.know_spelling(text, words));
    }
    desk.show(Panel::Checks);
    desk.wait(3);
    let found = |desk: &mut Desk| desk.view(|view, _, _| view.misspelled());
    // Not what a formula says, or what one chooses.
    let all = [
        ("Recieved", "Costs!A1 Costs!A3"),
        ("recieved", "Costs!A2 Clients!A2"),
        ("wrongg", "Costs!B4"),
        ("Statuss", "Clients!B1"),
    ];
    let all = all.map(|(word, places)| (word.to_owned(), places.to_owned()));
    assert_eq!(found(&mut desk), all);
    // A click goes to one after the other, and what one chooses is written in all of them.
    desk.click(("misspelled", 1usize));
    assert_eq!(desk.at(), "Costs!A2 goods recieved, recieved");
    desk.click(("misspelled", 1usize));
    assert_eq!(desk.at(), "Clients!A2 recieved");
    desk.view(|view, _, cx| view.replace_misspelled(1, "received", cx));
    let changed = text
        .replace("goods recieved, recieved", "goods received, received")
        .replace("| recieved | Open", "| received | Open");
    assert_eq!(desk.text(), changed);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), text);
    desk.run(Command::Redo);
    desk.wait(3);
    assert_eq!(found(&mut desk).len(), 3);
}
