use folio_format::{
    CellLine, ColumnAlignment, Kind, LineStyle, Node, TextColor,
    commands::{CellChange, Edges},
    table::{cell_content as content, cells},
};
use gpui_kit::ClipboardItem;
use proptest::prelude::*;

use super::*;
use crate::{TableCommand, TableRefusal, table::Table};

fn select(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, selection: Selection) {
    window
        .update(cx, |editor, window, cx| {
            editor.set_selections(vec![selection], window, cx)
        })
        .unwrap();
}

fn run(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, command: TableCommand) {
    window
        .update(cx, |editor, window, cx| {
            editor.run_table_command(command, window, cx)
        })
        .unwrap();
}

fn type_text(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, text: &str) {
    window
        .update(cx, |editor, window, cx| {
            editor.replace_text_in_range(None, text, window, cx)
        })
        .unwrap();
}

fn check_edit(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    before: (&str, Selection),
    after: (&str, Selection),
) {
    check(cx, window, after.0, after.1);
    action(cx, window, command::Undo);
    check(cx, window, before.0, before.1);
    action(cx, window, command::Redo);
    check(cx, window, after.0, after.1);
}

fn at(source: &str, marker: &str) -> Selection {
    Selection::caret(source.find(marker).unwrap())
}

fn point_after(source: &str, marker: &str) -> Selection {
    Selection::caret(source.find(marker).unwrap() + marker.len())
}

#[test]
fn types_fields_and_protects_cell_edges_and_pipes() {
    let source = "|= H |= Price {align=right} |\n| ƒ | {{price}} |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = point_after(source, "ƒ");
    select(&mut cx, window, before);
    action(&mut cx, window, command::Delete);
    check(&mut cx, window, source, before);
    type_text(&mut cx, window, "|");
    let escaped = source.replace("ƒ", "ƒ\\|");
    check_edit(
        &mut cx,
        window,
        (source, before),
        (&escaped, point_after(&escaped, "ƒ\\|")),
    );
    action(&mut cx, window, command::Backspace);
    check_edit(
        &mut cx,
        window,
        (&escaped, point_after(&escaped, "ƒ\\|")),
        (source, before),
    );
    let start = at(source, "ƒ");
    select(&mut cx, window, start);
    action(&mut cx, window, command::Backspace);
    check(&mut cx, window, source, start);
    type_text(&mut cx, window, "{{name}} ");
    let field = source.replace("ƒ", "{{name}} ƒ");
    check_edit(
        &mut cx,
        window,
        (source, start),
        (&field, point_after(&field, "{{name}} ")),
    );
}

#[test]
fn types_literal_pipe_next_to_code_backslash() {
    let source = "|= H |\n| `a\\b` |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = point_after(source, "a\\");
    select(&mut cx, window, before);
    type_text(&mut cx, window, "|");
    let expected = "|= H |\n| `a\\``\\|b` |\n";
    check_edit(
        &mut cx,
        window,
        (source, before),
        (expected, point_after(expected, "\\|")),
    );
    window
        .update(&mut cx, |editor, _, _| {
            let projection = editor.projection.as_ref().unwrap().borrow();
            let block = projection
                .cell_at(editor.selections()[0].head, false)
                .unwrap();
            assert_eq!(block.text, "a\\|b");
            assert!(block.segments.iter().all(|segment| segment.style.code));
        })
        .unwrap();
}

#[test]
fn row_and_column_commands_preserve_bytes_and_history() {
    use TableCommand::*;
    let source = "Prelude\n|= H |= I |\n| One | Two |\n| Three |\nTail\n";
    let cases = [
        (
            InsertRowAbove,
            "One",
            "Prelude\n|= H |= I |\n| | |\n| One | Two |\n| Three |\nTail\n",
            "| |",
        ),
        (
            InsertRowBelow,
            "H",
            "Prelude\n|= H |= I |\n| | |\n| One | Two |\n| Three |\nTail\n",
            "| |",
        ),
        (
            DeleteRow,
            "One",
            "Prelude\n|= H |= I |\n| Three |\nTail\n",
            "| Th",
        ),
        (
            InsertColumnLeft,
            "Two",
            "Prelude\n|= H |= |= I |\n| One | | Two |\n| Three | |\nTail\n",
            "One | ",
        ),
        (
            InsertColumnRight,
            "Two",
            "Prelude\n|= H |= I |= |\n| One | Two | |\n| Three |\nTail\n",
            "Two | ",
        ),
        (
            DeleteColumn,
            "One",
            "Prelude\n|= I |\n| Two |\n| |\nTail\n",
            "| Tw",
        ),
        (DeleteTable, "One", "Prelude\nTail\n", "\nT"),
    ];
    for (command, marker, expected, target) in cases {
        let (mut cx, window) = open_drag_page(source, true, 450.);
        let before = at(source, marker);
        select(&mut cx, window, before);
        run(&mut cx, window, command);
        let after = match command {
            InsertRowAbove | InsertRowBelow => Selection::caret(expected.find(target).unwrap() + 2),
            DeleteRow | DeleteColumn => Selection::caret(expected.find(target).unwrap() + 2),
            DeleteTable => at(expected, "Tail"),
            _ => point_after(expected, target),
        };
        check_edit(&mut cx, window, (source, before), (expected, after));
    }
}

