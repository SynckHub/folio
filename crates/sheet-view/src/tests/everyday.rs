use folio_editor::{ClipboardHtml, ClipboardRichText, RichText};
use gpui_kit::{
    AppContext as _, ClipboardItem, Pixels, Point, TestAppContext, point, px,
    test::TestWindowExt as _,
};

use sheet_format::Attribute;

use super::{Book, BookView, Desk, SELLERS, one_sheet};
use crate::{ClipboardCells, book_view::paste::ExcelCells, commands::Command};

#[gpui_kit::test]
fn a_book_that_is_only_opened_stays_as_it_is(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!B2:C3");
    desk.keys("down right tab shift-tab");
    assert_eq!(desk.text(), SELLERS);
}

#[gpui_kit::test]
fn what_is_typed_is_the_only_change(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!B2");
    desk.write("5,000");
    desk.keys("enter");
    assert_eq!(
        desk.text(),
        SELLERS.replace("| Anna Ruiz | 4000", "| Anna Ruiz | 5,000")
    );
    assert_eq!(desk.at(), "Sellers!B3 6000");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
    assert_eq!(desk.at(), "Sellers!B2 4000");
    desk.run(Command::Redo);
    assert_eq!(
        desk.text(),
        SELLERS.replace("| Anna Ruiz | 4000", "| Anna Ruiz | 5,000")
    );
    // Escape leaves it as it was.
    desk.write("7");
    desk.keys("escape");
    assert_eq!(
        desk.text(),
        SELLERS.replace("| Anna Ruiz | 4000", "| Anna Ruiz | 5,000")
    );
}

#[gpui_kit::test]
fn cells_and_texts_are_found_and_replaced_as_one_step(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.look_for("payment", false);
    // The two texts and the cell, in the order of the page.
    assert_eq!(desk.at(), "Sellers!C1 Payment");
    desk.look_for("payment", true);
    desk.view(|view, window, cx| view.replace_all("$1 fee", window, cx));
    let replaced = SELLERS
        .replace("Payments to", "$1 fees to")
        .replace("| Payment", "| $1 fee")
        .replace("payments are", "$1 fees are");
    assert_eq!(desk.text(), replaced);
    assert_eq!(desk.notice().as_deref(), Some("Replaced 3."));
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
    desk.run(Command::Redo);
    assert_eq!(desk.text(), replaced);
}

#[gpui_kit::test]
fn a_replacement_goes_into_formulas(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.look_for("SUM(B2", true);
    desk.view(|view, window, cx| view.replace_all("MAX(B2", window, cx));
    assert_eq!(desk.text(), SELLERS.replace("=SUM(B2:B3)", "=MAX(B2:B3)"));
}

#[gpui_kit::test]
fn cells_are_copied_as_text_and_pasted_from_it(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!A2:B3");
    desk.run(Command::Copy);
    assert_eq!(desk.copied(), "Anna Ruiz\t4000\nBen Cole\t6000");
    desk.copy(ClipboardItem::new_string(
        "Carla Diaz\t1,500\nDan Yu\t10%".into(),
    ));
    desk.select("Sellers!A2");
    desk.run(Command::Paste);
    let pasted = SELLERS
        .replace("| Anna Ruiz | 4000", "| Carla Diaz | 1,500")
        .replace("| Ben Cole | 6000", "| Dan Yu | 10%");
    assert_eq!(desk.text(), pasted);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
}

#[gpui_kit::test]
fn cells_of_excel_come_with_their_looks(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, "::: grid A {rows=3 columns=2}\n:::\n");
    desk.cx.update(|cx| {
        cx.set_global(ClipboardRichText(|| {
            Some(RichText::html(
                "<table><tr><td style=\"font-weight:700\">Rent</td>\
                 <td style='mso-number-format:\"0\\.0%\"' x:num=\"0.1234\">12.3%</td></tr></table>",
            ))
        }));
    });
    desk.copy(ClipboardItem::new_string("Rent\t12.3%".into()));
    desk.select("A!A2");
    desk.run(Command::Paste);
    assert_eq!(
        desk.text(),
        "::: grid A {rows=3 columns=2}\nA2 {bold}\nB2 {format=\"0.0%\"}\n\n|\n| Rent | 0.1234\n:::\n"
    );
}

