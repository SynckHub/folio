use std::time::{Duration, Instant};

use gpui_kit::{
    Entity, Modifiers, Pixels, Point, ScrollDelta, ScrollEvent, TouchPhase, VisualTestContext,
    point, px, size,
};

use crate::{
    Affinity, Caret, EditKind, Editor, FormattedOptions, Selection,
    document::{Document, grapheme},
};

pub(crate) fn repeat_label() -> crate::RepeatLabel {
    crate::RepeatLabel(|head| {
        let count = head
            .count
            .map(|count| format!(" \u{b7} {count}"))
            .unwrap_or_default();
        format!("For each {} in {}{count}", head.name, head.from).into()
    })
}

fn document(text: &str) -> Document {
    Document::from_bytes(text.as_bytes()).unwrap()
}

fn type_text(document: &mut Document, text: &str, at: Instant) {
    document.replace(document.selections(), text, EditKind::Typing(at));
}

#[test]
fn one_undo_removes_the_entire_typing_burst() {
    let mut doc = document(".");
    let at = Instant::now();
    for (index, ch) in "agreement".char_indices() {
        type_text(
            &mut doc,
            &ch.to_string(),
            at + Duration::from_millis(index as u64 * 70),
        );
    }
    assert_eq!(doc.bytes(), b"agreement.");
    assert_eq!(doc.primary(), Selection::caret(9));
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b".");
    assert_eq!(doc.primary(), Selection::caret(0));
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"agreement.");
    assert_eq!(doc.primary(), Selection::caret(9));
}

#[test]
fn pause_movement_and_command_break_the_typing_group() {
    let mut doc = document("");
    let at = Instant::now();
    type_text(&mut doc, "a", at);
    type_text(&mut doc, "b", at + Duration::from_millis(300));
    doc.set_selections(vec![Selection::caret(0)], Affinity::After);
    type_text(&mut doc, "c", at + Duration::from_millis(310));
    doc.replace(doc.selections(), "\n", EditKind::Command);
    type_text(&mut doc, "d", at + Duration::from_millis(320));
    assert_eq!(doc.bytes(), b"c\ndab");
    for (source, selection) in [("c\nab", 2), ("cab", 1), ("ab", 0), ("a", 1), ("", 0)] {
        doc.undo_or_redo(false);
        assert_eq!(doc.bytes(), source.as_bytes());
        assert_eq!(doc.primary(), Selection::caret(selection));
    }
    for (source, selection) in [("a", 1), ("ab", 2), ("cab", 1), ("c\nab", 2), ("c\ndab", 3)] {
        doc.undo_or_redo(true);
        assert_eq!(doc.bytes(), source.as_bytes());
        assert_eq!(doc.primary(), Selection::caret(selection));
    }
}

#[test]
fn undo_and_redo_restore_directed_selections_and_discard_redo_on_a_new_edit() {
    let mut doc = document("one two three");
    let before = vec![
        Selection { anchor: 7, head: 4 },
        Selection { anchor: 0, head: 3 },
    ];
    let after = vec![Selection::caret(5), Selection::caret(2)];
    doc.set_selections(before.clone(), Affinity::After);
    let edits = doc.replace(doc.selections(), "é", EditKind::Command);
    assert_eq!(doc.bytes(), "é é three".as_bytes());
    assert_eq!(doc.selections(), after);
    assert_eq!(
        edits
            .iter()
            .map(|edit| (edit.old.clone(), edit.new.clone()))
            .collect::<Vec<_>>(),
        [(0..3, 0..2), (4..7, 3..5)]
    );
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"one two three");
    assert_eq!(doc.selections(), before);
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), "é é three".as_bytes());
    assert_eq!(doc.selections(), after);
    doc.undo_or_redo(false);
    type_text(&mut doc, "X", Instant::now());
    assert!(doc.undo_or_redo(true).0.is_empty());
    assert_eq!(doc.bytes(), b"X X three");
}

