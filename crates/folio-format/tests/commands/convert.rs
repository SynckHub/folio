use folio_format::{
    commands::{Selection, table_to_text, text_to_table},
    parse, table,
};

fn made(source: &str, words: &str) -> Option<String> {
    let anchor = source.find(words).unwrap();
    let head = anchor + words.len();
    let change = text_to_table(&parse(source), Selection { anchor, head })?;
    Some(change.apply(source))
}

fn text(source: &str) -> String {
    let doc = parse(source);
    let table = table::tables(&doc).next().unwrap();
    table_to_text(&doc, table).apply(source)
}

#[test]
fn lines_become_a_table_and_a_table_becomes_lines() {
    let source = "Before\nItem\tAmount\nNet debt\t640\nAfter\n";
    let table = "Before\n|= Item |= Amount |\n| Net debt | 640 |\nAfter\n";
    // Parts of the first and the last line are enough.
    assert_eq!(made(source, "tem\tAmount\nNet").unwrap(), table);
    // A selection that ends at the start of a line does not take that line.
    assert_eq!(
        made(source, "Item\tAmount\nNet debt\t640\n").unwrap(),
        table
    );
    assert_eq!(text(table), source);

    // Semicolons, the line endings of the file, a row that is shorter, and signs of tables.
    let source = "1; a|b\r\n2\r\n";
    assert_eq!(
        made(source, source).unwrap(),
        "| 1 | a\\|b |\r\n| 2 | |\r\n"
    );
    // Commas part the lines only if they do so evenly.
    assert_eq!(
        made("a, 1\nb, 2", "a, 1\nb").unwrap(),
        "| a | 1 |\n| b | 2 |"
    );
    assert_eq!(
        made("Well, no\nYes", "no\nY").unwrap(),
        "| Well, no |\n| Yes |"
    );
    // What is said about a line is not about a cell.
    assert_eq!(made("a\tb {align=center}", "a").unwrap(), "| a | b |");

    assert_eq!(made("# Title\nText", "Title\nT"), None);
    // What looks like an item or a heading stays a line.
    assert_eq!(
        text("| - One | \\| |\n| a \\ b |< |\n"),
        "\\- One\t\\|\na b\n"
    );
}
