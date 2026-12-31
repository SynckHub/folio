use super::*;
use folio_format::{
    Kind, Node,
    commands::{cell_source, move_column, set_table_cells, set_table_source, sort_rows},
    table::{cell_text, cells, source},
};

fn table(document: &folio_format::Document) -> Node<'_> {
    document
        .blocks()
        .flat_map(|block| std::iter::once(block).chain(block.descendants()))
        .find(|node| node.kind() == Kind::Table)
        .unwrap()
}

fn apply(source: &str, edits: &[(std::ops::Range<usize>, String)]) -> String {
    let mut result = source.to_owned();
    for (range, text) in edits.iter().rev() {
        result.replace_range(range.clone(), text);
    }
    result
}

/// Put the cells in the first table, look that they are there and that a second
/// time changes nothing.
#[track_caller]
fn put(before: &str, rows: &[&[&str]], after: &str) {
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|text| text.to_string()).collect())
        .collect();
    let document = parse(before);
    let result = apply(
        before,
        &set_table_cells(before, table(&document), &rows, |_, _| false),
    );
    assert_eq!(result, after);
    let document = parse(&result);
    let table = table(&document);
    let shown: Vec<Vec<String>> = table
        .children()
        .map(|row| cells(row).map(cell_text).collect())
        .collect();
    assert_eq!(shown, rows);
    assert_eq!(set_table_cells(&result, table, &rows, |_, _| false), []);
}

#[test]
fn a_table_gets_other_cells_and_keeps_what_it_says() {
    let before = "Before\n|= Date {from=Payments} |= Amount {width=20% align=right} |\n| 1 March | **£1** |\n| 2 March | £2 |\nAfter\n";
    // It grows, and the bytes of what is the same stay.
    put(
        before,
        &[
            &["Date", "Amount"],
            &["1 March", "£1"],
            &["2 March", "£3"],
            &["3 | 4", ""],
        ],
        "Before\n|= Date {from=Payments} |= Amount {width=20% align=right} |\n| 1 March | **£1** |\n| 2 March | £3 |\n| 3 \\| 4 | |\nAfter\n",
    );
    // It shrinks, in both directions.
    put(
        before,
        &[&["Day"]],
        "Before\n|= Day {from=Payments} |\nAfter\n",
    );
    put(
        before,
        &[&["Date", "Amount", "Tax"], &["1 March", "£1", "2"]],
        "Before\n|= Date {from=Payments} |= Amount {width=20% align=right} |= Tax |\n| 1 March | **£1** | 2 |\nAfter\n",
    );
}

#[test]
fn a_table_keeps_its_line_endings_indentation_and_header_column() {
    put(
        "#. Sale\r\n   |= A {from=S} | b\r\n   |= B | c\r\nEnd",
        &[&["A", "b"], &["B", "d"], &["C", "e"]],
        "#. Sale\r\n   |= A {from=S} | b\r\n   |= B | d |\r\n   |= C | e |\r\nEnd",
    );
    // Without a line ending at the end of the file there is none after.
    put("| a |\r\n| b |", &[&["a"]], "| a |");
    put("| a |", &[&["a"], &["b"]], "| a |\n| b |");
    put(
        "| a |\r\n| b |",
        &[&["a"], &["b"], &["c"]],
        "| a |\r\n| b |\r\n| c |",
    );
}

#[test]
fn joined_places_stay_while_nothing_stands_there() {
    let before = "|= Terms {align=center from=S} |< |\n| a | b |\n|^ | c |\n";
    put(
        before,
        &[&["Terms", ""], &["a", "b"], &["", "d"]],
        "|= Terms {align=center from=S} |< |\n| a | b |\n|^ | d |\n",
    );
    put(
        before,
        &[&["Terms", ""], &["a", "b"], &["x", "c"]],
        "|= Terms {align=center from=S} |= |\n| a | b |\n| x | c |\n",
    );
}

#[test]
fn text_of_a_cell_reads_the_same() {
    for (text, written) in [
        ("£1,250.50", "£1,250.50"),
        ("a_b@example.com, #1", "a_b@example.com, #1"),
        ("https://example.com/a", "https://example.com/a"),
        ("C:\\dir", "C:\\dir"),
        ("a | b", "a \\| b"),
        ("=x", "=x"),
        ("<", "<"),
        ("^", "^"),
        ("\\", "\\\\"),
        ("*a*", "\\*a\\*"),
        ("a *b\nc* d", "a \\*b \\ c\\* d"),
        ("{{price}}", "\\{\\{price\\}\\}"),
        ("a {align=right}", "a \\{align\\=right\\}"),
        ("a {from=S}", "a \\{from\\=S\\}"),
        (" a\r\n\r\n b\n", "a \\  \\ b"),
        ("", ""),
    ] {
        assert_eq!(cell_source(text), written, "{text:?}");
        let source = format!("|= {written} |");
        let document = parse(&source);
        let shown: Vec<_> = text.trim().lines().map(str::trim).collect();
        assert_eq!(
            cell_text(
                cells(table(&document).children().next().unwrap())
                    .next()
                    .unwrap()
            ),
            shown.join("\n"),
            "{text:?}"
        );
    }
}

