//! Taking cells into a formula with the arrows, the cells that stay while the others scroll, and
//! the brush that gives looks.
use gpui_kit::{Bounds, Modifiers, MouseButton, MouseUpEvent, Pixels, TestAppContext, px};
use sheet_format::Cells;

use super::{
    Desk,
    everyday::{click, middle, typing},
};
use crate::commands::Command;

/// A grid with many columns, of which the first stays, as the first row does.
fn wide() -> String {
    let rows = format!("|{}\n", " 1 |".repeat(29) + " 1").repeat(60);
    format!("::: grid Wide {{rows=60 columns=30 freeze=B2}}\n{rows}:::\n")
}

impl Desk<'_> {
    /// Where a cell is, and the part of the screen for it.
    fn place_of(&mut self, row: u32, column: u32) -> (Bounds<Pixels>, Bounds<Pixels>) {
        self.view(|view, _, _| {
            let frame = view.frame_of(view.active().unwrap().0);
            let cell = frame.rect(Cells::cell(row, column));
            (cell, frame.room_of(row, column))
        })
    }

    fn is_seen(&mut self, row: u32, column: u32) -> bool {
        let (cell, room) = self.place_of(row, column);
        room.dilate(px(1.)).contains(&cell.origin)
            && room.dilate(px(1.)).contains(&cell.bottom_right())
    }
}

#[gpui_kit::test]
fn the_arrows_take_cells_that_are_far_away_into_a_formula(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &wide());
    desk.select("Wide!B2");
    desk.write("=");
    for (key, count, there, cell) in [
        ("right", 20, "=V2", (2, 22)),
        // After the last column that has something, and the last row.
        ("right", 12, "=AH2", (2, 34)),
        ("down", 63, "=AH65", (65, 34)),
        ("left", 33, "=A65", (65, 1)),
        ("right", 1, "=B65", (65, 2)),
        ("up", 64, "=B1", (1, 2)),
        ("down", 1, "=B2", (2, 2)),
    ] {
        for _ in 0..count {
            desk.keys(key);
        }
        assert_eq!(typing(&mut desk).as_deref(), Some(there));
        assert!(desk.is_seen(cell.0, cell.1), "{there}");
    }
    desk.keys("right right shift-down shift-right");
    assert_eq!(typing(&mut desk).as_deref(), Some("=D2:E3"));
    // One is back where one writes.
    for _ in 0..25 {
        desk.keys("right");
    }
    assert!(!desk.is_seen(2, 2));
    desk.keys("escape");
    assert!(desk.is_seen(2, 2));
    assert_eq!(desk.text(), wide());
}

#[gpui_kit::test]
fn a_formula_can_take_an_empty_cell_after_the_end(cx: &mut TestAppContext) {
    let small = "::: grid A {rows=2 columns=2}\n| 1 | 2\n| 3 | 4\n:::\n";
    let mut desk = Desk::open(cx, small);
    desk.select("A!B2");
    desk.write("=");
    desk.keys("right right down");
    assert_eq!(typing(&mut desk).as_deref(), Some("=D3"));
    let outlined = desk.view(|view, _, cx| {
        let id = view.active().unwrap().0;
        view.outlined(id, cx)
    });
    assert_eq!(outlined, [Cells::cell(3, 4)]);
    desk.keys("enter");
    assert!(desk.text().contains("| 3 | =D3\n"), "{}", desk.text());
}

/// What scrolled away was painted over the cells that stay.
#[gpui_kit::test]
fn what_scrolled_away_is_not_over_the_cells_that_stay(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &wide());
    desk.select("Wide!T40");
    desk.view(|view, _, _| {
        let frame = view.frame_of(view.active().unwrap().0);
        assert!(frame.scroll > 0. && frame.frozen == (1, 1));
        let (rows, columns) = (*frame.rows().start(), *frame.columns().start());
        for (rows_stay, columns_stay) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let part = frame.part(rows_stay, columns_stay);
            let of_part = |row: u32, column: u32| {
                (row <= frame.frozen.0) == rows_stay && (column <= frame.frozen.1) == columns_stay
            };
            let room = frame.room_of(
                if rows_stay { 1 } else { rows },
                if columns_stay { 1 } else { columns },
            );
            for (row, column) in Cells::parse("A1:AD60").unwrap().iter() {
                let rect = part.rect(Cells::cell(row, column));
                let seen = rect.intersect(&room);
                let is_seen = seen.size.width > px(0.1) && seen.size.height > px(0.1);
                assert!(!is_seen || of_part(row, column), "{row} {column}");
                if of_part(row, column) {
                    assert_eq!(rect, frame.rect(Cells::cell(row, column)));
                }
            }
        }
        // Nor can one take the end of cells that are not seen.
        assert!(frame.corner(Cells::cell(rows - 1, columns - 1)).is_none());
        assert!(frame.corner(Cells::cell(40, 20)).is_some());
    });
}