#[gpui_kit::test]
fn what_was_pasted_can_be_pasted_another_way(cx: &mut TestAppContext) {
    let text = "::: grid A {rows=2 columns=5}\nA1 {fill=yellow}\n\n| 2 | =A1*3\n| 4 | =A2*3\n:::\n";
    let mut desk = Desk::open(cx, text);
    desk.select("A!A1:B1");
    desk.run(Command::Copy);
    desk.select("A!D2");
    desk.run(Command::Paste);
    let said = |desk: &mut Desk| {
        desk.view(|view, _, _| {
            let (id, ..) = view.active().unwrap();
            let look = view.book.look(id, 2, 4).get(Attribute::Fill).is_some();
            let cells = [(2, 4), (2, 5), (3, 4)];
            let cells = cells.map(|(row, column)| view.book.input(id, row, column).write());
            (cells.join(" "), look)
        })
    };
    assert_eq!(said(&mut desk), ("2 =D2*3 ".into(), true));
    for (way, cells, has_look) in [
        (Command::PasteValues, "2 6 ", false),
        (Command::PasteLinks, "=A1 =B1 ", false),
        (Command::PasteTurned, "2  =D2*3", true),
        (Command::PasteLooks, "  ", true),
    ] {
        let how = way.paste().unwrap();
        desk.view(|view, window, cx| view.paste_again(how, false, window, cx));
        assert_eq!(said(&mut desk), (cells.into(), has_look), "{way:?}");
    }
    // All of them were one step.
    desk.run(Command::Undo);
    assert_eq!(desk.text(), text);

    // In the box, with the keys that Excel has: values, and added to what is there.
    desk.select("A!A2");
    desk.run(Command::PasteSpecial);
    desk.keys("v d enter");
    let there = desk.view(|view, _, _| {
        let (id, ..) = view.active().unwrap();
        [1, 2].map(|column| view.book.input(id, 2, column).write())
    });
    assert_eq!(there, ["6", "=A2*3+6"]);
}

#[gpui_kit::test]
fn a_sheet_of_excel_can_bring_the_others_that_it_needs(cx: &mut TestAppContext) {
    let sheet = |name: &str, rows: &str| sheet_format::TabFile {
        name: name.into(),
        text: format!("::: grid {name} {{rows=2 columns=2}}\n{rows}:::\n"),
        ..Default::default()
    };
    let mut book = sheet_core::Book::open(&[
        sheet("Model", "| 100 | =A1*Inputs!A1\n| =B1\n"),
        sheet("Inputs", "| 0.5 | =Model!A2\n"),
        sheet("Apart", "| 1\n"),
    ]);
    let id = book.doc().named("Model").unwrap().id;
    let mut clip = book
        .copy_outside(id, sheet_format::Cells::parse("A1:B2").unwrap())
        .unwrap();
    clip.whole = (true, true);
    let excel = sheet_excel::FromExcel {
        clip,
        files: book.files().unwrap(),
        book,
        pictures: Vec::new(),
    };
    let embedded = || shell::clipboard::Embedded {
        file: Vec::new(),
        about: Vec::new(),
    };
    // Into a sheet that has nothing yet.
    let mut desk = Desk::open(cx, "");
    desk.cx.update(|cx| {
        cx.set_global(ClipboardCells(|| {
            Some(shell::clipboard::Embedded {
                file: Vec::new(),
                about: Vec::new(),
            })
        }));
        cx.set_global(ExcelCells(embedded(), std::rc::Rc::new(excel)));
    });
    desk.run(Command::Paste);
    assert!(
        desk.text().contains("| 100 | 50\n| =B1\n"),
        "{}",
        desk.text()
    );
    assert_eq!(
        desk.notice().as_deref(),
        Some("1 formula came as its value, because it reads Inputs, which is not here.")
    );
    desk.view(|view, window, cx| view.paste_again(Default::default(), true, window, cx));
    assert!(desk.text().contains("::: grid Model "), "{}", desk.text());
    assert!(
        desk.text().contains("| 100 | =A1*Inputs!A1\n| =B1\n"),
        "{}",
        desk.text()
    );
    let others = desk.view(|view, _, _| {
        let tabs = &view.book.doc().tabs;
        let id = view.book.doc().named("Inputs").unwrap().id;
        (
            tabs.len(),
            view.book.input(id, 1, 2).write(),
            view.book.value(id, 1, 2).write(),
        )
    });
    assert_eq!(others, (2, "=Model!A2".into(), "50".into()));
}