#[test]
fn anchors_keep_their_side_of_an_insertion() {
    let mut doc = document("AB");
    let left = doc.buffer.anchor_before(1);
    let right = doc.buffer.anchor_after(1);
    doc.set_selections(vec![Selection::caret(1)], Affinity::After);
    type_text(&mut doc, "é", Instant::now());
    assert_eq!(left.to_offset(&doc.buffer), 1);
    assert_eq!(right.to_offset(&doc.buffer), 3);
    assert_eq!(doc.bytes(), "AéB".as_bytes());
}

#[test]
fn backspace_deletes_the_whole_flag() {
    let mut doc = document("A🇪🇸");
    let end = doc.buffer.len();
    doc.set_selections(vec![Selection::caret(end)], Affinity::After);
    let start = grapheme(&doc.buffer, end, false);
    assert_eq!(start, 1);
    doc.replace(
        vec![Selection {
            anchor: end,
            head: start,
        }],
        "",
        EditKind::Command,
    );
    assert_eq!(doc.bytes(), b"A");
    assert_eq!(doc.primary(), Selection::caret(1));
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), "A🇪🇸".as_bytes());
    assert_eq!(doc.primary(), Selection::caret(end));
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"A");
    assert_eq!(doc.primary(), Selection::caret(1));
}

#[test]
fn ranges_clip_surrogate_pairs_and_preserve_accented_letters() {
    let doc = document("é🌍e\u{301}");
    assert_eq!(doc.buffer.utf16_range(2..6), 1..3);
    assert_eq!(doc.buffer.byte_range(0..1), 0..2);
    assert_eq!(doc.buffer.byte_range(2..3), 2..6);
    assert_eq!(doc.buffer.byte_range(2..2), 2..2);
    assert_eq!(doc.buffer.byte_range(3..5), 6..9);
    assert_eq!(doc.buffer.byte_range(10..20), 9..9);
}

#[test]
fn round_trips_original_bytes_for_all_supported_line_endings_and_bom() {
    for source in [
        &b""[..],
        b"abc",
        b"a\nb\n",
        b"a\r\nb\r\n",
        b"a\rb\r",
        b"\xef\xbb\xbf",
        b"\xef\xbb\xbfa\nb\n",
        b"\xef\xbb\xbfa\r\nb\r\n",
        b"a\nb\r\nc\r\n",
        b"\xef\xbb\xbfa\nb\r\nc\r\n",
    ] {
        let doc = Document::from_bytes(source).unwrap();
        assert_eq!(doc.bytes(), source);
    }
    assert!(Document::from_bytes(b"\xff").is_err());
}

#[test]
fn edits_keep_outside_endings_and_adopt_the_insertion_lines_ending() {
    for (source, at, expected) in [
        ("\u{feff}a\r\nb\r\nc\r\n", 0, "\u{feff}é\r\na\r\nb\r\nc\r\n"),
        ("\u{feff}a\nb\r\nc\r\n", 0, "\u{feff}é\na\nb\r\nc\r\n"),
        ("a\r\nb\nc\r\n", 2, "a\r\né\nb\nc\r\n"),
        ("a\rb\nc", 4, "a\rb\né\rc"),
        ("abc", 0, "é\nabc"),
    ] {
        let mut doc = document(source);
        let before = Selection::caret(at);
        let after = Selection::caret(at + 3);
        doc.set_selections(vec![before], Affinity::After);
        type_text(&mut doc, "é\r\n", Instant::now());
        assert_eq!(doc.bytes(), expected.as_bytes());
        assert_eq!(doc.primary(), after);
        doc.undo_or_redo(false);
        assert_eq!(doc.bytes(), source.as_bytes());
        assert_eq!(doc.primary(), before);
        doc.undo_or_redo(true);
        assert_eq!(doc.bytes(), expected.as_bytes());
        assert_eq!(doc.primary(), after);
    }
}

#[test]
fn deleting_between_cr_and_lf_joins_the_raw_bytes_and_reparses_one_ending() {
    let source = b"a\rb\nc\r";
    let mut doc = Document::from_bytes(source).unwrap();
    let before = Selection { anchor: 2, head: 3 };
    doc.set_selections(vec![before], Affinity::After);
    doc.replace(vec![before], "", EditKind::Command);
    assert_eq!(doc.bytes(), b"a\r\nc\r");
    assert_eq!(doc.buffer.text(), "a\nc\n");
    assert_eq!(doc.primary(), Selection::caret(2));
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), source);
    assert_eq!(doc.primary(), before);
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"a\r\nc\r");
    assert_eq!(doc.primary(), Selection::caret(2));
}