const LOOKS: &str = "::: grid A {rows=3 columns=3}\nA1 {bold color=#0000ff}\nC:C {italic}\n\n| 1 | 2 | 3\n| 4 | 5 | 6\n| 7\n:::\n";

impl Desk<'_> {
    fn look(&mut self, row: u32, column: u32) -> String {
        self.view(|view, _, _| {
            let (id, ..) = view.active().unwrap();
            view.book.look(id, row, column).write()
        })
    }
}

#[gpui_kit::test]
fn the_brush_gives_the_looks_of_a_cell_to_others(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, LOOKS);
    desk.select("A!A1");
    let look = desk.look(1, 1);
    // One is in use, and one is after the end.
    for (row, column) in [(2, 2), (6, 5)] {
        desk.select("A!A1");
        desk.click("sheet::PaintLook");
        click(&mut desk, row, column);
        assert_eq!(desk.look(row, column), look);
        // Only once.
        click(&mut desk, 2, 1);
        assert_eq!(desk.look(2, 1), "{}");
        desk.run(Command::Undo);
        assert_eq!(desk.text(), LOOKS);
    }
    // Many at once.
    desk.select("A!A1");
    desk.click("sheet::PaintLook");
    let (from, to) = (middle(&mut desk, 2, 1), middle(&mut desk, 3, 2));
    desk.drag(from, to);
    assert_eq!([desk.look(2, 1), desk.look(3, 2)], [look.clone(), look]);
    desk.run(Command::Undo);
    // A cell after the end has the look of its column, or none.
    desk.select("A!C9");
    let look = desk.look(9, 3);
    desk.click("sheet::PaintLook");
    click(&mut desk, 1, 1);
    assert_eq!(desk.look(1, 1), look);
    desk.select("A!E9");
    desk.click("sheet::PaintLook");
    click(&mut desk, 1, 1);
    assert_eq!(desk.look(1, 1), "{}");
}

#[gpui_kit::test]
fn the_brush_stays_after_a_double_click(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, LOOKS);
    desk.select("A!A1");
    let look = desk.look(1, 1);
    let at = super::everyday::part(&mut desk, "sheet::PaintLook").center();
    for click_count in [1, 2] {
        desk.down(at, Modifiers::default(), click_count);
        desk.send(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count,
        });
    }
    for (row, column) in [(2, 1), (2, 2), (3, 1)] {
        click(&mut desk, row, column);
        assert_eq!(desk.look(row, column), look);
    }
    desk.keys("escape");
    click(&mut desk, 3, 2);
    assert_eq!(desk.look(3, 2), "{}");
}

#[gpui_kit::test]
fn the_brush_gives_looks_to_a_column_of_a_table(cx: &mut TestAppContext) {
    let table = "::: table T\nName {key}\nPaid {type=number bold fill=#ffeeaa format=\"0.00\"}\nOwed {number}\nDue {date}\n\n| a | 1 | 2 | 2026-01-02\n| b | 2 | 3 | 2026-01-03\n:::\n";
    let mut desk = Desk::open(cx, table);
    // What the column holds stays, and only words of the record are marked.
    for (column, was, now) in [
        (1, "Name {key}", "Name {key fill=#ffeeaa}"),
        (
            3,
            "Owed {number}",
            "Owed {number fill=#ffeeaa format=\"0.00\"}",
        ),
        (4, "Due {date}", "Due {date fill=#ffeeaa}"),
    ] {
        desk.select("T!B2");
        desk.click("sheet::PaintLook");
        click(&mut desk, 3, column);
        let marks = [
            ("| b |", "| **b** |"),
            ("| 3 |", "| **3** |"),
            ("2026-01-03", "**2026-01-03**"),
        ];
        let mark = marks[[0, 0, 1, 2][column as usize - 1]];
        assert_eq!(desk.text(), table.replace(was, now).replace(mark.0, mark.1));
        desk.run(Command::Undo);
        assert_eq!(desk.text(), table);
    }
    // The line where the next record comes.
    desk.select("T!B2");
    desk.click("sheet::PaintLook");
    click(&mut desk, 4, 4);
    let due = table.replace("Due {date}", "Due {date bold fill=#ffeeaa}");
    assert_eq!(desk.text(), due);
}