#[gpui_kit::test]
fn a_copy_brings_a_table_for_other_programs(cx: &mut TestAppContext) {
    use std::sync::Mutex;
    static WRITTEN: Mutex<String> = Mutex::new(String::new());
    let mut desk = Desk::open(cx, SELLERS);
    desk.cx.update(|cx| {
        cx.set_global(ClipboardHtml(|html| {
            *WRITTEN.lock().unwrap() = html.into();
        }));
    });
    desk.select("Sellers!B2:C2");
    desk.run(Command::Copy);
    let html = WRITTEN.lock().unwrap().clone();
    assert!(html.contains("<td x:num=\"4000\">4000</td>"), "{html}");
    assert!(
        html.contains(" x:num=\"50000\" ") && html.contains(">£50,000.00</td>"),
        "{html}"
    );
}

/// The middle of a cell on the screen.
pub(super) fn middle(desk: &mut Desk, row: u32, column: u32) -> Point<Pixels> {
    desk.view(|view, _, _| {
        let (id, ..) = view.active().expect("a cell");
        view.cell_rect(id, (row, column))
            .expect("it is shown")
            .center()
    })
}

pub(super) fn click(desk: &mut Desk, row: u32, column: u32) {
    let at = middle(desk, row, column);
    let window = desk.window;
    let mut cx = gpui_kit::VisualTestContext::from_window(window, desk.cx);
    cx.simulate_click(at, Default::default());
    desk.draw();
}

const SMALL: &str = "::: grid Small {rows=2 columns=2}\n| 1 | 2\n| 3 | 4\n:::\n";

#[gpui_kit::test]
fn one_writes_far_after_the_end_of_a_grid(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SMALL);
    // To look there changes nothing.
    click(&mut desk, 12, 7);
    assert_eq!(desk.at(), "Small!G12 ");
    assert_eq!(desk.text(), SMALL);
    desk.write("9");
    desk.keys("enter");
    let far = format!(
        "::: grid Small {{rows=12 columns=7}}\n| 1 | 2\n| 3 | 4\n{}| | | | | | | 9\n:::\n",
        "|\n".repeat(9)
    );
    assert_eq!(desk.text(), far);
    assert_eq!(desk.at(), "Small!G13 ");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SMALL);
    assert_eq!(desk.at(), "Small!G12 ");
    desk.run(Command::Redo);
    assert_eq!(desk.text(), far);
}

#[gpui_kit::test]
fn arrows_and_looks_go_on_after_the_end_of_a_grid(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SMALL);
    desk.keys("right right right right down down down");
    assert_eq!(desk.at(), "Small!E4 ");
    desk.keys("shift-right shift-down");
    assert_eq!(desk.text(), SMALL);
    desk.run(Command::Bold);
    let bold = SMALL.replace("rows=2 columns=2}\n", "rows=5 columns=6}\nE4:F5 {bold}\n\n");
    assert_eq!(desk.text(), bold);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SMALL);
    // Nothing is there to empty, to copy or to delete.
    for command in [
        Command::ClearCells,
        Command::DeleteRows,
        Command::DeleteColumns,
    ] {
        desk.run(command);
        assert_eq!(desk.text(), SMALL, "{command:?}");
    }
}

#[gpui_kit::test]
fn what_stands_under_a_grid_stays_there(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Terms!A2");
    desk.keys("down down down");
    assert_eq!(desk.at(), "Terms!A5 ");
    assert_eq!(desk.text(), SELLERS);
    desk.select("Terms!D9");
    desk.write("x");
    desk.keys("enter");
    assert!(desk.text().contains("Terms {rows=9 columns=4}"));
    assert!(
        desk.text()
            .ends_with(&SELLERS[SELLERS.find("::: grid Sellers").unwrap()..])
    );
}

/// Where a cell of any section is on the screen.
fn place(desk: &mut Desk, section: &str, row: u32, column: u32) -> gpui_kit::Bounds<Pixels> {
    desk.view(|view, _, _| {
        let id = view.book.doc().named(section).expect("a section").id;
        view.cell_rect(id, (row, column)).expect("it is shown")
    })
}

fn click_at(desk: &mut Desk, at: Point<Pixels>) {
    let window = desk.window;
    let mut cx = gpui_kit::VisualTestContext::from_window(window, desk.cx);
    cx.simulate_click(at, Default::default());
    desk.draw();
}

const TWO: &str = "::: grid Small {rows=2 columns=2}\n| 1 | 2\n| 3 | 4\n:::\n\n\
                   ::: grid Under {rows=2 columns=1}\n| 5\n| 6\n:::\n";