#[test]
fn a_table_from_a_sheet_names_it_in_its_first_cell() {
    use TableCommand::*;
    let source = "|=H {width=40% from=\"The terms\"} |= I |\n| One | Two |\n";
    let cases = [
        (
            InsertRowAbove,
            "| {from=\"The terms\"} | |\n|=H {width=40%} |= I |\n| One | Two |\n",
        ),
        (DeleteRow, "| One {width=40% from=\"The terms\"} | Two |\n"),
        (
            InsertColumnLeft,
            "|= {width=20% from=\"The terms\"} |=H {width=20%} |= I |\n| | One | Two |\n",
        ),
        (DeleteColumn, "|= I {from=\"The terms\"} |\n| Two |\n"),
        (
            Align(ColumnAlignment::Right),
            "|=H {width=40% from=\"The terms\" align=right} |= I |\n| One | Two |\n",
        ),
        (
            FitColumns,
            "|=H {from=\"The terms\"} |= I |\n| One | Two |\n",
        ),
    ];
    for (command, expected) in cases {
        let (mut cx, window) = open_drag_page(source, true, 450.);
        let before = at(source, "H");
        select(&mut cx, window, before);
        run(&mut cx, window, command);
        let after = match command {
            InsertRowAbove => Selection::caret(1),
            InsertColumnLeft => Selection::caret(2),
            DeleteRow => at(expected, "One"),
            DeleteColumn => at(expected, "I"),
            _ => before,
        };
        check_edit(&mut cx, window, (source, before), (expected, after));
    }

    // It shows as a tag that the caret passes in one step, and that stays when
    // the text of the cell goes.
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let shown = |cx: &mut HeadlessAppContext| {
        window
            .update(cx, |editor, _, _| {
                let projection = editor.projection.as_ref().unwrap().borrow();
                let row = &projection.blocks(0, false)[0];
                row.table.as_ref().unwrap().cells[0].block.text.clone()
            })
            .unwrap()
    };
    assert_eq!(shown(&mut cx), "H \u{2009}The terms\u{2009}");
    select(&mut cx, window, at(source, "H"));
    run(&mut cx, window, TableCommand::SelectColumn);
    action(&mut cx, window, command::Copy);
    let copied = cx.update(|cx| cx.read_from_clipboard().unwrap());
    assert_eq!(copied.text().unwrap(), "H\nOne");
    action(&mut cx, window, command::SelectAll);
    action(&mut cx, window, command::Copy);
    let copied = cx.update(|cx| cx.read_from_clipboard().unwrap());
    assert_eq!(copied.text().unwrap(), "H I\nOne Two\n");
    select(&mut cx, window, at(source, "H"));
    key(&mut cx, window, "delete");
    let empty = "|= {width=40% from=\"The terms\"} |= I |\n| One | Two |\n";
    window
        .update(&mut cx, |editor, _, _| {
            assert_eq!(String::from_utf8(editor.bytes()).unwrap(), empty);
        })
        .unwrap();
    type_text(&mut cx, window, "A");
    assert_eq!(shown(&mut cx), "A \u{2009}The terms\u{2009}");
    key(&mut cx, window, "right");
    window
        .update(&mut cx, |editor, _, _| {
            let source = String::from_utf8(editor.bytes()).unwrap();
            assert_eq!(editor.selections()[0], at(&source, "I |"));
        })
        .unwrap();
}

#[test]
fn one_column_and_alignment_commands() {
    let source = "|=H {align=center}\n| B\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = at(source, "H");
    select(&mut cx, window, before);
    run(&mut cx, window, TableCommand::DeleteColumn);
    check(&mut cx, window, source, before);
    let mut previous = source;
    for (align, expected) in [
        (ColumnAlignment::Right, "|=H {align=right}\n| B\n"),
        (ColumnAlignment::Left, "|=H\n| B\n"),
        (ColumnAlignment::Center, "|=H {align=center}\n| B\n"),
    ] {
        run(&mut cx, window, TableCommand::Align(align));
        check_edit(&mut cx, window, (previous, before), (expected, before));
        previous = expected;
    }
    let expected = "|= |=H {align=center}\n| | B\n";
    run(&mut cx, window, TableCommand::InsertColumnLeft);
    check_edit(
        &mut cx,
        window,
        (previous, before),
        (expected, Selection::caret(3)),
    );
}

fn listen_for_refusal(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
) -> Rc<RefCell<Vec<TableRefusal>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = seen.clone();
    window
        .update(cx, |_, window, cx| {
            let entity = cx.entity();
            cx.subscribe_in(&entity, window, move |_, _, event, _, _| {
                if let EditorEvent::TableRefused(reason) = event {
                    events.borrow_mut().push(*reason);
                }
            })
            .detach();
        })
        .unwrap();
    seen
}

#[test]
fn several_lines_go_in_a_cell_and_attribute_text_is_escaped() {
    let source = "|= H |\n| -- |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let selection = point_after(source, "--");
    select(&mut cx, window, selection);
    for enter in ["enter", "shift-enter"] {
        key(&mut cx, window, enter);
        let broken = "|= H |\n| -- \\ |\n";
        check_edit(
            &mut cx,
            window,
            (source, selection),
            (broken, point_after(broken, "\\")),
        );
        action(&mut cx, window, command::Backspace);
        check(&mut cx, window, source, selection);
    }
    // What follows is typed on the new line, not after the backslash.
    key(&mut cx, window, "enter");
    type_text(&mut cx, window, "x");
    let typed = "|= H |\n| -- \\ x |\n";
    check(&mut cx, window, typed, point_after(typed, "x"));
    action(&mut cx, window, command::Undo);
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, selection);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.paste(
                ClipboardItem::new_string("line 1\r\nline 2".into()),
                window,
                cx,
            );
        })
        .unwrap();
    let pasted = "|= H |\n| --line 1 \\ line 2 |\n";
    check_edit(
        &mut cx,
        window,
        (source, selection),
        (pasted, point_after(pasted, "line 2")),
    );

    let source = "|= H |= I |\n| Body | More\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let events = listen_for_refusal(&mut cx, window);
    let selection = point_after(source, "I");
    select(&mut cx, window, selection);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.paste(
                ClipboardItem::new_string(" {align=right}".into()),
                window,
                cx,
            );
        })
        .unwrap();
    let escaped = "|= H |= I \\{align=right} |\n| Body | More\n";
    check_edit(
        &mut cx,
        window,
        (source, selection),
        (escaped, point_after(escaped, "right}")),
    );
    assert!(events.borrow().is_empty());
}

#[test]
fn keys_traverse_written_cells_and_leave_at_the_edges() {
    let source = "Before\n|= A |= B |\n| 1 |\n| 2 | 3 |\nAfter\n";
    let (mut cx, window) = open_drag_page(source, true, 500.);
    let first = at(source, "A |");
    select(&mut cx, window, first);
    let after_before = point_after(source, "Before");
    let all = |text: &str| {
        let start = source.find(&format!("{text} |")).unwrap();
        Selection {
            anchor: start,
            head: start + text.len(),
        }
    };
    for (action, expected) in [
        ("left", after_before),
        ("right", first),
        ("shift-tab", after_before),
        ("right", first),
        ("tab", all("B")),
        ("tab", all("1")),
        ("tab", all("2")),
        ("shift-tab", all("1")),
    ] {
        draw(&mut cx, window);
        key(&mut cx, window, action);
        check(&mut cx, window, source, expected);
    }
    let last = point_after(source, "3");
    select(&mut cx, window, last);
    key(&mut cx, window, "right");
    check(&mut cx, window, source, at(source, "After"));
    draw(&mut cx, window);
    key(&mut cx, window, "up");
    let caret = window
        .update(&mut cx, |editor, _, _| editor.selections()[0])
        .unwrap();
    assert!(at(source, "2 |").head <= caret.head && caret.head <= last.head);
    select(&mut cx, window, first);
    draw(&mut cx, window);
    key(&mut cx, window, "up");
    let caret = window
        .update(&mut cx, |editor, _, _| editor.selections()[0])
        .unwrap();
    assert!(caret.head <= after_before.head);
    select(&mut cx, window, last);
    draw(&mut cx, window);
    key(&mut cx, window, "down");
    let caret = window
        .update(&mut cx, |editor, _, _| editor.selections()[0])
        .unwrap();
    assert!(caret.head >= at(source, "After").head);
    action(&mut cx, window, command::SelectAll);
    check_edit(
        &mut cx,
        window,
        (
            source,
            Selection {
                anchor: 0,
                head: source.len(),
            },
        ),
        (
            source,
            Selection {
                anchor: 0,
                head: source.len(),
            },
        ),
    );
}