mod fidelity;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod headless;

#[test]
fn reload_of_only_the_file_encoding_undoes_between_text_transactions() {
    let mut doc = Document::from_bytes(b"one\n").unwrap();
    doc.replace(vec![Selection::caret(0)], "x", EditKind::Command);
    let previous = doc.selections();
    let revision = b"\xef\xbb\xbfxone\r\n";
    let (edits, changed_encoding) = doc.reload(revision, previous.clone()).unwrap();
    assert!(edits.is_empty());
    assert!(changed_encoding);
    assert_eq!(doc.bytes(), revision);
    assert_eq!(doc.selections(), previous);
    doc.replace(vec![Selection::caret(1)], "y", EditKind::Command);
    let after = doc.selections();
    assert_eq!(doc.bytes(), b"\xef\xbb\xbfxyone\r\n");

    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), revision);
    assert_eq!(doc.selections(), previous);
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"xone\n");
    assert_eq!(doc.selections(), previous);
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"one\n");
    assert_eq!(doc.selections(), [Selection::caret(0)]);

    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"xone\n");
    assert_eq!(doc.selections(), previous);
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), revision);
    assert_eq!(doc.selections(), previous);
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"\xef\xbb\xbfxyone\r\n");
    assert_eq!(doc.selections(), after);
}

#[gpui_kit::test]
fn small_upward_scroll_steps_reach_the_top(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Bounds, Point, WindowBounds, WindowOptions, prelude::*, px, size};

    let mut source = String::from("# Terms\n\n");
    for index in 0..60 {
        source.push_str(&format!("Paragraph {index}.\n\n"));
    }
    let opened = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(800.), px(400.)),
                })),
                ..Default::default()
            },
            cx,
            move |_, cx| {
                cx.new(|cx| {
                    let mut editor = crate::Editor::from_bytes(source.as_bytes(), cx).unwrap();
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
                    editor
                })
            },
        )
    });
    let (window, editor) = cx.foreground_executor().block_test(opened).unwrap();
    let draw = |cx: &mut gpui_kit::TestAppContext| {
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    };
    draw(cx);
    let scroll = |cx: &mut gpui_kit::TestAppContext, delta: f32| {
        cx.update_window(window, |_, window, cx| {
            editor.update(cx, |editor, _| editor.scroll_by(px(delta), window));
        })
        .unwrap();
        draw(cx);
    };
    scroll(cx, 600.);
    let top = |cx: &mut gpui_kit::TestAppContext| {
        cx.read(|cx| {
            let editor = editor.read(cx);
            (
                editor.scroll.anchor.to_offset(&editor.document.buffer),
                editor.scroll.inset,
            )
        })
    };
    assert!(top(cx).0 > 0);
    // Small trackpad steps upward must pass through every row to the top.
    for _ in 0..200 {
        scroll(cx, -7.);
    }
    assert_eq!(top(cx), (0, px(0.)));
}

#[gpui_kit::test]
fn trackpad_scrolls_after_typing_without_a_mouse_move(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::bind_keys(cx);
    });
    let (editor, cx) = scroll_test_editor(cx, true);
    cx.simulate_keystrokes("enter enter enter");
    cx.update(|window, cx| {
        assert!(window.last_input_was_keyboard());
        assert_eq!(editor.read(cx).selections(), vec![Selection::caret(3)]);
        window.draw(cx).clear(cx);
    });

    let top = cx.read(|cx| editor.read(cx).viewport.as_ref().unwrap().rows[0].range());
    trackpad(cx, -200., TouchPhase::Started);
    draw(cx);
    cx.read(|cx| {
        let editor = editor.read(cx);
        assert!(editor.viewport.as_ref().unwrap().rows[0].range().start > top.start);
        assert_eq!(editor.selections(), vec![Selection::caret(3)]);
    });
}

