//! A report that is a text which an AI writes.
use gpui_kit::TestAppContext;

use super::Desk;
use crate::commands::Command;

const BOOK: &str = "\
::: table Payments
Who
Amount {number}

| Alder | 1500
| Birch | 576
:::

::: report Note
? Who owes most, from [Payments]?
---
Alder owes **£1,500**.
:::

The end.
";

/// The lines of the report after its question.
fn note(desk: &mut Desk) -> String {
    let text = desk.text();
    let start = text.find("from [Payments]?\n").expect("the question") + 17;
    let end = start + text[start..].find("\n:::\n").expect("the end");
    text[start..end].into()
}

#[gpui_kit::test]
fn one_writes_in_the_text_of_a_report(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BOOK);
    assert_eq!(desk.text(), BOOK);
    desk.view(|view, window, cx| {
        let id = view.book.doc().named("Note").unwrap().id;
        view.select_section(id, window, cx);
    });
    desk.draw();
    // Nothing that is for cells does something to it.
    use Command::*;
    for command in [
        Bold, ClearCells, AsMoney, DeleteRows, SortUp, Merge, AutoSum, Hide,
    ] {
        desk.run(command);
        assert_eq!(desk.text(), BOOK, "{command:?}");
    }
    desk.write("x");
    assert_eq!(desk.text(), BOOK);
    assert!(desk.notice().unwrap().contains("press Enter"));

    desk.keys("enter");
    desk.write(" Now");
    assert_eq!(note(&mut desk), "---\nAlder owes **£1,500**. Now");
    // What the file cannot have on a line of its own is kept safe in it.
    desk.keys("enter");
    desk.write(":::");
    let written = "---\nAlder owes **£1,500**. Now\n\\:::";
    assert_eq!(note(&mut desk), written);
    let whole = desk.text();
    assert_eq!(whole, BOOK.replace("---\nAlder owes **£1,500**.", written));
    desk.run(Undo);
    assert_eq!(desk.text(), BOOK);
    desk.run(Redo);
    assert_eq!(desk.text(), whole);
    let shown = |view: &mut crate::book_view::BookView, cx: &gpui_kit::App| {
        let editors = view.editors();
        let mut texts = editors
            .iter()
            .map(|editor| String::from_utf8(editor.read(cx).bytes()).unwrap());
        texts.any(|text| text == "Alder owes **£1,500**. Now\n:::")
    };
    assert!(desk.view(|view, _, cx| shown(view, cx)));
}

#[gpui_kit::test]
fn a_text_is_found_and_replaced(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BOOK);
    desk.look_for("Alder", true);
    desk.view(|view, window, cx| view.replace_all("Ash", window, cx));
    desk.draw();
    let after = BOOK.replace("Alder", "Ash");
    assert_eq!(desk.text(), after);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), BOOK);
}

#[gpui_kit::test]
fn a_report_is_made_by_choosing(cx: &mut TestAppContext) {
    let text = "::: table Sales\nClient\nDay {date}\nTotal {number}\n\n\
        | Ana | 2026-01-05 | 10\n| Ben | 2026-02-07 | 20\n| Ana | 2026-02-09 | 5\n:::\n";
    let mut desk = Desk::open(cx, text);
    desk.run(Command::InsertReport);
    let report = |lines: &str, total: &str| {
        format!(
            "{text}\n::: report Report\n{total}select Client, sum(Total) as Total\nfrom Sales\n{lines}group by Client\n:::\n"
        )
    };
    assert_eq!(desk.text(), report("", ""));
    desk.show(crate::Panel::Report);
    desk.click(("report-totals", 0usize));
    assert_eq!(desk.text(), report("", "totals below\n\n"));
    let with_total = desk.text();

    // A double click on a number shows the records behind it.
    desk.select("Report!B2");
    let place = desk.view(|view, _, _| view.active().unwrap());
    assert!(desk.view(move |view, window, cx| view.show_behind(place, window, cx)));
    let behind = "\n::: report Behind Report\nselect *\nfrom Sales\nwhere Client in ('Ana')\n:::\n";
    assert_eq!(desk.text(), with_total.clone() + behind);
    assert_eq!(desk.at(), "'Behind Report'!A1 Client");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), with_total);

    // It comes out in words, and as a table again.
    desk.select("Report!A1");
    desk.click(("report-way", 1usize));
    let words = "\n::: report Report\n\
        ? Say in three sentences what matters most in [Sales].\n:::\n";
    assert_eq!(desk.text(), format!("{text}{words}"));
    desk.click(("report-way", 2usize));
    assert_eq!(desk.text(), report("", ""));
    desk.click("report-done");
    assert_eq!(desk.text(), report("", ""));
    desk.click(("report-way", 0usize));
    assert_eq!(desk.text(), report("", ""));
}

#[gpui_kit::test]
fn filter_buttons_go_on_and_off(cx: &mut TestAppContext) {
    let text = "::: table Sales\nInvoice\nClient\nTotal {number}\n\n\
        | 1a | Ana | 10\n| 2b | Ben | 20\n| 3c | Ana | 5\n:::\n\n\
        ::: report Report\nselect sum(Total) as Total\nfrom Sales\n:::\n";
    let mut desk = Desk::open(cx, text);
    desk.run(Command::InsertButtons);
    let (sales, report) = text.split_once("\n::: report").unwrap();
    let with =
        |lines: &str| format!("{sales}\n::: buttons Filter\n{lines}:::\n\n::: report{report}");
    // The column with the fewest things to choose from.
    assert_eq!(desk.text(), with("Sales[Client]\n"));
    let total = |desk: &mut Desk| desk.view(|view, _, _| view.book.query("select * from Report"));
    desk.click("button-0-1");
    assert_eq!(desk.text(), with("Sales[Client] = \"Ben\"\n"));
    assert_eq!(
        total(&mut desk).unwrap().rows[0][0],
        sheet_format::Input::Number(20., None)
    );
    desk.click("button-0-1");
    assert_eq!(desk.text(), with("Sales[Client]\n"));
    // All of them is the same as no choice.
    desk.click("button-0-0");
    assert_eq!(desk.text(), with("Sales[Client] = \"Ana\"\n"));
    desk.click("button-0-1");
    assert_eq!(desk.text(), with("Sales[Client]\n"));
    desk.run(Command::Undo);
    assert_eq!(desk.text(), with("Sales[Client] = \"Ana\"\n"));
    desk.click(("buttons-all", 0usize));
    assert_eq!(desk.text(), with("Sales[Client]\n"));
}