#[test]
fn tab_and_down_preserve_crlf_and_unterminated_eof() {
    for (source, expected) in [
        ("|= H |\n| B |", "|= H |\n| B |\n| |"),
        ("|= H |\r\n| B |\r\n", "|= H |\r\n| B |\r\n| |\r\n"),
    ] {
        let (mut cx, window) = open_drag_page(source, true, 450.);
        let normalized = source.replace("\r\n", "\n");
        let before = at(&normalized, "B |");
        select(&mut cx, window, before);
        key(&mut cx, window, "tab");
        let after = Selection::caret(expected.replace("\r\n", "\n").rfind("| |").unwrap() + 2);
        check_edit(&mut cx, window, (source, before), (expected, after));
    }
    let source = "|= H |\n| B |";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = at(source, "B |");
    select(&mut cx, window, before);
    draw(&mut cx, window);
    key(&mut cx, window, "down");
    let expected = format!("{source}\n");
    check_edit(
        &mut cx,
        window,
        (source, before),
        (&expected, Selection::caret(expected.len())),
    );
}

#[test]
fn merging_and_splitting_cells_keep_their_text() {
    use TableCommand::*;
    let source = "|= A |= B |= C |\n| 1 | 2 | 3 |\n| 4 | 5 |\n| 6 | 7 | 8 |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let mut before = (source.to_owned(), at(source, "1 |"));
    select(&mut cx, window, before.1);
    for (command, expected) in [
        (
            MergeRight,
            "|= A |= B |= C |\n| 1 \\ 2 |< | 3 |\n| 4 | 5 |\n| 6 | 7 | 8 |\n",
        ),
        // The cells below are not as wide.
        (
            MergeDown,
            "|= A |= B |= C |\n| 1 \\ 2 |< | 3 |\n| 4 | 5 |\n| 6 | 7 | 8 |\n",
        ),
        (
            InsertRowBelow,
            "|= A |= B |= C |\n| 1 \\ 2 |< | 3 |\n| | | |\n| 4 | 5 |\n| 6 | 7 | 8 |\n",
        ),
        (
            MergeRight,
            "|= A |= B |= C |\n| 1 \\ 2 |< | 3 |\n| |< | |\n| 4 | 5 |\n| 6 | 7 | 8 |\n",
        ),
        (
            InsertRowAbove,
            "|= A |= B |= C |\n| 1 \\ 2 |< | 3 |\n| | | |\n| |< | |\n| 4 | 5 |\n| 6 | 7 | 8 |\n",
        ),
        (
            DeleteRow,
            "|= A |= B |= C |\n| 1 \\ 2 |< | 3 |\n| |< | |\n| 4 | 5 |\n| 6 | 7 | 8 |\n",
        ),
        (
            Split,
            "|= A |= B |= C |\n| 1 \\ 2 |< | 3 |\n| | | |\n| 4 | 5 |\n| 6 | 7 | 8 |\n",
        ),
    ] {
        draw(&mut cx, window);
        run(&mut cx, window, command);
        let after = window
            .update(&mut cx, |editor, _, _| editor.selections()[0])
            .unwrap();
        if expected == before.0 {
            check(&mut cx, window, expected, before.1);
        } else {
            check_edit(&mut cx, window, (&before.0, before.1), (expected, after));
        }
        before = (expected.to_owned(), after);
    }
}

#[test]
fn rows_and_columns_inside_a_joined_cell_belong_to_it() {
    use TableCommand::*;
    let source = "|= A |= Wide |< |\n| Tall | 1 | 2 |\n|^ | 3 | 4 |\n";
    for (command, marker, expected) in [
        (
            InsertRowBelow,
            "1 |",
            "|= A |= Wide |< |\n| Tall | 1 | 2 |\n|^ | | |\n|^ | 3 | 4 |\n",
        ),
        (
            InsertRowBelow,
            "3 |",
            "|= A |= Wide |< |\n| Tall | 1 | 2 |\n|^ | 3 | 4 |\n| | | |\n",
        ),
        (
            InsertRowBelow,
            "Tall",
            "|= A |= Wide |< |\n| Tall | 1 | 2 |\n|^ | 3 | 4 |\n| | | |\n",
        ),
        (DeleteRow, "1 |", "|= A |= Wide |< |\n| Tall | 3 | 4 |\n"),
        (DeleteRow, "3 |", "|= A |= Wide |< |\n| Tall | 1 | 2 |\n"),
        (
            InsertColumnRight,
            "1 |",
            "|= A |= Wide |< |< |\n| Tall | 1 | | 2 |\n|^ | 3 | | 4 |\n",
        ),
        (
            InsertColumnRight,
            "Wide",
            "|= A |= Wide |< |= |\n| Tall | 1 | 2 | |\n|^ | 3 | 4 | |\n",
        ),
        (
            DeleteColumn,
            "1 |",
            "|= A |= Wide |\n| Tall | 2 |\n|^ | 4 |\n",
        ),
        (
            DeleteColumn,
            "2 |",
            "|= A |= Wide |\n| Tall | 1 |\n|^ | 3 |\n",
        ),
        (
            Split,
            "Tall",
            "|= A |= Wide |< |\n| Tall | 1 | 2 |\n| | 3 | 4 |\n",
        ),
        (
            Split,
            "Wide",
            "|= A |= Wide |= |\n| Tall | 1 | 2 |\n|^ | 3 | 4 |\n",
        ),
    ] {
        let (mut cx, window) = open_drag_page(source, true, 450.);
        let before = at(source, marker);
        select(&mut cx, window, before);
        run(&mut cx, window, command);
        let after = window
            .update(&mut cx, |editor, _, _| editor.selections()[0])
            .unwrap();
        check_edit(&mut cx, window, (source, before), (expected, after));
    }
}