fn scroll_test_editor(
    cx: &mut gpui_kit::TestAppContext,
    formatted: bool,
) -> (Entity<Editor>, &mut VisualTestContext) {
    let source = "A paragraph.\n\n".repeat(60);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let mut editor = Editor::from_bytes(source.as_bytes(), cx).unwrap();
        editor.set_formatted(
            formatted.then(|| FormattedOptions {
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
        editor.focus.focus(window, cx);
        editor
    });
    cx.simulate_resize(size(px(800.), px(400.)));
    draw(cx);
    (editor, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn trackpad(cx: &mut VisualTestContext, dy: f32, touch_phase: TouchPhase) {
    cx.simulate_event(ScrollEvent {
        position: point(px(150.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        touch_phase,
        ..Default::default()
    });
}

fn wheel(cx: &mut VisualTestContext, dy: f32) {
    cx.simulate_event(ScrollEvent {
        position: point(px(150.), px(100.)),
        delta: ScrollDelta::Lines(point(0., dy)),
        ..Default::default()
    });
}

#[gpui_kit::test]
fn editor_trackpad_bounces_at_both_edges_in_both_views(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::base::ScrollbarHandle;

    for formatted in [false, true] {
        let app = &mut cx.new_app();
        app.update(gpui_kit::init);
        let (editor, cx) = scroll_test_editor(app, formatted);
        for direction in [1., -1.] {
            if direction < 0. {
                wheel(cx, -10_000.);
                draw(cx);
            }
            let (origin, edge, anchor, caret, click) = cx.read(|cx| {
                let editor = editor.read(cx);
                let view = editor.viewport.as_ref().unwrap();
                let handle = editor.scrollbar.handle();
                let offset = handle.offset().y;
                let end = handle.viewport_bounds().size.height - handle.content_size().height;
                assert_eq!(offset, if direction > 0. { px(0.) } else { end });
                if direction < 0. {
                    assert_eq!(view.bottom(), view.layout.bounds.bottom());
                }
                let target = view.hit(point(view.layout.text_left + px(22.), px(160.)));
                let click = caret_point(editor, target);
                (
                    view.layout.bounds.top(),
                    offset,
                    editor.scroll,
                    target,
                    click,
                )
            });

            wheel(cx, direction * 10.);
            draw(cx);
            assert_eq!(cx.read(|cx| caret_point(editor.read(cx), caret)), click);
            #[cfg(target_os = "macos")]
            {
                // Smooth mouse drivers can send precise pixels without phases.
                trackpad(cx, direction * 100., TouchPhase::Moved);
                draw(cx);
                assert_eq!(cx.read(|cx| caret_point(editor.read(cx), caret)), click);
            }
            trackpad(cx, 0., TouchPhase::Started);
            trackpad(cx, direction * 700., TouchPhase::Moved);
            draw(cx);
            let stretched = cx.read(|cx| {
                let editor = editor.read(cx);
                let view = editor.viewport.as_ref().unwrap();
                let displacement = view.layout.bounds.top() - origin;
                assert!(displacement.as_f32() * direction > 0.);
                assert_eq!(editor.scrollbar.handle().offset().y, edge);
                assert_eq!(editor.scroll.anchor, anchor.anchor);
                assert_eq!(editor.scroll.inset, anchor.inset);
                assert_eq!(editor.scroll.row_delta, anchor.row_delta);
                assert_eq!(
                    caret_point(editor, caret),
                    click + point(px(0.), displacement)
                );
                caret_point(editor, caret)
            });
            cx.simulate_click(stretched, Modifiers::default());
            cx.read(|cx| {
                assert_eq!(
                    editor.read(cx).selections(),
                    vec![Selection::caret(caret.offset)]
                );
            });

            trackpad(cx, 0., TouchPhase::Ended);
            trackpad(cx, direction * 80., TouchPhase::Moved);
            for _ in 0..64 {
                cx.executor().advance_clock(Duration::from_millis(16));
                draw(cx);
            }
            cx.read(|cx| {
                let editor = editor.read(cx);
                assert_eq!(
                    editor.viewport.as_ref().unwrap().layout.bounds.top(),
                    origin
                );
                assert_eq!(editor.scrollbar.handle().offset().y, edge);
                assert_eq!(caret_point(editor, caret), click);
            });
            cx.simulate_click(click, Modifiers::default());
            cx.read(|cx| {
                assert_eq!(
                    editor.read(cx).selections(),
                    vec![Selection::caret(caret.offset)]
                );
            });
        }
    }
}

fn caret_point(editor: &Editor, caret: Caret) -> Point<Pixels> {
    let bounds = editor
        .viewport
        .as_ref()
        .unwrap()
        .caret_bounds(caret)
        .unwrap();
    point(bounds.left(), bounds.center().y)
}

#[gpui_kit::test]
fn editor_trackpad_respects_reduce_motion(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::base::ScrollbarHandle;

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (editor, cx) = scroll_test_editor(cx, false);
    let origin = cx.read(|cx| {
        editor
            .read(cx)
            .viewport
            .as_ref()
            .unwrap()
            .layout
            .bounds
            .origin
    });
    trackpad(cx, 0., TouchPhase::Started);
    trackpad(cx, 100., TouchPhase::Moved);
    draw(cx);
    cx.read(|cx| {
        let editor = editor.read(cx);
        assert_eq!(
            editor.viewport.as_ref().unwrap().layout.bounds.origin,
            origin
        );
        assert_eq!(editor.scrollbar.handle().offset().y, px(0.));
    });
    trackpad(cx, -100., TouchPhase::Moved);
    draw(cx);
    cx.read(|cx| assert_eq!(editor.read(cx).scrollbar.handle().offset().y, px(-100.)));
}

proptest::proptest! {
    #[test]
    fn mixed_ending_transaction_preserves_bytes_outside_arbitrary_replacements(
        lines in proptest::collection::vec(("[a-z]{1,6}", 0usize..3), 2..12),
        first in 0u16..1000,
        second in 0u16..1000,
        insertion in "[x-z\n]{0,15}",
    ) {
        use proptest::{prop_assert_eq, prop_assume};

        let endings = ["\n", "\r", "\r\n"];
        let mut raw = String::new();
        let mut starts = Vec::new();
        let mut line_endings = Vec::new();
        for (i, (text, ending)) in lines.iter().enumerate() {
            starts.extend(raw.len()..raw.len() + text.len());
            line_endings.extend(std::iter::repeat_n(*ending, text.len()));
            raw.push_str(text);
            if i + 1 < lines.len() {
                starts.push(raw.len());
                line_endings.push(*ending);
                raw.push_str(endings[*ending]);
            }
        }
        let first_ending = lines[0].1;
        let final_line = lines.last().unwrap().0.len();
        line_endings[starts.len() - final_line..].fill(first_ending);
        starts.push(raw.len());
        line_endings.push(first_ending);
        let mut offsets = [first, second].map(|offset| usize::from(offset) % starts.len());
        offsets.sort_unstable();
        let [start, end] = offsets;
        let range = starts[start]..starts[end];
        let inserted = insertion.replace('\n', endings[line_endings[start]]);
        let mut expected = raw.clone();
        expected.replace_range(range.clone(), &inserted);
        let mut doc = document(&raw);
        let before = Selection { anchor: end, head: start };
        doc.set_selections(vec![before], Affinity::After);
        // Equal logical replacements are selection-only transactions.
        prop_assume!(doc.buffer.text_for_range(start..end).collect::<String>() != insertion);
        let after = Selection::caret(crate::normalized_source(
            &expected.as_bytes()[..range.start + inserted.len()],
        ).unwrap().len());
        doc.replace(vec![before], &insertion, EditKind::Clipboard);
        prop_assert_eq!(doc.bytes(), expected.as_bytes());
        prop_assert_eq!(doc.buffer.text(), crate::normalized_source(expected.as_bytes()).unwrap());
        prop_assert_eq!(doc.primary(), after);
        doc.undo_or_redo(false);
        prop_assert_eq!(doc.bytes(), raw.as_bytes());
        prop_assert_eq!(doc.primary(), before);
        doc.undo_or_redo(true);
        prop_assert_eq!(doc.bytes(), expected.as_bytes());
        prop_assert_eq!(doc.primary(), after);
    }
}

proptest::proptest! {
    /// Undo takes back what I did and nothing else, whatever others write meanwhile.
    #[test]
    fn undo_leaves_what_others_wrote(
        steps in proptest::collection::vec(
            (proptest::bool::ANY, 0usize..60, 0usize..8, "[a-c]{0,4}"),
            1..40,
        ),
    ) {
        use proptest::prop_assert_eq;

        /// A letter, who wrote it, and who deleted it.
        struct Letter(char, bool, [bool; 2]);
        let start = "0123456789é🌍xyz";
        let mut doc = document(start);
        let mut letters: Vec<_> = start.chars().map(|c| Letter(c, false, [false; 2])).collect();
        let is_live = |letter: &Letter| letter.2 == [false; 2];
        let mut mine = 0;
        for (is_mine, from, len, new) in steps {
            let live: Vec<_> = (0..letters.len()).filter(|at| is_live(&letters[*at])).collect();
            let from = from % (live.len() + 1);
            let to = (from + len).min(live.len());
            if from == to && new.is_empty() {
                continue;
            }
            let place = |count: usize| -> usize {
                live[..count].iter().map(|at| letters[*at].0.len_utf8()).sum()
            };
            let edit = (place(from)..place(to), new.clone());
            for at in &live[from..to] {
                letters[*at].2[usize::from(is_mine)] = true;
            }
            let at = live.get(to).copied().unwrap_or(letters.len());
            letters.splice(at..at, new.chars().map(|c| Letter(c, is_mine, [false; 2])));
            if is_mine {
                doc.edit(vec![edit], vec![Selection::caret(0)], EditKind::Command);
                mine += 1;
            } else {
                doc.receive(vec![edit]);
            }
            let now: String = letters.iter().filter(|l| is_live(l)).map(|l| l.0).collect();
            prop_assert_eq!(doc.buffer.text(), now.clone());
            // Redo brings all of it back.
            for _ in 0..mine {
                doc.undo_or_redo(false);
            }
            let others = letters.iter().filter(|l| !l.1 && !l.2[0]);
            prop_assert_eq!(doc.buffer.text(), others.map(|l| l.0).collect::<String>());
            for _ in 0..mine {
                doc.undo_or_redo(true);
            }
            prop_assert_eq!(doc.buffer.text(), now);
        }
    }
}

#[test]
fn undo_removes_reinserted_text_from_an_earlier_typing_group() {
    let mut doc = document("");
    let now = Instant::now();
    for letter in ["a", "b", "c", "d"] {
        type_text(&mut doc, letter, now);
    }
    doc.set_selections(vec![Selection { anchor: 2, head: 4 }], Affinity::After);
    doc.replace(doc.selections(), "", EditKind::Command);
    assert_eq!(doc.bytes(), b"ab");
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"abcd");
    assert_eq!(doc.primary(), Selection { anchor: 2, head: 4 });

    let before = Selection { anchor: 3, head: 1 };
    doc.set_selections(vec![before], Affinity::After);
    doc.replace(doc.selections(), "", EditKind::Command);
    assert_eq!(doc.bytes(), b"ad");
    assert_eq!(doc.primary(), Selection::caret(1));
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"abcd");
    assert_eq!(doc.primary(), before);
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"");
    assert_eq!(doc.primary(), Selection::caret(0));
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"abcd");
    assert_eq!(doc.primary(), Selection::caret(4));
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"ad");
    assert_eq!(doc.primary(), Selection::caret(1));
}