#[gpui_kit::test]
fn a_grid_goes_back_to_its_end_when_that_is_emptied(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TWO);
    for command in [Command::ClearCells, Command::Cut] {
        desk.select("Small!A32");
        desk.write("$4");
        desk.keys("enter up");
        let far = desk.text();
        assert!(far.contains("Small {rows=32 columns=2}"), "{far}");
        assert_eq!(desk.at(), "Small!A32 $4");
        if command == Command::Cut {
            // What was cut goes to another place.
            desk.run(command);
            desk.select("Under!A1");
            desk.run(Command::Paste);
            assert_eq!(desk.text(), TWO.replace("| 5", "| $4"));
        } else {
            desk.run(command);
            assert_eq!(desk.text(), TWO);
            assert_eq!(desk.at(), "Small!A32 ");
        }
        let after = desk.text();
        desk.run(Command::Undo);
        assert_eq!(desk.text(), far);
        desk.run(Command::Redo);
        assert_eq!(desk.text(), after);
        desk.run(Command::Undo);
        desk.run(Command::Undo);
        assert_eq!(desk.text(), TWO);
    }
    // A look after the end and back again.
    desk.select("Small!D9");
    desk.run(Command::Bold);
    assert!(desk.text().contains("Small {rows=9 columns=4}"));
    desk.run(Command::Bold);
    assert_eq!(desk.text(), TWO);
}

#[gpui_kit::test]
fn cells_go_to_another_workbook_and_leave_its_own_alone(cx: &mut TestAppContext) {
    let grid = |cells: &str| format!("::: grid Small {{rows=2 columns=2}}\n{cells}:::\n");
    let source = grid("| 1 | =A1*2\n| 3 | 4\n");
    let mut desk = Desk::open(cx, &source);
    for command in [Command::Copy, Command::Cut] {
        desk.select("Small!A1:B1");
        desk.run(command);
        let first = desk.with(|host, window, cx| {
            let book = Book::open(&one_sheet(&grid("| 7 | 8\n| 9\n")).tabs);
            let other = cx.new(|cx| BookView::new(book, window, cx));
            std::mem::replace(&mut host.view, other)
        });
        desk.draw();
        desk.select("Small!A2");
        desk.run(Command::Paste);
        assert_eq!(desk.text(), grid("| 7 | 8\n| 1 | =A2*2\n"), "{command:?}");
        desk.with(|host, _, _| host.view = first);
        assert_eq!(desk.text(), source);
    }
}

#[gpui_kit::test]
fn some_empty_rows_are_always_seen_under_the_grid(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TWO);
    let row = gpui_kit::px(25.);
    let end = |desk: &mut Desk| place(desk, "Small", 1, 1).top() + row * 7.;
    desk.select("Small!A1");
    let under = place(&mut desk, "Under", 1, 1);
    assert!(under.top() > end(&mut desk));
    // A click on one of them brings no more.
    for at in 3..=6 {
        click(&mut desk, at, 1);
        assert_eq!(place(&mut desk, "Under", 1, 1), under);
    }
    // Whoever goes down to the last one gets one more at a time.
    for more in 1..=6 {
        desk.keys("down");
        let later = place(&mut desk, "Under", 1, 1);
        assert_eq!(later.top(), under.top() + row * more as f32);
    }
    assert_eq!(desk.at(), "Small!A12 ");
    assert_eq!(desk.text(), TWO);
    // What one clicks under it does not go away from the pointer.
    let at = place(&mut desk, "Under", 2, 1);
    click_at(&mut desk, at.center());
    assert_eq!(desk.at(), "Under!A2 6");
    assert_eq!(place(&mut desk, "Under", 2, 1), at);
    // Nor what is above it.
    let at = place(&mut desk, "Small", 2, 2);
    click_at(&mut desk, at.center());
    assert_eq!(desk.at(), "Small!B2 4");
    assert_eq!(place(&mut desk, "Small", 2, 2), at);
    assert_eq!(place(&mut desk, "Under", 1, 1), under);
}

#[gpui_kit::test]
fn a_sensitivity_table_says_where_its_numbers_come_from(cx: &mut TestAppContext) {
    let table = "::: grid Loan {rows=5 columns=2}\nname Rate = B2\nvary B4:B5 {down=Rate}\n\n\
                 | Amount | 1000\n| Rate | 5%\n| =B1*B2\n| 4%\n| 6%\n:::\n";
    let mut desk = Desk::open(cx, table);
    desk.select("Loan!B5");
    let text = desk.view(|view, _, _| view.trial_text());
    assert_eq!(text.as_deref(), Some("=B1*B2 with Rate = 6%"));
    desk.write("7");
    assert!(desk.notice().unwrap().starts_with("A sensitivity table"));
    assert_eq!(desk.text(), table);

    desk.select("Loan!A5");
    assert_eq!(desk.view(|view, _, _| view.trial_text()), None);
    desk.write("8%");
    desk.keys("enter");
    desk.select("Loan!B5");
    let text = desk.view(|view, _, _| view.trial_text());
    assert_eq!(text.as_deref(), Some("=B1*B2 with Rate = 8%"));
}