#[test]
fn joined_cells_leave_what_they_say_to_their_columns() {
    use TableCommand::*;
    let source =
        "|= A |= B |= C |\n| 1 {width=20% fill=red} | 2 {align=right} | 3 |\n| 4 | 5 | 6 |\n";
    for (command, expected) in [
        (
            MergeRight,
            "|= A {width=20%} |= B {align=right} |= C |\n| 1 \\ 2 {fill=red} |< | 3 |\n| 4 | 5 | 6 |\n",
        ),
        (
            EqualColumns,
            "|= A |= B |= C {width=34%} |\n| 1 {width=33% fill=red} | 2 {align=right width=33%} | 3 |\n| 4 | 5 | 6 |\n",
        ),
        (
            InsertRowBelow,
            "|= A |= B |= C |\n| 1 {width=20% fill=red} | 2 {align=right} | 3 |\n| {fill=red} | | |\n| 4 | 5 | 6 |\n",
        ),
    ] {
        let (mut cx, window) = open_drag_page(source, true, 450.);
        let before = at(source, "1 {");
        select(&mut cx, window, before);
        run(&mut cx, window, command);
        let after = window
            .update(&mut cx, |editor, _, _| editor.selections()[0])
            .unwrap();
        check_edit(&mut cx, window, (source, before), (expected, after));
    }
}

#[test]
fn the_caret_moves_over_joined_cells() {
    let source = "Top\n|= A |= Wide |< |\n| Tall | 1 | 2 |\n|^ | 3 | 4 |\n| x | y | z |\nEnd\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    select(&mut cx, window, at(source, "A |"));
    let held = |marker: &str| {
        let anchor = source.find(marker).unwrap();
        let head = anchor + marker.trim_end_matches(" |").len();
        Selection { anchor, head }
    };
    for marker in ["Wide", "Tall", "1 |", "2 |", "3 |", "4 |", "x |"] {
        key(&mut cx, window, "tab");
        check(&mut cx, window, source, held(marker));
    }
    for marker in ["4 |", "3 |", "2 |", "1 |", "Tall", "Wide", "A |"] {
        key(&mut cx, window, "shift-tab");
        let caret = window
            .update(&mut cx, |editor, _, _| editor.selections()[0])
            .unwrap();
        assert_eq!(caret, held(marker), "{marker}");
    }
    let press = |cx: &mut HeadlessAppContext, from: &str, name: &'static str| {
        select(cx, window, at(source, from));
        draw(cx, window);
        key(cx, window, name);
        let head = window
            .update(cx, |editor, _, _| editor.selections()[0].head)
            .unwrap();
        folio_format::parse(source)
            .blocks()
            .flat_map(Node::descendants)
            .find(|node| {
                matches!(node.kind(), Kind::Cell | Kind::HeaderCell)
                    && content(*node).start <= head
                    && head <= content(*node).end
            })
            .map(|node| node.text().trim_matches(['=', ' ']).to_owned())
            .unwrap_or_else(|| panic!("{name} from {from} is at {head}"))
    };
    assert_eq!(press(&mut cx, "Tall", "down"), "x");
    assert_eq!(press(&mut cx, "x |", "up"), "Tall");
    assert_eq!(press(&mut cx, "2 |", "up"), "Wide");
    assert_eq!(press(&mut cx, "Wide", "down"), "1");
    assert_eq!(press(&mut cx, "3 |", "left"), "2");
    // A click on the lower part of a joined cell is a click in the cell.
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let tall = source.find("Tall").unwrap();
            let caret = |offset| {
                view.caret_bounds(layout::Caret {
                    offset,
                    affinity: crate::Affinity::After,
                })
                .unwrap()
            };
            let place = point(
                caret(tall).left(),
                caret(source.find("3 |").unwrap()).center().y,
            );
            let hit = editor.canonical_offset(view.hit(place).offset);
            assert_eq!(hit, tall + "Tall".len());
            // The rows that share a cell move together.
            let row = view.rows.iter().find(|row| row.source_row() == 3).unwrap();
            let unit = editor.row_drag_unit(row).unwrap();
            assert_eq!(&source[unit], "| Tall | 1 | 2 |\n|^ | 3 | 4 |\n");
            assert!(editor.row_boundary(row, false).is_none());
        })
        .unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
    #[test]
    fn commands_keep_ragged_tables_and_preserve_every_byte_outside(
        alignment in prop::collection::vec(0u8..4, 1..5),
        ragged in prop::collection::vec(1usize..7, 1..6),
        steps in prop::collection::vec((any::<usize>(), any::<usize>(), 0u8..14), 1..13),
        crlf in any::<bool>(),
        from in prop::sample::select(vec!["", " {from=Terms}", " {width=40% from=\"The terms\"}"]),
    ) {
        use TableCommand::*;
        const ABOVE: &str = "Before\r\n\n";
        const BELOW: &str = "\r\nAfter\n";
        let mut source = format!("{ABOVE}{}|\n", alignment.iter().map(|value| ["|= abc\\|xyz ", "|= abc\\|xyz ", "|= abc\\|xyz {align=center} ", "|= abc\\|xyz {align=right} "][*value as usize]).collect::<String>());
        for (row, count) in ragged.into_iter().enumerate() {
            let ending = if (row % 2 == 0) == crlf { "\r\n" } else { "\n" };
            source.push_str(&format!("|{}{ending}", " é甲\\|xyz |".repeat(count)));
        }
        source.push_str(BELOW);
        if !from.is_empty() {
            let end = source.find("xyz").unwrap() + 3;
            let group = if source[end..].starts_with(" {") {
                source[end..].find('}').unwrap() + 1
            } else {
                0
            };
            source.replace_range(end..end + group, from);
        }
        let named = |source: &str| {
            let syntax = folio_format::parse(source);
            let table = syntax.blocks().find(|block| block.kind() == Kind::Table).unwrap();
            folio_format::table::source(table).map(str::to_owned)
        };
        let from = named(&source);
        let (mut cx, window) = open_drag_page(&source, true, 450.);
        for (row, column, command) in steps {
            let syntax = folio_format::parse(&source);
            let table = Table::at(&syntax, ABOVE.len()).unwrap();
            let row = table.rows[row % table.rows.len()];
            let cells: Vec<_> = cells(row).collect();
            let cell = cells[column % cells.len()];
            let cell = table.home(cell.span().start).unwrap_or(content(cell).start);
            let selection = Selection::caret(source[..cell].replace("\r\n", "\n").len());
            select(&mut cx, window, selection);
            match command {
                9 => type_text(&mut cx, window, "|"),
                10 => key(&mut cx, window, "enter"),
                11 => run(&mut cx, window, MergeRight),
                12 => run(&mut cx, window, MergeDown),
                13 => run(&mut cx, window, Split),
                index => run(&mut cx, window, [InsertRowAbove, InsertRowBelow, DeleteRow, InsertColumnLeft, InsertColumnRight, DeleteColumn, Align(ColumnAlignment::Left), Align(ColumnAlignment::Center), Align(ColumnAlignment::Right)][index as usize]),
            }
            let (after, after_selection) = window.update(&mut cx, |editor, _, _| {
                (String::from_utf8(editor.bytes()).unwrap(), editor.selections()[0])
            }).unwrap();
            prop_assert!(after.starts_with(ABOVE) && after.ends_with(BELOW));
            let parsed = folio_format::parse(&after);
            prop_assert_eq!(parsed.blocks().filter(|block| block.kind() == Kind::Table).count(), 1);
            prop_assert_eq!(&named(&after), &from);
            prop_assert_eq!(after.matches("from=").count(), usize::from(from.is_some()));
            if !matches!(command, 2 | 5) {
                prop_assert_eq!(after.matches("xyz").count(), source.matches("xyz").count());
            }
            if command >= 3 {
                let cr_count = |text: &str| text.matches("\r\n").count();
                prop_assert_eq!(cr_count(&after), cr_count(&source));
                prop_assert_eq!(after.lines().count(), source.lines().count());
            }
            if after == source {
                prop_assert_eq!(after_selection, selection);
            } else {
                check_edit(&mut cx, window, (&source, selection), (&after, after_selection));
            }
            source = after;
        }
    }
}