#[test]
fn deleted_anchor_targets_recover_their_identity_on_undo() {
    let mut doc = document("A🌍éZ\n");
    let left = doc.buffer.anchor_before(5);
    let right = doc.buffer.anchor_after(5);
    let eof = doc.buffer.anchor_after(doc.buffer.len());
    let snapshot = doc.buffer.snapshot().clone();
    let before = Selection { anchor: 7, head: 1 };

    doc.set_selections(vec![before], Affinity::After);
    doc.replace(doc.selections(), "", EditKind::Command);
    assert_eq!(doc.bytes(), b"AZ\n");
    assert_eq!(doc.primary(), Selection::caret(1));
    assert_eq!(left.to_offset(&doc.buffer), 1);
    assert_eq!(right.to_offset(&doc.buffer), 1);
    assert_eq!(eof.to_offset(&doc.buffer), 3);
    assert_eq!(snapshot.text(), "A🌍éZ\n");
    assert_eq!(
        snapshot.offset_to_point(snapshot.len()),
        crate::buffer::Point::new(1, 0)
    );

    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), "A🌍éZ\n".as_bytes());
    assert_eq!(doc.primary(), before);
    assert_eq!(left.to_offset(&doc.buffer), 5);
    assert_eq!(right.to_offset(&doc.buffer), 5);
    assert_eq!(left, doc.buffer.anchor_before(5));
    assert_eq!(right, doc.buffer.anchor_after(5));
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"AZ\n");
    assert_eq!(doc.primary(), Selection::caret(1));
    assert_eq!(right.to_offset(&doc.buffer), 1);
}