/// Where something of the window that has a name is.
pub(super) fn part(desk: &mut Desk, id: &'static str) -> gpui_kit::Bounds<Pixels> {
    let shown = desk
        .cx
        .update_window(desk.window, |_, window, _| window.find(id).bounds());
    shown.expect("it is shown")
}

pub(super) fn typing(desk: &mut Desk) -> Option<String> {
    desk.view(|view, window, cx| view.is_typing().then(|| view.bar_text(window, cx)))
}

#[gpui_kit::test]
fn what_is_written_covers_no_other_cell(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!C4");
    let cell = place(&mut desk, "Sellers", 4, 3);
    desk.keys("f2");
    desk.write("+1000000+2000000+3000000");
    let text = "=SUM(C2:C3)+1000000+2000000+3000000";
    assert_eq!(typing(&mut desk).as_deref(), Some(text));
    let shown = desk.view(|view, _, _| view.typing_bounds()).unwrap();
    assert_eq!(shown.size.width, cell.size.width + px(1.));
    assert_eq!(shown.size.height, cell.size.height + px(1.));
    desk.keys("escape");
    assert_eq!(desk.text(), SELLERS);

    // One writes where one clicks in the bar.
    let bar = part(&mut desk, "formula");
    click_at(&mut desk, bar.origin + point(px(1.), px(8.)));
    desk.keys("delete delete delete delete");
    desk.write("=MAX");
    desk.keys("enter");
    assert_eq!(desk.text(), SELLERS.replace("=SUM(C2:C3)", "=MAX(C2:C3)"));
}

#[gpui_kit::test]
fn a_click_on_a_text_ends_what_one_writes_in_a_cell(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Terms!B1");
    let text = desk.beside(0) + point(px(80.), px(28.));
    for change in [None, Some("13")] {
        let cell = place(&mut desk, "Terms", 1, 2).center();
        click_at(&mut desk, cell);
        desk.keys("f2");
        if let Some(change) = change {
            desk.keys("backspace backspace backspace backspace");
            desk.write(change);
        }
        assert!(typing(&mut desk).is_some());
        click_at(&mut desk, text);
        assert_eq!(typing(&mut desk), None);
        // The caret is in the text, and the bar has nothing of the cell.
        let (in_text, bar) = desk.view(|view, window, cx| {
            let in_text = view.focused_text(window, cx).is_some();
            (in_text, view.bar_text(window, cx))
        });
        assert!(in_text);
        assert_eq!(bar, "");
    }
    let changed = SELLERS.replace("share | 12.5", "share | 13");
    assert_eq!(desk.text(), changed);

    // So does the title line of the text, and what one types then goes at its end.
    desk.select("Terms!B1");
    desk.keys("f2");
    let title = desk.beside(0) + point(px(62.), px(0.));
    click_at(&mut desk, title);
    assert_eq!(typing(&mut desk), None);
    assert!(desk.at().starts_with("About!"));
    desk.keys("x");
    assert_eq!(desk.text(), changed.replace("sellers.", "sellers.x"));
}

#[gpui_kit::test]
fn what_cannot_be_in_a_cell_is_not_lost_with_a_click_on_a_text(cx: &mut TestAppContext) {
    let book = "::: text About\nPaid so far.\n:::\n\n::: table Paid\nWho\nAmount\n\n| Ben | 480\n| Anna | 1250\n:::\n";
    let mut desk = Desk::open(cx, book);
    let text = desk.beside(0) + point(px(80.), px(28.));
    desk.select("Paid!B2");
    // A formula is for all records, and the others have amounts.
    desk.write("=2");
    click_at(&mut desk, text);
    assert!(desk.notice().is_some());
    assert_eq!(typing(&mut desk).as_deref(), Some("=2"));
    desk.keys("backspace backspace");
    desk.write("500");
    click_at(&mut desk, text);
    assert_eq!(typing(&mut desk), None);
    assert_eq!(desk.text(), book.replace("480", "500"));
}

