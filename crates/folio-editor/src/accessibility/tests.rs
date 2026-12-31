use std::sync::Arc;

use gpui_kit::{
    AppContext, HeadlessAppContext, Window, WindowHandle,
    accesskit::{
        Action, Node, NodeId, Role, TextDirection, TextPosition, TextSelection, Tree, TreeId,
        TreeUpdate,
    },
    px, size,
};

use super::{Editor, Frame, Selection, Text, unique_change};

fn fixture(bytes: &[u8], rich: bool) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let mut cx = HeadlessAppContext::with_platform(
        #[cfg(target_os = "macos")]
        Arc::new(gpui_apple::AppleTextSystem::new()),
        #[cfg(target_os = "windows")]
        gpui_kit::platform::current_platform(false).text_system(),
        Arc::new(()),
        || Ok(None),
    );
    let window = cx
        .open_window(size(px(270.), px(130.)), |_, cx| {
            cx.new(|cx| {
                let mut editor = Editor::from_bytes(bytes, cx).unwrap();
                if rich {
                    editor.set_formatted(
                        Some(crate::FormattedOptions {
                            show_markup: false,
                            dark: false,
                            page_break: "Page break".into(),
                            repeat: crate::tests::repeat_label(),
                            repeat_end: "End of repeat".into(),
                            header: "Header".into(),
                            footer: "Footer".into(),
                            text_box: "Text box".into(),
                            line: "Line".into(),
                            contents: "Contents".into(),
                            repeated_contents: "Repeated contents".into(),
                            start_tag: "Start".into(),
                            unchecked_tag: Some("".into()),
                            figure_width_unit: "%".into(),
                            drag_table: "".into(),
                            drag_table_row: "".into(),
                        }),
                        cx,
                    );
                    let mut fields = folio_format::Fields::default();
                    fields.set("buyer", "Harbor Analytics").unwrap();
                    editor.set_package_fields(Some(Arc::new(fields)), cx);
                }
                editor
            })
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    (cx, window)
}

fn capture(editor: &Editor, window: &Window) -> (Text, Frame) {
    let text = Text::capture(editor, editor.accessibility.borrow().scope, None);
    let frame = Frame::new(
        &text,
        editor.accessibility.borrow().scope,
        editor.document.primary(),
        editor.viewport.as_ref().unwrap(),
        editor.visible_bounds,
        window.scale_factor(),
    );
    (text, frame)
}

fn display_position(text: &Text, frame: &Frame, offset: usize) -> TextPosition {
    for run in &frame.runs {
        let part = &text.parts[run.part];
        for character in run.characters.clone() {
            if part.value_start + part.boundaries[character].0 == offset {
                return TextPosition {
                    node: run.id,
                    character_index: character - run.characters.start,
                };
            }
        }
    }
    let run = frame.runs.last().unwrap();
    TextPosition {
        node: run.id,
        character_index: run.characters.len(),
    }
}

#[test]
fn text_runs_cover_offscreen_lines_wraps_and_unicode() {
    let source = format!(
        "A 🎉 e\u{301} שלום. {}\n\n{}offscreen\n",
        "Words that should wrap. ".repeat(9),
        "Filler line\n".repeat(75)
    );
    let (mut cx, window) = fixture(source.as_bytes(), false);
    window
        .update(&mut cx, |editor, window, _| {
            let (text, frame) = capture(editor, window);
            assert_eq!(
                frame
                    .runs
                    .iter()
                    .map(|run| run.node.as_ref().unwrap().value().unwrap())
                    .collect::<String>(),
                source
            );
            assert_eq!(frame.by_id.len(), frame.runs.len());
            let coordinates = |offset| {
                let position = display_position(&text, &frame, offset);
                let run = frame.runs[frame.by_id[&position.node]]
                    .node
                    .as_ref()
                    .unwrap();
                (position, run)
            };
            let (emoji, emoji_run) = coordinates(source.find('🎉').unwrap());
            assert_eq!(emoji_run.character_lengths()[emoji.character_index], 4);
            let (accent, accent_run) = coordinates(source.find("e\u{301}").unwrap());
            assert_eq!(accent_run.character_lengths()[accent.character_index], 3);
            let (_, rtl) = coordinates(source.find('ש').unwrap());
            assert_eq!(rtl.text_direction(), Some(TextDirection::RightToLeft));
            assert!(rtl.bounds().is_some() && rtl.character_positions().is_some());
            assert!(frame.runs.iter().any(|run| {
                let part = &text.parts[run.part];
                part.source.start == 0
                    && run.characters.start > 0
                    && run.node.as_ref().unwrap().previous_on_line().is_none()
            }));
            let (_, offscreen) = coordinates(source.find("offscreen").unwrap());
            assert!(offscreen.bounds().is_none());
            let last = frame.runs.last().unwrap();
            assert_eq!(last.node.as_ref().unwrap().value(), Some(""));
        })
        .unwrap();
}

#[test]
fn range_edits_preserve_mixed_endings_selection_and_history() {
    let source = "# Agreement\r\n\nPay **now** to {{buyer}}.\r\nEscape \\* literally.\r";
    let (mut cx, window) = fixture(source.as_bytes(), true);
    window
        .update(&mut cx, |editor, window, cx| {
            let (text, frame) = capture(editor, window);
            assert_eq!(
                text.value,
                "Agreement\n\nPay now to Harbor Analytics.\nEscape * literally.\n"
            );
            let at = text.value.find("now").unwrap();
            let selection = TextSelection {
                anchor: display_position(&text, &frame, at + 3),
                focus: display_position(&text, &frame, at),
            };
            let field = text.value.find("Harbor").unwrap();
            let inside = display_position(&text, &frame, field + 2);
            let field_start = editor.snapshot().text().find("{{buyer}}").unwrap();
            assert_eq!(frame.source_at(&text, inside), Some(field_start));
            let scope = editor.accessibility.borrow().scope;
            {
                let mut semantics = editor.accessibility.borrow_mut();
                semantics.document = Some(text);
                semantics.frame = Some(frame);
            }
            let source_selection = editor.accessible_selection(scope, selection).unwrap();
            assert!(source_selection.anchor > source_selection.head);
            editor.set_selections(vec![source_selection], window, cx);
            editor.accessible_replace(source_selection, "soon", window, cx);
            assert_eq!(editor.bytes(), source.replace("now", "soon").as_bytes());
            let after = editor.document.primary();
            assert_eq!(after.anchor, after.head);
            assert_eq!(
                &editor.snapshot().text()[after.head - 4..after.head],
                "soon"
            );
            editor.undo_or_redo(false, window, cx);
            assert_eq!(editor.bytes(), source.as_bytes());
            assert_eq!(editor.selections(), [source_selection]);
            editor.undo_or_redo(true, window, cx);
            assert_eq!(editor.bytes(), source.replace("now", "soon").as_bytes());
            assert_eq!(editor.selections(), [after]);

            editor.set_formatted(None, cx);
            let (text, frame) = capture(editor, window);
            let mut semantics = editor.accessibility.borrow_mut();
            semantics.document = Some(text);
            semantics.frame = Some(frame);
            drop(semantics);
            assert!(editor.accessible_selection(scope, selection).is_none());
        })
        .unwrap();
}

#[test]
fn value_requests_use_selection_or_one_unambiguous_change() {
    let source = "alpha\r\n**beta**\rgamma\n";
    let (mut cx, window) = fixture(source.as_bytes(), true);
    window
        .update(&mut cx, |editor, window, cx| {
            let (text, frame) = capture(editor, window);
            {
                let mut semantics = editor.accessibility.borrow_mut();
                semantics.document = Some(text);
                semantics.frame = Some(frame);
            }
            editor.accessible_set_value("alpha\nBETa\ngamma\n", window, cx);
            assert_eq!(editor.bytes(), b"alpha\r\n**BETa**\rgamma\n");
            let after = editor.document.primary();
            editor.undo_or_redo(false, window, cx);
            assert_eq!(editor.bytes(), source.as_bytes());
            assert_eq!(editor.selections(), [Selection::caret(0)]);
            editor.undo_or_redo(true, window, cx);
            assert_eq!(editor.bytes(), b"alpha\r\n**BETa**\rgamma\n");
            assert_eq!(editor.selections(), [after]);
        })
        .unwrap();
    assert_eq!(unique_change("aaa", "aa"), None);
    assert_eq!(unique_change("aba", "aca"), Some(1..2));
}

#[test]
fn empty_lines_in_a_cell_are_read_once() {
    for cell in [
        "A \\ \\ B",
        "\\ A",
        "A \\ ",
        "A \\ \\ \\ B",
        "\\ \\ A \\ \\ ",
    ] {
        let source = format!("|= One |= Two |\n| First | {cell} |\n\nEnd.\n");
        for rich in [false, true] {
            let (mut cx, window) = fixture(source.as_bytes(), rich);
            window
                .update(&mut cx, |editor, window, _| {
                    let (text, frame) = capture(editor, window);
                    let read = frame.runs.iter().map(|run| {
                        assert!(!run.characters.is_empty() || text.parts[run.part].runs.len() == 1);
                        run.node.as_ref().unwrap().value().unwrap()
                    });
                    assert_eq!(read.collect::<String>(), text.value, "{cell:?} {rich}");
                })
                .unwrap();
        }
    }
}

#[test]
fn unchanged_runs_rebase_while_replaced_runs_retire() {
    let source = "First\nMiddle 🎉\nLast\n";
    let (mut cx, window) = fixture(source.as_bytes(), false);
    window
        .update(&mut cx, |editor, window, cx| {
            let (old_text, old_frame) = capture(editor, window);
            let first = old_frame.runs[0].id;
            let middle = display_position(&old_text, &old_frame, source.find("Middle").unwrap());
            editor.replace_match(0..5, "A longer first line", window, cx);
            let text = Text::capture(editor, editor.accessibility.borrow().scope, Some(old_text));
            let frame = Frame::new(
                &text,
                editor.accessibility.borrow().scope,
                editor.document.primary(),
                editor.viewport.as_ref().unwrap(),
                editor.visible_bounds,
                window.scale_factor(),
            );
            assert!(!frame.by_id.contains_key(&first));
            assert_eq!(
                frame.source_at(&text, middle),
                editor.snapshot().text().find("Middle")
            );
        })
        .unwrap();
}

#[test]
fn document_structure_shares_one_wrapped_unicode_text_range() {
    let heading = "A long heading 🎉 e\u{301} that should wrap over several rows.";
    let source = format!(
        "### {heading} {{#schedule}}\n\n|= Party 🎉 | Início |\n| 東京 | = literal |\n| Buyer |\n| Payment |= Due e\u{301} |\n\n\
        #. Pay {{start=5}}\n7. Deliver\n\n\
        See [café](https://example.test/) and [schedule](#schedule) for {{{{buyer}}}} and {{{{=1+2}}}}.\n\n\
        ![Firma](assets/signature.png)\n\n```rust\nlet due = 3;\n```\n"
    );
    for rich in [false, true] {
        let (mut cx, window) = fixture(source.as_bytes(), rich);
        window
            .update(&mut cx, |editor, window, _| {
                let (text, frame) = capture(editor, window);
                let root = NodeId(0);
                let mut parent = Node::new(Role::MultilineTextInput);
                parent.set_children(frame.children);
                parent.set_text_selection(frame.selection);
                let tree = accesskit_consumer::Tree::new(
                    TreeUpdate {
                        tree: Some(Tree::new(root)),
                        tree_id: TreeId::ROOT,
                        focus: root,
                        nodes: std::iter::once((root, parent))
                            .chain(
                                frame
                                    .objects
                                    .iter()
                                    .map(|object| (object.id, object.node.clone())),
                            )
                            .chain(
                                frame
                                    .runs
                                    .into_iter()
                                    .map(|run| (run.id, run.node.unwrap())),
                            )
                            .collect(),
                    },
                    true,
                );
                let provider = tree.state().root();
                assert_eq!(provider.document_range().text(), text.value);
                let heading = provider
                    .children()
                    .find(|node| node.role() == Role::Heading)
                    .unwrap();
                assert_eq!(heading.data().level(), Some(3));
                assert!(heading.label().unwrap().contains("🎉 e\u{301}"));
                assert!(
                    heading
                        .children()
                        .filter(|run| run.data().bounds().is_some())
                        .count()
                        > 1
                );
                let table = provider
                    .children()
                    .find(|node| node.role() == Role::Table)
                    .unwrap();
                assert_eq!(table.data().row_count(), Some(4));
                assert_eq!(table.data().column_count(), Some(2));
                let rows = table
                    .children()
                    .filter(|node| node.role() == Role::Row)
                    .collect::<Vec<_>>();
                let cell = |row: usize, column: usize| {
                    rows[row]
                        .children()
                        .find(|node| node.data().column_index() == Some(column))
                        .unwrap()
                };
                assert_eq!(cell(0, 0).role(), Role::ColumnHeader);
                assert_eq!(cell(0, 1).role(), Role::Cell);
                assert_eq!(cell(1, 0).label().as_deref(), Some("東京"));
                let local_id = |id| tree.state().locate_node(id).unwrap().0;
                assert_eq!(
                    cell(1, 0).data().described_by(),
                    [local_id(cell(0, 0).id())]
                );
                assert_eq!(
                    cell(1, 1).data().described_by(),
                    [local_id(cell(3, 1).id())]
                );
                assert_eq!(cell(3, 1).label().as_deref(), Some("Due e\u{301}"));
                assert_eq!(cell(3, 1).role(), Role::ColumnHeader);
                assert_eq!(cell(3, 1).data().row_index(), Some(3));
                assert!(
                    rows[2]
                        .children()
                        .all(|node| node.data().column_index() != Some(1))
                );
                let links = provider
                    .children()
                    .filter(|node| node.role() == Role::Link)
                    .collect::<Vec<_>>();
                assert_eq!(links[0].label().as_deref(), Some("café"));
                assert_eq!(links[0].url(), Some("https://example.test/"));
                assert_eq!(
                    links[1].description().as_deref(),
                    Some("Reference target #schedule")
                );
                for (name, token) in [
                    ("Label schedule", "schedule}"),
                    ("Start value 5", "5}"),
                    ("Field buyer", "buyer}}"),
                    ("Formula 1+2", "1+2"),
                    ("Picture description Firma", "Firma"),
                    ("Code language rust", "rust"),
                    ("Automatic clause number", "#. Pay"),
                    ("Typed clause number 7.", "7. Deliver"),
                ] {
                    let object = frame
                        .objects
                        .iter()
                        .find(|object| object.node.label() == Some(name))
                        .unwrap_or_else(|| panic!("missing {name}"));
                    assert!(object.node.supports_action(Action::Click));
                    assert!(
                        source[object.offset.unwrap()..].starts_with(token),
                        "{name} anchor"
                    );
                    assert_eq!(object.node.children(), []);
                }
            })
            .unwrap();
    }
}

#[test]
fn literal_files_keep_the_text_range_without_folio_objects() {
    let source = "# Plain heading marker\n|= Party | Pay {{buyer}} |\n";
    let (mut cx, window) = fixture(source.as_bytes(), false);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_accessible_structure(false, cx);
            let (text, frame) = capture(editor, window);
            assert_eq!(text.value, source);
            assert!(frame.objects.is_empty());
            assert_eq!(frame.children.len(), frame.runs.len());
        })
        .unwrap();
}