#[test]
fn the_chosen_cells_change_how_they_look_and_how_wide_they_are() {
    let source = "|= H |= Size |\n| A | 12 |\n| B | 7 |\n";
    let fill = CellChange::Fill(TextColor::read("#fdf3d7"));
    let line = CellLine {
        style: LineStyle::THICK,
        color: None,
    };
    let below = CellChange::Lines(Edges::Bottom, Some(Some(line)));
    let (one, seven) = (source.find("12").unwrap(), source.find("7").unwrap());
    let part = Selection {
        anchor: one,
        head: seven + 1,
    };
    let caret = Selection::caret(one);
    for (selection, command, change, expected) in [
        (
            caret,
            None,
            fill,
            "|= H |= Size |\n| A | 12 {fill=#fdf3d7} |\n| B | 7 |\n",
        ),
        (
            caret,
            Some(TableCommand::SelectRow),
            fill,
            "|= H |= Size |\n| A | 12 | {fill=#fdf3d7}\n| B | 7 |\n",
        ),
        // Text of several rows has the whole of them.
        (
            part,
            None,
            fill,
            "|= H |= Size |\n| A | 12 | {fill=#fdf3d7}\n| B | 7 | {fill=#fdf3d7}\n",
        ),
        (
            caret,
            Some(TableCommand::SelectTable),
            below,
            "|= H |= Size |\n| A | 12 |\n| B | 7 | {bottom=thick}\n",
        ),
    ] {
        let (mut cx, window) = open_drag_page(source, true, 450.);
        select(&mut cx, window, selection);
        if let Some(command) = command {
            run(&mut cx, window, command);
        }
        let before = window.update(&mut cx, |editor, _, _| editor.selections()[0]);
        let before = before.unwrap();
        window
            .update(&mut cx, |editor, window, cx| {
                editor.change_cells(change, window, cx);
                assert_eq!(editor.bytes(), expected.as_bytes());
            })
            .unwrap();
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, before);
        action(&mut cx, window, command::Redo);
        window
            .update(&mut cx, |editor, _, _| {
                assert_eq!(editor.bytes(), expected.as_bytes())
            })
            .unwrap();
    }
    let (mut cx, window) = open_drag_page(source, true, 450.);
    select(&mut cx, window, caret);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_column_width(Some(25), window, cx);
            assert_eq!(editor.column_width(), Some(Some(25)));
            assert_eq!(
                editor.bytes(),
                source.replace("Size", "Size {width=25%}").as_bytes()
            );
            editor.set_column_width(None, window, cx);
            assert_eq!(editor.bytes(), source.as_bytes());
        })
        .unwrap();
}

#[test]
fn column_and_row_selection_copy_clear_and_restore() {
    let source = "|= H |= Size {align=right} |\n| A | **12** |\n| B |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = at(source, "Size");
    select(&mut cx, window, before);
    run(&mut cx, window, TableCommand::SelectColumn);
    action(&mut cx, window, command::Copy);
    let item = cx.update(|cx| cx.read_from_clipboard().unwrap());
    assert_eq!(item.text().unwrap(), "Size\n12");
    let (mut plain, plain_window) = clipboard_editor("", false);
    plain.update(|cx| cx.write_to_clipboard(item));
    action(&mut plain, plain_window, command::Paste);
    let pasted = "= Size {align=right} \n **12** ";
    check_edit(
        &mut plain,
        plain_window,
        ("", Selection::caret(0)),
        (pasted, Selection::caret(pasted.len())),
    );
    action(&mut cx, window, command::Backspace);
    let cleared = source.replace("Size", "").replace("**12**", "");
    check(&mut cx, window, &cleared, at(&cleared, " {align=right}"));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, before);
    window
        .update(&mut cx, |editor, _, _| {
            let context = editor.table_context().unwrap();
            assert_eq!((context.row, context.column), (None, Some(1)));
        })
        .unwrap();
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, &cleared, at(&cleared, " {align=right}"));
    action(&mut cx, window, command::Undo);
    key(&mut cx, window, "escape");
    check(&mut cx, window, source, before);
    draw(&mut cx, window);
    let row = source.find("| A").unwrap();
    let pointer = window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            gutter_point(
                view,
                view.rows
                    .iter()
                    .find(|line| line.drag_start() == row)
                    .unwrap(),
            )
        })
        .unwrap();
    drag_mouse_down(&mut cx, window, pointer);
    drag_mouse_up(&mut cx, window, pointer);
    let end = row + "| A | **12** |\n".len();
    check(
        &mut cx,
        window,
        source,
        Selection {
            anchor: row,
            head: end,
        },
    );
    action(&mut cx, window, command::Delete);
    let empty = source.replace("| A | **12** |", "|  |  |");
    check_edit(
        &mut cx,
        window,
        (
            source,
            Selection {
                anchor: row,
                head: end,
            },
        ),
        (&empty, Selection::caret(row + 2)),
    );
}

#[test]
fn foreign_paste_and_composition_use_the_cell_path() {
    let source = "|= H |\n| B |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = point_after(source, "B");
    select(&mut cx, window, before);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.paste(
                ClipboardItem::new_string(" **literal** |".into()),
                window,
                cx,
            );
        })
        .unwrap();
    let pasted = "|= H |\n| B \\**literal** \\| |\n";
    check_edit(
        &mut cx,
        window,
        (source, before),
        (pasted, point_after(pasted, "\\|")),
    );
    action(&mut cx, window, command::Undo);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "漢", Some(1..1), window, cx);
            editor.replace_text_in_range(None, "字|", window, cx);
        })
        .unwrap();
    let committed = "|= H |\n| B字\\| |\n";
    check_edit(
        &mut cx,
        window,
        (source, before),
        (committed, point_after(committed, "\\|")),
    );
}