#[gpui_kit::test]
fn the_formula_bar_is_as_tall_as_one_drags_it(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    let lines = |desk: &mut Desk| desk.with(|_, _, cx| cx.global::<crate::Look>().bar_lines);
    let one = part(&mut desk, "formula").size.height;
    let edge = part(&mut desk, "formula-bar-edge").center();
    desk.drag(edge, edge + point(px(30.), px(62.)));
    assert_eq!(lines(&mut desk), 4);
    let four = part(&mut desk, "formula").size.height;
    assert!(four >= one + px(56.), "{one} {four}");
    // A row at a time, and never less than one.
    let edge = part(&mut desk, "formula-bar-edge").center();
    desk.drag(edge, edge - point(px(0.), px(400.)));
    assert_eq!(lines(&mut desk), 1);
    assert_eq!(part(&mut desk, "formula").size.height, one);
    desk.run(Command::ExpandFormulaBar);
    assert_eq!(lines(&mut desk), 5);
    desk.run(Command::ExpandFormulaBar);
    assert_eq!(lines(&mut desk), 1);
    assert_eq!(desk.text(), SELLERS);
}

#[gpui_kit::test]
fn a_function_is_found_and_written_from_the_bar(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Terms!A2");
    let still = part(&mut desk, "formula");
    // With what was begun, in its place.
    desk.write("=1+aver");
    assert_eq!(part(&mut desk, "formula"), still);
    desk.click("find-function");
    desk.keys("down up enter");
    assert_eq!(typing(&mut desk).as_deref(), Some("=1+AVERAGE("));
    desk.write("2)");
    assert_eq!(typing(&mut desk).as_deref(), Some("=1+AVERAGE(2)"));
    // Escape closes only the box, and one goes on.
    desk.click("find-function");
    desk.keys("escape");
    desk.write("+1");
    desk.keys("enter");
    assert!(desk.text().contains("=1+AVERAGE(2)+1"));
    // Nothing is written before one is chosen.
    desk.select("Terms!A1");
    desk.run(Command::InsertFunction);
    desk.write("loan");
    assert_eq!(typing(&mut desk), None);
    desk.click("PMT");
    desk.click("insert-function");
    assert_eq!(typing(&mut desk).as_deref(), Some("=PMT("));
}

#[gpui_kit::test]
fn bold_words_in_a_cell_are_typed_with_their_marks(cx: &mut TestAppContext) {
    let book =
        "::: grid Costs {rows=3 columns=3}\n| Item | Cost\n| Rent | 1240\n| Total | =B2\n:::\n";
    let mut desk = Desk::open(cx, book);
    // One cell gets marks, and several get one line.
    desk.select("Costs!B2");
    desk.keys("secondary-b");
    let one = book.replace("1240", "**1240**");
    assert_eq!(desk.text(), one);
    desk.keys("secondary-b");
    assert_eq!(desk.text(), book);
    desk.select("Costs!A1:C1");
    desk.keys("secondary-b");
    let line = book.replace("columns=3}\n", "columns=3}\nA1:C1 {bold}\n\n");
    assert_eq!(desk.text(), line);
    desk.keys("secondary-b");
    // Some words of what one types.
    desk.select("Costs!A2");
    desk.keys("f2");
    desk.write(" now");
    desk.keys("shift-left shift-left shift-left secondary-b");
    assert_eq!(typing(&mut desk).as_deref(), Some("Rent **now**"));
    desk.keys("enter");
    let words = book.replace("| Rent |", "| Rent **now** |");
    assert_eq!(desk.text(), words);
    // Signs inside of a word are no marks, and one that one means is.
    desk.select("Costs!A3");
    desk.write("2*3*4");
    desk.keys("enter");
    let product = words.replace("| Total |", "| 2\\*3\\*4 |");
    assert_eq!(desk.text(), product);
    desk.select("Costs!A3");
    assert_eq!(
        desk.view(|view, window, cx| view.bar_text(window, cx)),
        "2*3*4"
    );
    desk.write("**5**");
    desk.keys("enter");
    assert_eq!(desk.text(), words.replace("| Total |", "| **5** |"));
}

#[gpui_kit::test]
fn all_is_selected_where_there_is_no_row_yet(cx: &mut TestAppContext) {
    for text in [
        "::: table Payments\nBuyer\nPrice {number}\n\n:::\n",
        "::: report Report\n? Say what matters most.\n:::\n",
        "::: grid Payments {rows=0 columns=0}\n:::\n",
    ] {
        let mut desk = Desk::open(cx, text);
        desk.view(|view, window, cx| {
            let id = view.book.doc().tabs[0].sections().next().unwrap().id;
            view.go_to(id, sheet_format::Cells::cell(1, 1), window, cx);
            view.select_all(cx);
            let cells = view.selected_cells();
            assert!(cells.iter().all(|cells| cells.row <= cells.last_row));
            assert!(cells.iter().all(|cells| cells.column <= cells.last_column));
        });
    }
}