mod buffer_replay;
mod buffer_replay_backend;
mod buffer_replay_test;

#[test]
fn deleted_anchor_stays_between_live_neighbors_through_undo_and_redo() {
    let mut doc = document("abc");
    let left = doc.buffer.anchor_before(2);
    let right = doc.buffer.anchor_after(1);

    for range in [1..2, 0..1] {
        let selection = Selection {
            anchor: range.start,
            head: range.end,
        };
        doc.set_selections(vec![selection], Affinity::After);
        doc.replace(vec![selection], "", EditKind::Command);
    }

    assert_eq!(doc.bytes(), b"c");
    assert_eq!(doc.buffer.resolve(right), Some(0));
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"ac");
    assert_eq!(doc.primary(), Selection { anchor: 0, head: 1 });
    for anchor in [left, right] {
        assert_eq!(doc.buffer.resolve(anchor), Some(1));
        assert_eq!(doc.buffer.resolve_visible(anchor), None);
    }
    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"abc");
    assert_eq!(doc.buffer.resolve_visible(left), Some(2));
    assert_eq!(doc.buffer.resolve_visible(right), Some(1));
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"ac");
    assert_eq!(doc.primary(), Selection::caret(1));
    assert_eq!(doc.buffer.resolve(right), Some(1));
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"c");
    assert_eq!(doc.primary(), Selection::caret(0));
    assert_eq!(doc.buffer.resolve(right), Some(0));
}