#[test]
fn table_rows_keep_the_adjacent_mixed_line_ending() {
    let source = "Above\n\n|= H |\r\n| B |";
    let after = "Above\n\n|= H |\r\n| B |\r\n| |";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = at(&source.replace("\r\n", "\n"), "B |");
    select(&mut cx, window, before);
    key(&mut cx, window, "tab");
    check_edit(
        &mut cx,
        window,
        (source, before),
        (
            after,
            Selection::caret(after.replace("\r\n", "\n").len() - 1),
        ),
    );
}

#[test]
fn column_widths_stay_put_during_typing_and_wide_tables_reveal_the_caret() {
    let source = "Before\n|= H |= Year |\n| A | 2027 |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = point_after(source, "| A");
    select(&mut cx, window, before);
    draw(&mut cx, window);
    let left = |cx: &mut HeadlessAppContext, text: &str| {
        window
            .update(cx, |editor, _, _| {
                editor
                    .viewport
                    .as_ref()
                    .unwrap()
                    .caret_bounds(layout::Caret {
                        offset: at(text, "2027").head,
                        affinity: crate::Affinity::After,
                    })
                    .unwrap()
                    .left()
            })
            .unwrap()
    };
    let initial = left(&mut cx, source);
    let input = " many words that make this cell wrap on the page and take more space";
    type_text(&mut cx, window, input);
    let edited = source.replace("| A", &format!("| A{input}"));
    draw(&mut cx, window);
    assert_eq!(left(&mut cx, &edited), initial);
    check_edit(
        &mut cx,
        window,
        (source, before),
        (&edited, point_after(&edited, input)),
    );
    select(&mut cx, window, Selection::caret(0));
    draw(&mut cx, window);
    assert!(left(&mut cx, &edited) > initial);
    let wide = format!("{}|\n|{} End |\n", "|= H ".repeat(8), " A |".repeat(7));
    let (mut cx, window) = open_drag_page(&wide, true, 400.);
    select(&mut cx, window, at(&wide, "End"));
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let viewport = editor.viewport.as_ref().unwrap();
            let row = viewport
                .rows
                .iter()
                .find(|row| row.source_row() == 1)
                .unwrap();
            assert!(row.horizontal_grid(viewport.layout.text_left).unwrap().1 > px(0.));
            let caret = viewport.caret_bounds(editor.primary_caret()).unwrap();
            assert!(caret.left() >= viewport.layout.text_left);
            assert!(caret.right() <= viewport.layout.bounds.right());
        })
        .unwrap();
    check_edit(
        &mut cx,
        window,
        (&wide, at(&wide, "End")),
        (&wide, at(&wide, "End")),
    );
}

#[test]
fn formulas_keep_their_source_and_hover_targets_inside_the_grid() {
    let source =
        "|= Result {align=right} |= Pending |\n| **{{= 0.25 | percent}}** | {{= rate}} |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let fields = folio_format::Fields::from_json(br#"{"rate":{"type":"number"}}"#).unwrap();
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_package_fields(Some(Arc::new(fields)), cx)
        })
        .unwrap();
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let projection = editor.projection.as_ref().unwrap().borrow();
            let blocks = projection.blocks(0, false);
            assert_eq!(blocks.len(), 2);
            let cells = &blocks[1].table.as_ref().unwrap().cells;
            let view = editor.viewport.as_ref().unwrap();
            let row = view
                .rows
                .iter()
                .position(|row| row.source_row() == 1)
                .unwrap();
            let bounds: Vec<_> = view.filled_field_bounds(row).collect();
            assert_eq!(bounds.len(), 2);
            for (index, ((rendered, formula, expression), (offset, rect))) in [
                ("25%", "{{= 0.25 | percent}}", "0.25 | percent"),
                ("Unfilled formula", "{{= rate}}", "rate"),
            ]
            .into_iter()
            .zip(bounds)
            .enumerate()
            {
                let cell = &cells[index].block;
                assert_eq!(cell.text, rendered);
                let segment = &cell.segments[0];
                assert!(segment.atomic);
                assert_eq!(segment.style.role, folio_format::TextRole::Formula);
                assert_eq!(segment.source.start, offset);
                assert_eq!(&source[segment.source.clone()], formula);
                assert_eq!(
                    view.inline_tooltip_at(rect.center()),
                    Some(segment.source.clone())
                );
                assert!(view.fields_target(rect.center(), true).is_none());
                assert_eq!(
                    projection
                        .field_tooltip(segment.source.clone())
                        .unwrap()
                        .as_ref(),
                    expression
                );
            }
            assert!(cells[0].block.segments[0].style.bold);
            assert!(
                cells[1].block.segments[0].treatment
                    == crate::projection::Treatment::UnfilledFormula
            );
            assert_eq!(editor.bytes(), source.as_bytes());
        })
        .unwrap();
}

#[test]
fn folio_clipboard_preserves_formula_pipes_and_escapes_literal_cell_pipes() {
    const COPY: &str = "{{= 0.25 | percent}} and X\\|Y";
    let source = format!("{COPY}\n\n|= Result |\n| Body |\n");
    let (mut cx, window) = open_drag_page(&source, true, 450.);
    select(
        &mut cx,
        window,
        Selection {
            anchor: 0,
            head: COPY.len(),
        },
    );
    action(&mut cx, window, command::Copy);
    let before = at(&source, "Body");
    select(&mut cx, window, before);
    action(&mut cx, window, command::Paste);
    let pasted = source.replace("Body", "{{= 0.25 | percent}} and X\\|YBody");
    let after = Selection::caret(before.head + COPY.len());
    check_edit(&mut cx, window, (&source, before), (&pasted, after));
    window
        .update(&mut cx, |editor, window, cx| {
            editor.paste(ClipboardItem::new_string("{{= 1 + 2}}".into()), window, cx);
        })
        .unwrap();
    let literal = pasted.replace("YBody", "Y\\{{= 1 + 2}}Body");
    check_edit(
        &mut cx,
        window,
        (&pasted, after),
        (&literal, point_after(&literal, "\\{{= 1 + 2}}")),
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]
    #[test]
    fn a_cell_shows_what_is_typed_in_it(
        keys in prop::collection::vec(
            prop::sample::select(vec!["a", "b", " ", "\\", "<", "^", "=", "|", "\n"]),
            1..12,
        ),
        filled in any::<bool>(),
    ) {
        // Two of these are a style, and a backslash before one is an escape.
        let typed = keys.concat();
        prop_assume!(["^", "="].iter().all(|&mark| typed.matches(mark).count() < 2));
        prop_assume!(["\\\\", "\\<", "\\^", "\\="].iter().all(|escape| !typed.contains(escape)));
        let source = if filled { "|= H |\n| z |\n" } else { "|= H |\n| |\n" };
        let (mut cx, window) = open_drag_page(source, true, 450.);
        let start = if filled { source.find('z').unwrap() } else { source.rfind("| |").unwrap() + 2 };
        select(&mut cx, window, Selection::caret(start));
        for text in &keys {
            match *text {
                "\n" => key(&mut cx, window, "enter"),
                text => type_text(&mut cx, window, text),
            }
        }
        let shown = window.update(&mut cx, |editor, _, _| {
            let projection = editor.projection.as_ref().unwrap().borrow();
            projection.blocks(0, false)[1].table.as_ref().unwrap().cells[0].block.text.clone()
        }).unwrap();
        // Spaces at the ends of a line are not part of it.
        let lines = |text: &str| {
            text.split('\n').map(|line| line.trim().to_owned()).collect::<Vec<_>>()
        };
        let typed = typed + if filled { "z" } else { "" };
        let bytes = window.update(&mut cx, |editor, _, _| editor.bytes()).unwrap();
        prop_assert_eq!(lines(&shown), lines(&typed), "{:?}", String::from_utf8(bytes));
    }
}