#[gpui_kit::test]
fn a_text_goes_right_before_or_after_another_one(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    // After the first text, which is before the grid.
    desk.view(|view, window, cx| view.insert_block(Command::InsertText, 1, window, cx));
    desk.cx.run_until_parked();
    desk.keys("n o w");
    desk.cx.run_until_parked();
    let after = SELLERS.replace(
        "sellers.\n:::\n",
        "sellers.\n:::\n\n::: text Text\nnow\n:::\n",
    );
    assert_eq!(desk.text(), after);
    // Before it.
    desk.view(|view, window, cx| view.insert_block(Command::InsertText, 0, window, cx));
    desk.cx.run_until_parked();
    desk.keys("o h");
    desk.cx.run_until_parked();
    assert_eq!(desk.text(), format!("::: text Text 2\noh\n:::\n\n{after}"));
    let both = desk.text();
    for _ in 0..4 {
        desk.run(Command::Undo);
    }
    assert_eq!(desk.text(), SELLERS);
    for _ in 0..4 {
        desk.run(Command::Redo);
    }
    assert_eq!(desk.text(), both);
}

/// With the caret in a text, one asks for another, and writes in each.
#[gpui_kit::test]
fn a_text_is_added_after_the_one_where_one_writes(cx: &mut TestAppContext) {
    let grid = "::: grid Costs {rows=2 columns=2}\n| 1\n:::\n";
    let mut desk = Desk::open(cx, grid);
    desk.select("A1");
    for word in ["o n e", "t w o"] {
        desk.run(Command::InsertText);
        desk.cx.run_until_parked();
        desk.keys(word);
    }
    let texts = "\n::: text Text\none\n:::\n\n::: text Text 2\ntwo\n:::\n";
    assert_eq!(desk.text(), format!("{grid}{texts}"));
}

/// The grid where one is goes on for ever, so what is added after it is far under what one sees.
#[gpui_kit::test]
fn what_was_just_added_is_seen(cx: &mut TestAppContext) {
    for command in [
        Command::InsertText,
        Command::InsertGrid,
        Command::InsertTable,
    ] {
        let mut desk = Desk::open(cx, "::: grid Costs {rows=200 columns=12}\n| 1\n:::\n");
        desk.select("A1");
        desk.view(|view, window, cx| view.insert_block(command, 1, window, cx));
        desk.wait(0);
        desk.view(|view, _, _| {
            let place = *view.frame_places().last().expect("what was added");
            let seen = view.seen();
            assert!(seen.contains(&place.top), "{command:?}: {place:?} {seen:?}");
            // A grid goes on to the end of the page.
            let is_whole = seen.contains(&(place.top + place.height));
            let is_high = place.top < seen.start + (seen.end - seen.start) / 2.;
            assert!(is_whole || is_high, "{command:?}: {place:?} {seen:?}");
        });
    }
}

#[gpui_kit::test]
fn an_entry_of_the_column_is_completed_and_enter_stays_unless_one_wants_it(
    cx: &mut TestAppContext,
) {
    let mut desk = Desk::open(cx, "::: grid G\n\n| Madrid\n| Málaga\n| Bilbao\n:::\n");
    desk.select("A4");
    let rows = |desk: &mut Desk, rows: &str| {
        let end = format!("\n| Madrid\n| Málaga\n| Bilbao\n{rows}:::\n");
        assert!(desk.text().ends_with(&end), "{}", desk.text());
    };
    // Two start with an m, one with `mad`, and its letters are those of the entry.
    desk.keys("m a d enter");
    rows(&mut desk, "| Madrid\n");
    // What was completed goes away with a key, and stays away.
    desk.keys("b backspace enter");
    rows(&mut desk, "| Madrid\n| b\n");
    // Something else that starts the same.
    desk.keys("b i t enter");
    rows(&mut desk, "| Madrid\n| b\n| bit\n");
    desk.cx.update(|cx| {
        let look = cx.global_mut::<crate::Look>();
        look.enter_moves = false;
        look.numbers = Some(folio_format::NumberFormat::of(None, Some("es")));
    });
    desk.cx.run_until_parked();
    // Both go in the same cell, and a file has the numbers of files.
    desk.keys("x enter = 1 , 5 * 2 enter");
    rows(&mut desk, "| Madrid\n| b\n| bit\n| =1.5*2\n");
    assert!(desk.at().ends_with("A7 3"), "{}", desk.at());
    desk.view(|view, _, _| {
        let (id, row, column) = view.active().unwrap();
        assert_eq!(view.text_to_edit(id, row, column), "=1,5*2");
    });
}