#[test]
fn restored_text_keeps_its_anchors() {
    let mut doc = document("One é two");
    let then = doc.buffer.snapshot().clone();
    let word = Selection { anchor: 4, head: 6 };
    doc.replace(vec![word], "", EditKind::Command);
    doc.undo_or_redo(false);

    doc.replace(vec![Selection::caret(0)], "\u{1f30d}", EditKind::Command);
    // Made from the old text, resolved in the new one.
    let range = then.anchor_range_inside(4..6);
    assert_eq!(doc.buffer.resolve_visible(range.start), Some(8));
    assert_eq!(doc.buffer.resolve_visible(range.end), Some(10));
}

#[test]
fn what_follows_a_step_is_undone_with_it_and_keeps_what_can_be_redone() {
    let mut doc = document("Price: 1\r\nend");
    doc.replace(
        vec![Selection {
            anchor: 9,
            head: 12,
        }],
        "One",
        EditKind::Command,
    );
    doc.replace(vec![Selection::caret(12)], "Two", EditKind::Command);
    doc.undo_or_redo(false);
    let before = doc.selections();
    doc.follow_edits(vec![(7..8, "20".into())]);
    assert_eq!(doc.bytes(), b"Price: 20\r\nOne");
    assert_eq!(doc.selections()[0].head, before[0].head + 1);

    doc.undo_or_redo(false);
    assert_eq!(doc.bytes(), b"Price: 1\r\nend");
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"Price: 20\r\nOne");
    doc.undo_or_redo(true);
    assert_eq!(doc.bytes(), b"Price: 20\r\nOneTwo");
    assert!(doc.followed());
}

#[test]
fn each_composed_text_is_its_own_state() {
    let doc = document("One two");
    let plain = doc.buffer.snapshot();
    let first = plain.with_preedit(4..7, "\u{306b}", 1);
    let second = plain.with_preedit(4..7, "\u{306b}\u{307b}", 2);
    assert!(!plain.is_same(&first));
    assert!(!second.is_same(&first) && second.is_same(&second.clone()));
}
