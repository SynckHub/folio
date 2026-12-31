//! How cells of a table look: the exact bytes of each change.

use folio_format::commands::{CellChange, Edges, change_cells, set_column_widths};
use folio_format::table::{grid, row_lines, tables};
use folio_format::{CellLine, LineStyle, TextColor, parse};

fn applied(source: &str, edits: Vec<(std::ops::Range<usize>, String)>) -> String {
    let mut text = source.to_owned();
    for (range, new) in edits.into_iter().rev() {
        text.replace_range(range, &new);
    }
    text
}

fn changed(
    source: &str,
    rows: std::ops::Range<usize>,
    columns: std::ops::Range<usize>,
    change: CellChange,
) -> String {
    let document = parse(source);
    let table = tables(&document).next().unwrap();
    let edits = change_cells(source, table, rows, columns, change);
    applied(source, edits)
}

const THIN: Option<Option<CellLine>> = Some(Some(CellLine {
    style: LineStyle::THIN,
    color: None,
}));

#[test]
fn a_look_changes_only_the_cells_that_are_meant() {
    let source = "|= A {align=right  width=30%} |=B|\r\n| 1 { fill=#C00 } ||\r\n";
    let red = CellChange::Fill(TextColor::read("#cc0000"));
    let after = "|= A {align=right  width=30%} |=B| {fill=#cc0000}\r\n| 1 { fill=#C00 } ||\r\n";
    assert_eq!(changed(source, 0..1, 0..2, red), after);
    // What all the cells of a row have is said once, by the row.
    let after = "|= A {align=right  width=30%} |=B|\r\n| 1 || {fill=#cc0000}\r\n";
    assert_eq!(changed(source, 1..2, 0..2, red), after);
    // Without a colour of its own a header row has a tint, and `none` takes that away too.
    let none = "|= A {align=right  width=30%} |=B| {fill=none}\r\n| 1 ||\r\n";
    assert_eq!(changed(source, 0..2, 0..2, CellChange::Fill(None)), none);
}

#[test]
fn a_line_is_said_by_one_cell_and_not_denied_by_the_next() {
    let source = "| 1 | 2 |\n| 3 {top=double fill=red} | 4 |\n";
    let below = CellChange::Lines(Edges::Bottom, THIN);
    let after = "| 1 | 2 | {bottom=thin}\n| 3 {fill=red} | 4 |\n";
    assert_eq!(changed(source, 0..1, 0..2, below), after);
    let around = "| 1 {left=thin} | 2 {right=thin} | {top=thin}\n\
                  | 3 {fill=red left=thin} | 4 {right=thin} | {bottom=thin}\n";
    let outside = CellChange::Lines(Edges::Outside, THIN);
    let source = "| 1 | 2 |\n| 3 {fill=red} | 4 |\n";
    assert_eq!(changed(source, 0..2, 0..2, outside), around);
    let all = CellChange::Lines(Edges::All, Some(None));
    let after = "| 1 {border=none} | 2 |\n| 3 {fill=red} | 4 |\n";
    assert_eq!(changed(source, 0..1, 0..1, all), after);
}

#[test]
fn a_joined_cell_has_one_look_and_no_line_in_it() {
    let source = "| A |< | B |\n| 1 | 2 | 3 |\n";
    let after = "| A {border=thin} |< | B |\n| 1 | 2 | 3 |\n";
    let all = CellChange::Lines(Edges::All, THIN);
    assert_eq!(changed(source, 0..1, 1..2, all), after);
    let document = parse(after);
    let lines = row_lines(&grid(tables(&document).next().unwrap()));
    assert_eq!(lines[0].sides, [THIN, Some(None), THIN, None]);
    assert_eq!(lines[1].top, [THIN, THIN, None]);
}

#[test]
fn a_cell_says_only_what_its_row_does_not() {
    let source = "| 1 | 2 {color=red} | { fill=blue glow=yes}\n| 3 | 4 \n";
    let fill = |color| CellChange::Fill(TextColor::read(color));
    let after = "| 1 {fill=red} | 2 {color=red} | { fill=blue glow=yes}\n| 3 | 4 \n";
    assert_eq!(changed(source, 0..1, 0..1, fill("red")), after);
    assert_eq!(changed(after, 0..1, 0..1, fill("blue")), source);
    let none = "| 1 {fill=none} | 2 {color=red} | { fill=blue glow=yes}\n| 3 | 4 \n";
    assert_eq!(changed(after, 0..1, 0..1, CellChange::Fill(None)), none);
    let gone = "| 1 | 2 {color=red} | { glow=yes}\n| 3 | 4 \n";
    assert_eq!(changed(none, 0..1, 0..2, CellChange::Fill(None)), gone);
    let last = "| 1 | 2 {color=red} | { fill=blue glow=yes}\n| 3 | 4 | {fill=red} \n";
    assert_eq!(changed(source, 1..2, 0..2, fill("red")), last);
    let look = parse(none);
    let grid = grid(tables(&look).next().unwrap());
    assert_eq!(
        grid[0]
            .iter()
            .map(|cell| cell.look.fill)
            .collect::<Vec<_>>(),
        [Some(None), Some(Some(TextColor::Blue))]
    );
}

#[test]
fn widths_stay_apart_from_looks() {
    let source = "| 1 {fill=red} | 2 |\n| 3 {width=20% color=blue} | 4 |\n";
    let document = parse(source);
    let table = tables(&document).next().unwrap();
    let edits = set_column_widths(source, table, Some(&[Some(35), Some(65)]));
    let after = "| 1 {fill=red} | 2 {width=65%} |\n| 3 {width=35% color=blue} | 4 |\n";
    assert_eq!(applied(source, edits), after);
}