#[test]
fn a_copy_reaches_across_the_lines_of_a_cell() {
    let source = "|= H |\n| one \\ two |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let selection = Selection {
        anchor: source.find("one").unwrap(),
        head: source.find("two").unwrap() + 3,
    };
    select(&mut cx, window, selection);
    action(&mut cx, window, command::Copy);
    let copied = cx.update(|cx| cx.read_from_clipboard().unwrap());
    assert_eq!(copied.text().unwrap(), "one\ntwo");
}

#[test]
fn a_space_at_the_end_of_a_cell_is_kept_and_deleted() {
    let source = "|= H |\n| a |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    select(&mut cx, window, point_after(source, "| a"));
    type_text(&mut cx, window, " ");
    let spaced = "|= H |\n| a  |\n";
    check(&mut cx, window, spaced, point_after(spaced, "| a "));
    action(&mut cx, window, command::Backspace);
    check(&mut cx, window, source, point_after(source, "| a"));
    type_text(&mut cx, window, " ");
    type_text(&mut cx, window, "b");
    let typed = "|= H |\n| a b |\n";
    check(&mut cx, window, typed, point_after(typed, "| a b"));
}

#[test]
fn typing_continues_in_a_style_that_was_just_turned_on() {
    let source = "|= H |\n| **** |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    select(&mut cx, window, point_after(source, "| **"));
    for text in ["x", " ", "y"] {
        type_text(&mut cx, window, text);
    }
    let typed = "|= H |\n| **x y** |\n";
    check(&mut cx, window, typed, point_after(typed, "x y"));
}

/// Where the right edge of a column is, in the row of a source line, and the
/// room of its table.
fn column_edge(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    line: u32,
    column: usize,
) -> (Point<Pixels>, Pixels) {
    draw(cx, window);
    window
        .update(cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let row = view
                .rows
                .iter()
                .find(|row| row.source_row() == line)
                .unwrap();
            let rows = view.drag_row_bounds(row);
            let y = (rows.start + rows.end) / 2.;
            let mut x = view.layout.text_left;
            while x < view.layout.bounds.right() + px(8.) {
                if let Some((grid, edge)) = view.column_edge_at(point(x, y))
                    && edge == column
                {
                    return (point(x + px(4.), y), grid.view_width);
                }
                x += px(0.5);
            }
            panic!("no edge of column {column}");
        })
        .unwrap()
}

fn mouse(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, event: PlatformInput) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(event, cx);
    })
    .unwrap();
    draw(cx, window);
}

fn press(at: Point<Pixels>, click_count: usize) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        click_count,
        ..Default::default()
    })
}

fn pull(at: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: at,
        pressed_button: Some(MouseButton::Left),
        ..Default::default()
    })
}

fn release(at: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        click_count: 1,
        ..Default::default()
    })
}

#[test]
fn a_column_follows_the_pointer_and_is_written_once() {
    let source =
        "Before\r\n|= Item {width=50%} |= Fee {width=50% align=right} |\r\n| A | 3 |\r\nAfter\r\n";
    let (mut cx, window) = open_drag_page(source, true, 600.);
    let caret = at(&source.replace("\r\n", "\n"), "After");
    select(&mut cx, window, caret);
    let (from, room) = column_edge(&mut cx, window, 2, 0);
    mouse(&mut cx, window, press(from, 1));
    // The edge is under the pointer at every step, and nothing is written yet.
    for step in 1..=20 {
        let to = from + point(room * (step as f32 / 100.), px(step as f32));
        mouse(&mut cx, window, pull(to));
        let (edge, _) = column_edge(&mut cx, window, 1, 0);
        assert!((edge.x - to.x).abs() <= px(1.), "step {step}");
        check(&mut cx, window, source, caret);
    }
    let to = from + point(room * 0.2, px(0.));
    mouse(&mut cx, window, release(to));
    let dragged = source
        .replacen("width=50%", "width=70%", 1)
        .replace("width=50% align=right", "width=30% align=right");
    check_edit(&mut cx, window, (source, caret), (&dragged, caret));
    let (edge, _) = column_edge(&mut cx, window, 2, 0);
    assert!((edge.x - to.x).abs() <= px(1.));

    // The neighbour keeps some room, and the last edge stays on the page.
    for (column, by, expected) in [
        (
            0,
            0.9,
            "|= Item {width=89%} |= Fee {width=11% align=right} |",
        ),
        (
            1,
            0.5,
            "|= Item {width=89%} |= Fee {width=11% align=right} |",
        ),
        (
            0,
            -0.49,
            "|= Item {width=40%} |= Fee {width=60% align=right} |",
        ),
        (
            1,
            -0.3,
            "|= Item {width=40%} |= Fee {width=30% align=right} |",
        ),
    ] {
        let (from, room) = column_edge(&mut cx, window, 2, column);
        mouse(&mut cx, window, press(from, 1));
        let to = from + point(room * by, px(0.));
        mouse(&mut cx, window, pull(to));
        mouse(&mut cx, window, release(to));
        let expected = format!("Before\r\n{expected}\r\n| A | 3 |\r\nAfter\r\n");
        let caret = at(&expected.replace("\r\n", "\n"), "After");
        check(&mut cx, window, &expected, caret);
    }

    // Escape puts the edge back, and so does pulling it back.
    let (from, room) = column_edge(&mut cx, window, 2, 0);
    let before = window
        .update(&mut cx, |editor, _, _| editor.bytes())
        .unwrap();
    let before = String::from_utf8(before.to_vec()).unwrap();
    let caret = at(&before.replace("\r\n", "\n"), "After");
    mouse(&mut cx, window, press(from, 1));
    mouse(&mut cx, window, pull(from + point(room * 0.1, px(0.))));
    key(&mut cx, window, "escape");
    mouse(&mut cx, window, release(from + point(room * 0.1, px(0.))));
    check(&mut cx, window, &before, caret);
    assert!((column_edge(&mut cx, window, 2, 0).0.x - from.x).abs() <= px(1.));
    mouse(&mut cx, window, press(from, 1));
    mouse(&mut cx, window, pull(from + point(room * 0.1, px(0.))));
    mouse(&mut cx, window, release(from));
    check(&mut cx, window, &before, caret);

    // A double click leaves the columns to their content.
    mouse(&mut cx, window, press(from, 2));
    mouse(&mut cx, window, release(from));
    let fitted = "Before\r\n|= Item |= Fee {align=right} |\r\n| A | 3 |\r\nAfter\r\n";
    let after = at(&fitted.replace("\r\n", "\n"), "After");
    check_edit(&mut cx, window, (&before, caret), (fitted, after));
}