#[test]
fn the_source_of_a_table_is_set_renamed_and_removed() {
    let mut text = "|= A {width=9% align=right} | b |\n| c |\n".to_owned();
    for (from, expected) in [
        (
            Some("Payments"),
            "|= A {width=9% align=right from=Payments} | b |\n| c |\n",
        ),
        (
            Some("Open by client"),
            "|= A {width=9% align=right from=\"Open by client\"} | b |\n| c |\n",
        ),
        (None, "|= A {width=9% align=right} | b |\n| c |\n"),
    ] {
        let document = parse(&text);
        let edit = set_table_source(&text, table(&document), from).unwrap();
        text = apply(&text, &[edit]);
        assert_eq!(text, expected);
        let document = parse(&text);
        assert_eq!(source(table(&document)), from);
        assert_eq!(set_table_source(&text, table(&document), from), None);
    }
    let document = parse(&text);
    assert_eq!(set_table_source(&text, table(&document), Some("a|b")), None);
}

#[test]
fn a_column_goes_before_another() {
    #[track_caller]
    fn moved(source: &str, column: usize, before: usize, expected: Option<&str>) {
        let document = parse(source);
        let edits = move_column(source, table(&document), column, before);
        assert_eq!(
            edits.map(|edits| apply(source, &edits)).as_deref(),
            expected
        );
    }
    let source = "|= A |={width=30%} B |= C |\r\n|a|**b**|c|\r\n| x \\| y | z";
    moved(
        source,
        0,
        3,
        Some("|={width=30%} B |= C |= A |\r\n|**b**|c|a|\r\n| z | | x \\| y"),
    );
    moved(
        source,
        1,
        0,
        Some("|={width=30%} B |= A |= C |\r\n|**b**|a|c|\r\n| z | x \\| y"),
    );
    moved(source, 1, 2, None);
    // A cell over all of them stays, and one over some of them is not parted.
    let source = "| Title |< |< |\n| a | b |< |\n| c | d | e |\n";
    moved(source, 0, 2, None);
    moved(
        source,
        0,
        3,
        Some("| Title |< |< |\n| b |< | a |\n| d | e | c |\n"),
    );
    moved(source, 2, 0, None);
}

#[test]
fn rows_are_sorted_by_what_a_column_shows() {
    #[track_caller]
    fn sorted(cells: &[&str], expected: &[&str]) {
        let write = |cells: &[&str]| {
            let rows = cells.iter().map(|cell| format!("| {cell} |\r\n"));
            format!("|= H |\r\n{}", rows.collect::<String>())
        };
        let source = write(cells);
        let document = parse(&source);
        let (edits, _) = sort_rows(&source, table(&document), 0, false).unwrap();
        assert_eq!(apply(&source, &edits), write(expected));
    }
    sorted(
        &["Item 10", "", "**beta**", "item 9", "Alpha"],
        &["Alpha", "**beta**", "item 9", "Item 10", ""],
    );
    sorted(
        &["EUR 1,200", "$ 90.50", "(3)", "n/a", "12%"],
        &["(3)", "12%", "$ 90.50", "EUR 1,200", "n/a"],
    );
    sorted(
        &["1.200", "90,5", "1.100,75"],
        &["90,5", "1.100,75", "1.200"],
    );
    sorted(
        &["3 March 2026", "12/01/2026", "2025-12-31"],
        &["2025-12-31", "12/01/2026", "3 March 2026"],
    );
    sorted(&["02/20/2026", "03/04/2025"], &["03/04/2025", "02/20/2026"]);

    let source = "|= A |= B |\n| 1 | x |\n| 2 | y |\n| 3 | x |";
    let document = parse(source);
    let (edits, order) = sort_rows(source, table(&document), 1, true).unwrap();
    assert_eq!(
        apply(source, &edits),
        "|= A |= B |\n| 2 | y |\n| 1 | x |\n| 3 | x |"
    );
    assert_eq!(order, [0, 2, 1, 3]);
    let source = "| a | b |\n|^ | c |\n";
    assert!(sort_rows(source, table(&parse(source)), 1, false).is_none());
}