/// As the audit of a model needs it: from a number to where it comes from and where it goes.
#[gpui_kit::test]
fn links_between_cells_are_followed(cx: &mut TestAppContext) {
    use crate::Command::*;
    let mut desk = Desk::open(
        cx,
        "\
::: grid A {rows=3 columns=3}
| 2 | 3 | =SUM(A1:B1)
| =C1*2 | =A2+A1+B!A1 | =1+2
:::

::: grid B {rows=2 columns=2}
| 7 | =A!C1
:::
",
    );
    let at = |desk: &mut Desk| {
        desk.view(|view, _, _| {
            let cells = view.selected_cells();
            let cells: Vec<_> = cells.iter().map(ToString::to_string).collect();
            (
                view.book.place_name(view.active().unwrap()),
                cells.join(" "),
            )
        })
    };
    let place = |name: &str, cells: &str| (name.to_owned(), cells.to_owned());
    desk.select("A!B2");
    desk.keys("ctrl-[");
    assert_eq!(at(&mut desk), place("A!A2", "A1 A2"));
    desk.select("A!C1");
    desk.keys("ctrl-]");
    assert_eq!(at(&mut desk), place("A!A2", "A2"));

    let arrows = |desk: &mut Desk| desk.view(|view, _, _| view.arrow_names());
    desk.select("A!A2");
    desk.run(TracePrecedents);
    assert_eq!(arrows(&mut desk), ["A!C1 > A!A2"]);
    desk.run(TracePrecedents);
    assert_eq!(arrows(&mut desk), ["A!C1 > A!A2", "A!A1:B1 > A!C1"]);
    desk.run(RemoveArrows);
    desk.select("A!C1");
    desk.run(TraceDependents);
    assert_eq!(arrows(&mut desk), ["A!C1 > A!A2", "A!C1 > B!B1"]);
    // An arrow that is no longer true goes.
    desk.select("A!A2");
    desk.keys("5 enter");
    assert_eq!(arrows(&mut desk), ["A!C1 > B!B1"]);
}

/// A title over some joined cells is one cell for whoever selects it.
#[gpui_kit::test]
fn joined_cells_are_one_cell(cx: &mut TestAppContext) {
    let mut desk = Desk::open(
        cx,
        "::: grid A {rows=3 columns=3}\n| Title\n| 1 | 2 | 3\n| 4 | 5 | 6\n:::\n",
    );
    let at = |desk: &mut Desk| {
        desk.view(|view, _, _| (view.place_label().to_string(), view.selected_cells()))
    };
    desk.select("A!A1:C1");
    let before = desk.text();
    desk.run(crate::Command::Merge);
    // A title over them stands in the middle.
    let merged = "::: grid A {rows=3 columns=3}\nA1:C1 {merge}\nA1 {align=center}\n\n";
    assert_eq!(
        desk.text(),
        before.replace("::: grid A {rows=3 columns=3}\n", merged)
    );
    desk.run(crate::Command::Undo);
    assert_eq!(desk.text(), before);
    desk.run(crate::Command::Redo);
    desk.select("A!A2");
    desk.keys("up");
    let (place, cells) = at(&mut desk);
    assert_eq!(place, "A A1");
    assert_eq!(cells[0].to_string(), "A1:C1");
    desk.keys("enter");
    assert_eq!(at(&mut desk).0, "A A2");
}