#[test]
fn a_table_without_headers_has_sized_and_placed_columns_too() {
    let source = "| | Buyer |\n| Name | Ann |\n";
    let (mut cx, window) = open_drag_page(source, true, 600.);
    let caret = at(source, "Ann");
    select(&mut cx, window, caret);
    let (from, room) = column_edge(&mut cx, window, 1, 0);
    mouse(&mut cx, window, press(from, 1));
    let to = from + point(-room, px(0.));
    mouse(&mut cx, window, pull(to));
    mouse(&mut cx, window, release(to));
    let sized = "| {width=11%} | Buyer {width=89%} |\n| Name | Ann |\n";
    check_edit(&mut cx, window, (source, caret), (sized, at(sized, "Ann")));
    run(&mut cx, window, TableCommand::Align(ColumnAlignment::Right));
    let placed = "| {width=11%} | Buyer {width=89% align=right} |\n| Name | Ann |\n";
    check(&mut cx, window, placed, at(placed, "Ann"));

    // Text typed in a cell that only has a width goes before it.
    let empty = Selection::caret(1);
    select(&mut cx, window, empty);
    key(&mut cx, window, "tab");
    key(&mut cx, window, "shift-tab");
    type_text(&mut cx, window, "Of");
    let typed = placed.replacen("| {", "|Of {", 1);
    check(&mut cx, window, &typed, point_after(&typed, "Of"));
    action(&mut cx, window, command::Undo);

    // The row that says it goes, and what it says about the columns stays.
    select(&mut cx, window, at(placed, "Buyer"));
    run(&mut cx, window, TableCommand::DeleteRow);
    let kept = "| Name {width=11%} | Ann {width=89% align=right} |\n";
    check_edit(
        &mut cx,
        window,
        (placed, at(placed, "Buyer")),
        (kept, at(kept, "Ann")),
    );

    // A new column takes half of the one beside it.
    run(&mut cx, window, TableCommand::InsertColumnRight);
    let wider = "| Name {width=11%} | Ann {width=45% align=right} | {width=44%} |\n";
    let new = Selection::caret(wider.find(" {width=44").unwrap());
    check(&mut cx, window, wider, new);
    run(&mut cx, window, TableCommand::FitColumns);
    let fitted = "| Name | Ann {align=right} | |\n";
    check(
        &mut cx,
        window,
        fitted,
        Selection::caret(fitted.rfind(" |").unwrap()),
    );
}

#[test]
fn columns_and_rows_are_added_and_moved_at_the_edges_of_a_table() {
    let source = "Before\r\n|= A |= B {width=20%} |= C |\r\n| 1 | 2 | 3 |\r\n";
    let (mut cx, window) = open_drag_page(source, true, 600.);
    let caret = Selection::caret(0);
    select(&mut cx, window, caret);
    let rows = |cx: &mut HeadlessAppContext| {
        draw(cx, window);
        window
            .update(cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                view.table_rows().collect::<Vec<_>>()
            })
            .unwrap()
    };
    let head = &rows(&mut cx)[0];
    let middle = |column: usize| (head.edges[column] + head.edges[column + 1]) / 2.;
    let grip = |column| point(middle(column), head.top);

    // Pulled over the middle of the last one, and back again with one undo.
    mouse(&mut cx, window, press(grip(0), 1));
    let end = point(middle(2) + px(4.), head.top + px(30.));
    mouse(&mut cx, window, pull(end));
    mouse(&mut cx, window, release(end));
    let moved = "Before\r\n|= B {width=20%} |= C |= A |\r\n| 2 | 3 | 1 |\r\n";
    let after = window
        .update(&mut cx, |editor, _, _| editor.selections()[0])
        .unwrap();
    check_edit(&mut cx, window, (source, caret), (moved, after));
    action(&mut cx, window, command::Undo);

    // Escape puts it back, and so does a place beside its own.
    for cancels in [true, false] {
        mouse(&mut cx, window, press(grip(0), 1));
        let to = grip(0) + point(px(20.), px(0.));
        let to = if cancels { end } else { to };
        mouse(&mut cx, window, pull(to));
        if cancels {
            key(&mut cx, window, "escape");
        }
        mouse(&mut cx, window, release(to));
        check(&mut cx, window, source, caret);
    }

    let circle = point(head.edges[1], head.top);
    mouse(&mut cx, window, press(circle, 1));
    mouse(&mut cx, window, release(circle));
    let wider = "Before\r\n|= A |= |= B {width=20%} |= C |\r\n| 1 | | 2 | 3 |\r\n";
    let bytes = window.update(&mut cx, |editor, _, _| editor.bytes());
    assert_eq!(String::from_utf8_lossy(&bytes.unwrap()), wider);
    action(&mut cx, window, command::Undo);

    let circle = point(head.left - px(9.), head.bottom);
    mouse(&mut cx, window, press(circle, 1));
    mouse(&mut cx, window, release(circle));
    let longer = source.replace("|\r\n| 1", "|\r\n| | | |\r\n| 1");
    let bytes = window.update(&mut cx, |editor, _, _| editor.bytes());
    assert_eq!(String::from_utf8_lossy(&bytes.unwrap()), longer);
}

#[test]
fn sorting_a_table_keeps_the_caret_in_its_row() {
    let source = "|= A |= B |\n| x | 10 |\n| y | 9 |\n| z | |\n";
    let (mut cx, window) = open_drag_page(source, true, 450.);
    let before = at(source, "10");
    select(&mut cx, window, before);
    run(&mut cx, window, TableCommand::Sort { descending: false });
    let sorted = "|= A |= B |\n| y | 9 |\n| x | 10 |\n| z | |\n";
    let after = Selection::caret(sorted.find("10").unwrap());
    check_edit(&mut cx, window, (source, before), (sorted, after));
}