#[gpui_kit::test]
fn what_was_filled_can_be_filled_another_way(cx: &mut TestAppContext) {
    let text = "::: grid A {rows=4 columns=2}\n| 2 | 2026-01-30\n| 4\n:::\n";
    let mut desk = Desk::open(cx, text);
    let fill = |desk: &mut Desk, from: &str, to: &str, how| {
        let id = desk.view(|view, _, _| view.active().unwrap().0);
        let [from, to] = [from, to].map(|cells| sheet_format::Cells::parse(cells).unwrap());
        desk.view(|view, _, cx| view.fill(id, from, to, how, cx));
        desk.draw();
    };
    desk.select("A!A1");
    fill(&mut desk, "B1:B1", "B1:B4", sheet_core::Filling::Usual);
    let usual = desk.text();
    desk.click("fill-options");
    // The seventh way is by months, of which some are shorter.
    desk.keys("down down down down down down enter");
    let months = "| 2 | 2026-01-30\n| 4 | 2026-02-28\n| | 2026-03-30\n| | 2026-04-30\n:::\n";
    assert!(desk.text().ends_with(months), "{}", desk.text());
    assert_eq!(desk.at(), "A!B1 2026-01-30");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), text);
    desk.run(Command::Redo);
    assert!(desk.text().ends_with(months));
    assert_ne!(desk.text(), usual);
}

#[gpui_kit::test]
fn a_series_is_made_by_its_step_and_its_end(cx: &mut TestAppContext) {
    let text = "::: grid A {rows=1 columns=1}\n| 100\n:::\n";
    let mut desk = Desk::open(cx, text);
    desk.select("A!A1");
    desk.run(Command::FillSeries);
    desk.click("ask-done");
    // One cell without an end is all of the series.
    assert_eq!(desk.text(), text);
    desk.run(Command::FillSeries);
    desk.write("50");
    desk.keys("tab");
    desk.write("250");
    desk.keys("enter");
    let filled = "::: grid A {rows=4 columns=1}\n| 100\n| 150\n| 200\n| 250\n:::\n";
    assert_eq!(desk.text(), filled);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), text);
}

#[gpui_kit::test]
fn cells_are_selected_by_what_they_are(cx: &mut TestAppContext) {
    let text = "::: grid A {rows=4 columns=3}\n3:3 {hidden}\n\n| 1 | =A1*2 | x\n| | =1/0\n| 5\n| 6 | =A4 | y\n:::\n";
    let mut desk = Desk::open(cx, text);
    let found_in = |desk: &mut Desk, from: &str, command| {
        desk.select(from);
        desk.run(command);
        desk.view(|view, _, _| {
            let cells = view.selected_cells().into_iter();
            cells
                .map(|cells| cells.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        })
    };
    let mut found = |from: &str, command| found_in(&mut desk, from, command);
    assert_eq!(found("A!A1", Command::SelectEmpty), "A2 C2:C3 B3");
    assert_eq!(found("A!A1", Command::SelectFormulas), "B1:B2 B4");
    assert_eq!(found("A!A1", Command::SelectTyped), "A1 C1 A3:A4 C4");
    assert_eq!(found("A!A1", Command::SelectErrors), "B2");
    assert_eq!(found("A!A1:B4", Command::SelectVisible), "A1:B2 A4:B4");
    desk.run(Command::Copy);
    assert_eq!(desk.copied(), "1\t2\n\t#DIV/0!\n6\t6");
    desk.select("A!E1");
    desk.run(Command::Paste);
    let pasted = "| 1 | =A1*2 | x | | 1 | =E1*2\n| | =1/0 | | | | =1/0\n| 5 | | | | 6 | =E3\n";
    assert!(desk.text().contains(pasted), "{}", desk.text());
    desk.run(Command::Undo);
    let mut found = |from: &str, command| found_in(&mut desk, from, command);
    // Only among those that are selected.
    assert_eq!(found("A!A3:C4", Command::SelectFormulas), "B4");
    assert_eq!(found("A!A3:C4", Command::SelectErrors), "A3:C4");
    assert_eq!(desk.notice().as_deref(), Some("There are no such cells."));
}
