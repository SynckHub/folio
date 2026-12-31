use std::{cell::RefCell, rc::Rc, sync::Arc};

#[cfg(target_os = "macos")]
use gpui_apple::AppleTextSystem;
use gpui_kit::{
    Action, AppContext as _, Bounds, Context, EntityInputHandler, HeadlessAppContext, Keystroke,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput,
    Point, Window, WindowHandle, platform, point, px, size,
};

use crate::{Editor, EditorEvent, Selection, bind_keys, command, layout};

fn open(
    bytes: &[u8],
    width: f32,
    height: f32,
    metal: bool,
) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let mut cx = HeadlessAppContext::with_platform(
        #[cfg(target_os = "macos")]
        Arc::new(AppleTextSystem::new()),
        #[cfg(target_os = "windows")]
        platform::current_platform(false).text_system(),
        Arc::new(()),
        move || {
            if metal {
                platform::current_headless_renderer()
            } else {
                Ok(None)
            }
        },
    );
    cx.update(|cx| {
        bind_keys(cx);
        // Tooltips, such as a picture's alt text, render with the theme.
        gpui_kit::component::theme::init(cx);
    });
    let window = cx
        .open_window(size(px(width), px(height)), |window, cx| {
            let editor = cx.new(|cx| Editor::from_bytes(bytes, cx).unwrap());
            let focus = editor.read(cx).focus.clone();
            window.focus(&focus, cx);
            editor
        })
        .unwrap();
    (cx, window)
}

/// The tests name keys as on the Mac. Elsewhere, the chord `actions::bind_keys`
/// gives the same action.
pub(super) fn host_key(key: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        return key;
    }
    match key {
        "cmd-up" => "ctrl-home",
        "cmd-down" => "ctrl-end",
        "cmd-a" => "ctrl-a",
        "cmd-c" => "ctrl-c",
        "cmd-x" => "ctrl-x",
        "cmd-v" => "ctrl-v",
        "cmd-alt-shift-v" => "ctrl-alt-shift-v",
        "cmd-z" => "ctrl-z",
        "cmd-shift-z" => "ctrl-shift-z",
        "alt-backspace" => "ctrl-backspace",
        "alt-delete" => "ctrl-delete",
        "alt-shift-up" => "ctrl-shift-up",
        "alt-shift-down" => "ctrl-shift-down",
        _ if key.contains("cmd-") || key.contains("alt-") => {
            panic!("no host chord for {key}")
        }
        _ => key,
    }
}

fn draw(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) {
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}

fn action(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, action: impl Action) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(action), cx)
    })
    .unwrap();
}

fn key(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, key: &'static str) {
    cx.update_window(window.into(), |_, window, cx| {
        assert!(window.dispatch_keystroke(Keystroke::parse(host_key(key)).unwrap(), cx));
    })
    .unwrap();
}

fn check(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    text: &str,
    selection: Selection,
) {
    window
        .update(cx, |editor, _, _| {
            assert_eq!(editor.bytes(), text.as_bytes());
            assert_eq!(editor.selections(), vec![selection]);
        })
        .unwrap();
}

#[test]
fn actions_double_click_and_text_input_share_one_undo_history() {
    let (mut cx, window) = open(b"", 500., 200., false);
    draw(&mut cx, window);
    for key_name in [
        "s", "e", "e", "k", "space", "a", "g", "r", "e", "e", "m", "e", "n", "t",
    ] {
        key(&mut cx, window, key_name);
    }
    draw(&mut cx, window);
    let click = window
        .update(&mut cx, |editor, _, _| {
            let viewport = editor.viewport.as_ref().unwrap();
            let caret = viewport
                .caret_bounds(layout::Caret {
                    offset: 8,
                    affinity: crate::Affinity::After,
                })
                .unwrap();
            caret.origin + point(px(0.), px(8.))
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: click,
                click_count: 2,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: click,
                click_count: 2,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    check(
        &mut cx,
        window,
        "seek agreement",
        Selection {
            anchor: 5,
            head: 14,
        },
    );
    window
        .update(&mut cx, |editor, window, cx| {
            editor.replace_text_in_range(None, "consent", window, cx);
        })
        .unwrap();
    check(&mut cx, window, "seek consent", Selection::caret(12));
    action(&mut cx, window, command::Undo);
    check(
        &mut cx,
        window,
        "seek agreement",
        Selection {
            anchor: 5,
            head: 14,
        },
    );
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, "seek consent", Selection::caret(12));
}

#[test]
fn marked_text_updates_and_commit_are_one_transaction() {
    let (mut cx, window) = open("é🌍".as_bytes(), 500., 200., false);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(Some(1..3), "に🌸", Some(1..3), window, cx);
            assert_eq!(editor.bytes(), "é🌍".as_bytes());
            assert_eq!(editor.preedit_view().unwrap().snapshot.text(), "éに🌸");
            let bounds = editor.viewport.as_ref().unwrap().layout.bounds;
            assert!(editor.bounds_for_range(4..4, bounds, window, cx).is_some());
            assert_eq!(editor.marked_text_range(window, cx), Some(1..4));
            assert_eq!(
                editor.selected_text_range(false, window, cx).unwrap().range,
                2..4
            );
            editor.replace_and_mark_text_in_range(None, "にほん", Some(3..3), window, cx);
            assert_eq!(editor.marked_text_range(window, cx), Some(1..4));
            editor.set_selected_text_range(2..3, window, cx);
            assert_eq!(editor.marked_text_range(window, cx), Some(1..4));
            assert_eq!(
                editor.selected_text_range(false, window, cx).unwrap().range,
                2..3
            );
            editor.replace_text_in_range(None, "日本", window, cx);
            assert_eq!(editor.marked_text_range(window, cx), None);
            assert_eq!(
                editor.selected_text_range(false, window, cx).unwrap().range,
                3..3
            );
        })
        .unwrap();
    check(&mut cx, window, "é日本", Selection::caret(8));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, "é🌍", Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, "é日本", Selection::caret(8));
}

#[test]
fn preedit_bytes_stay_in_the_composition_until_commit() {
    let source = "a🌍\nz";
    let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
    window
        .update(&mut cx, |editor, window, cx| {
            let at = editor.snapshot().anchor_after(1);
            let generation = editor.snapshot().generation();
            editor.replace_and_mark_text_in_range(Some(1..3), "ê", None, window, cx);
            assert_eq!(editor.preedit_view().unwrap().snapshot.text(), "aê\nz");
            assert_eq!(editor.document.buffer.authoritative_text(), source);
            editor.replace_text_in_range(None, "", window, cx);
            assert_eq!(editor.document.buffer.authoritative_text(), source);
            assert_eq!(editor.resolve_visible_anchor(at), Some(1));
            assert_eq!(editor.snapshot().generation(), generation);

            editor.replace_and_mark_text_in_range(Some(1..3), "ê", None, window, cx);
            editor.replace_text_in_range(None, "é", window, cx);
            assert_eq!(editor.document.buffer.authoritative_text(), "aé\nz");
            assert_eq!(editor.snapshot().generation(), generation + 1);
        })
        .unwrap();
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, "aé\nz", Selection::caret(3));
}

#[test]
fn unmark_commits_a_partial_update_with_its_selection() {
    let (mut cx, window) = open(b"ab", 500., 200., false);
    let before = Selection { anchor: 1, head: 2 };
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![before], window, cx);
            editor.replace_and_mark_text_in_range(None, "日本", Some(1..1), window, cx);
            editor.replace_and_mark_text_in_range(Some(2..3), "語", Some(0..0), window, cx);
            assert_eq!(editor.marked_text_range(window, cx), Some(2..3));
            assert_eq!(editor.bytes(), b"ab");
            editor.unmark_text(window, cx);
            assert_eq!(editor.marked_text_range(window, cx), None);
        })
        .unwrap();
    check(&mut cx, window, "a日語", Selection::caret(4));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, "ab", before);
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, "a日語", Selection::caret(4));
}

#[test]
fn cancel_marked_text_preserves_a_peer_delta_and_local_history() {
    let (mut cx, window) = open("ab🌍z".as_bytes(), 500., 200., false);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.replace_text_in_range(Some(5..5), "!", window, cx);
            editor.set_selections(vec![Selection { anchor: 6, head: 2 }], window, cx);
            editor.replace_and_mark_text_in_range(None, "にほん", Some(3..3), window, cx);
            let before = editor.snapshot().generation();
            assert_eq!(editor.bytes(), "ab🌍z!".as_bytes());

            assert_eq!(
                editor.document.buffer.peer_delete(0..1),
                [crate::buffer::Edit {
                    old: 0..1,
                    new: 0..0
                }]
            );
            assert_eq!(editor.snapshot().generation(), before + 1);
            assert_eq!(editor.preedit_view().unwrap().snapshot.text(), "bにほんz!");

            editor.replace_text_in_range(None, "", window, cx);
            assert_eq!(editor.bytes(), "b🌍z!".as_bytes());
            assert_eq!(editor.marked_text_range(window, cx), None);
            assert_eq!(editor.selections(), [Selection { anchor: 5, head: 1 }]);
            assert_eq!(editor.snapshot().generation(), before + 1);
        })
        .unwrap();
    window
        .update(&mut cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "に", None, window, cx);
        })
        .unwrap();
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, "b🌍z!", Selection { anchor: 5, head: 1 });
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, "b🌍z", Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, "b🌍z!", Selection::caret(7));
}

/// Whatever interrupts an input method, what it has composed is kept.
#[test]
fn composed_text_survives_a_new_selection_another_edit_and_lost_focus() {
    type Interrupt<'a> =
        &'a dyn Fn(&mut Editor, &mut gpui_kit::Window, &mut gpui_kit::Context<Editor>);
    let cases: [(Interrupt, &str, Selection); 3] = [
        (
            &|editor, window, cx| editor.set_selections(vec![Selection::caret(7)], window, cx),
            "One にほtwo",
            Selection::caret(13),
        ),
        (
            &|editor, window, cx| {
                editor.replace_source_range(0..3, "First", window, cx);
            },
            "First にほtwo",
            Selection::caret(12),
        ),
        (
            &|_, window, cx| window.blur(cx),
            "One にほtwo",
            Selection::caret(10),
        ),
    ];
    for (interrupt, result, after) in cases {
        let (mut cx, window) = open(b"One two", 500., 200., false);
        // Only an active window reports lost focus.
        cx.update_window(window.into(), |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![Selection::caret(4)], window, cx);
                editor.replace_and_mark_text_in_range(None, "に", None, window, cx);
                editor.replace_and_mark_text_in_range(None, "にほ", None, window, cx);
                interrupt(editor, window, cx);
            })
            .unwrap();
        draw(&mut cx, window);
        check(&mut cx, window, result, after);
        let undone = result.replace("にほ", "");
        window
            .update(&mut cx, |editor, window, cx| {
                editor.undo_or_redo(false, window, cx);
                assert_eq!(editor.snapshot().text(), undone);
            })
            .unwrap();
    }
}

/// An accent goes in as any other letter does: at every caret, over the text
/// that is seen, and in the same step to undo as the word around it.
#[test]
fn an_accent_is_typed_like_any_other_letter() {
    fn accent(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
        editor.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
        editor.replace_text_in_range(None, "é", window, cx);
    }
    let across_bold = Selection { anchor: 2, head: 9 };
    let cases: [(bool, &str, Vec<Selection>); 4] = [
        (true, "One **two** three", vec![across_bold]),
        (
            true,
            "| One | Two |\n|---|---|\n| a | b |",
            vec![Selection { anchor: 2, head: 5 }],
        ),
        (
            false,
            "one\ntwo",
            vec![Selection::caret(3), Selection::caret(7)],
        ),
        (
            true,
            "one\ntwo",
            vec![Selection::caret(3), Selection::caret(7)],
        ),
    ];
    for (rich, source, selections) in cases {
        let results = [false, true].map(|composed| {
            let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
            draw(&mut cx, window);
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.set_formatted(rich.then(|| formatted_options(false)), cx);
                    editor.set_selections(selections.clone(), window, cx);
                    if composed {
                        accent(editor, window, cx);
                    } else {
                        editor.replace_text_in_range(None, "é", window, cx);
                    }
                    let typed = (editor.snapshot().text().to_string(), editor.selections());
                    editor.undo_or_redo(false, window, cx);
                    assert_eq!(editor.snapshot().text(), source);
                    assert_eq!(editor.selections(), selections);
                    editor.undo_or_redo(true, window, cx);
                    assert_eq!(editor.snapshot().text(), typed.0);
                    typed
                })
                .unwrap()
        });
        assert_eq!(results[0], results[1], "{source}");
        assert_ne!(results[0].0, source);
    }

    let (mut cx, window) = open(b"", 500., 200., false);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.replace_text_in_range(None, "caf", window, cx);
            accent(editor, window, cx);
            editor.replace_text_in_range(None, "s", window, cx);
            assert_eq!(editor.snapshot().text(), "cafés");
            editor.undo_or_redo(false, window, cx);
            assert_eq!(editor.snapshot().text(), "");
        })
        .unwrap();
}

#[test]
fn dead_keys_and_japanese_composition_preserve_source_and_selection_in_both_modes() {
    let source = "# Agreement\r\n\r\nPay **due**.\n";
    let start = source.replace("\r\n", "\n").find("due").unwrap();
    let original = Selection {
        anchor: start + 3,
        head: start,
    };
    for rich in [false, true] {
        let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_formatted(rich.then(|| formatted_options(false)), cx);
                editor.set_selections(vec![original], window, cx);
                // A dead key marks an accent, then replaces it with the composed character.
                editor.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
                editor.replace_text_in_range(None, "é", window, cx);
                assert_eq!(editor.marked_text_range(window, cx), None);
            })
            .unwrap();
        let accented = "# Agreement\r\n\r\nPay **é**.\n";
        let accent_end = Selection::caret(start + "é".len());
        check(&mut cx, window, accented, accent_end);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, original);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, accented, accent_end);

        let before_ime = Selection {
            anchor: accent_end.head,
            head: start,
        };
        for empty_mark in [false, true] {
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.set_selections(vec![before_ime], window, cx);
                    editor.replace_and_mark_text_in_range(None, "に", Some(1..1), window, cx);
                    editor.replace_and_mark_text_in_range(None, "にほん", Some(2..3), window, cx);
                    assert_eq!(editor.marked_text_range(window, cx), Some(start..start + 3));
                    assert_eq!(
                        editor.selected_text_range(false, window, cx).unwrap().range,
                        start + 2..start + 3
                    );
                    if empty_mark {
                        editor.replace_and_mark_text_in_range(None, "", None, window, cx);
                    } else {
                        editor.replace_text_in_range(None, "", window, cx);
                    }
                    assert_eq!(editor.marked_text_range(window, cx), None);
                })
                .unwrap();
            check(&mut cx, window, accented, before_ime);
        }
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, original);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, accented, accent_end);

        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![before_ime], window, cx);
                // An unchanged first marked string still leaves the original selection in history.
                editor.replace_and_mark_text_in_range(None, "é", Some(1..1), window, cx);
                editor.replace_and_mark_text_in_range(None, "にほん", Some(3..3), window, cx);
                editor.replace_text_in_range(None, "日本", window, cx);
                editor.replace_text_in_range(None, "", window, cx);
                assert_eq!(editor.marked_text_range(window, cx), None);
            })
            .unwrap();
        let japanese = "# Agreement\r\n\r\nPay **日本**.\n";
        let japan_end = Selection::caret(start + "日本".len());
        check(&mut cx, window, japanese, japan_end);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, accented, before_ime);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, japanese, japan_end);
    }
}

#[test]
fn editing_key_bindings_change_bytes_and_restore_selections() {
    for (binding, text, before, expected, after) in [
        ("backspace", "A🇪🇸", 9, "A", 1),
        ("delete", "🇪🇸A", 0, "A", 0),
        ("alt-backspace", "é word", 7, "é ", 3),
        ("alt-delete", "é word", 3, "é ", 3),
        ("enter", "ab\r\n", 1, "a\r\nb\r\n", 2),
        ("tab", "ab", 1, "a\tb", 2),
    ] {
        let (mut cx, window) = open(text.as_bytes(), 500., 200., false);
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![Selection::caret(before)], window, cx);
            })
            .unwrap();
        key(&mut cx, window, binding);
        check(&mut cx, window, expected, Selection::caret(after));
        key(&mut cx, window, "cmd-z");
        check(&mut cx, window, text, Selection::caret(before));
        key(&mut cx, window, "cmd-shift-z");
        check(&mut cx, window, expected, Selection::caret(after));
    }

    let (mut cx, window) = open(b"limit", 500., 200., false);
    draw(&mut cx, window);
    key(&mut cx, window, "backspace");
    check(&mut cx, window, "limit", Selection::caret(0));
    key(&mut cx, window, "cmd-down");
    key(&mut cx, window, "delete");
    check(&mut cx, window, "limit", Selection::caret(5));
}

#[test]
fn clipboard_and_edit_events_follow_the_same_actions() {
    let (mut cx, window) = open(b"draft", 500., 200., false);
    draw(&mut cx, window);
    let events = Rc::new(RefCell::new(Vec::new()));
    let entity = window.update(&mut cx, |_, _, cx| cx.entity()).unwrap();
    let _subscription = cx.update(|cx| {
        let events = events.clone();
        cx.subscribe(&entity, move |_, event, _| {
            events.borrow_mut().push(match event {
                EditorEvent::Edited { edits, .. } => edits
                    .iter()
                    .map(|edit| (edit.old.clone(), edit.new.clone()))
                    .collect(),
                EditorEvent::SelectionChanged
                | EditorEvent::PointerSelected
                | EditorEvent::Jumped { .. }
                | EditorEvent::OpenFields(_)
                | EditorEvent::OpenFootnote(_)
                | EditorEvent::OpenNumberStart
                | EditorEvent::OpenPicture
                | EditorEvent::FollowAgain
                | EditorEvent::ReviewHistory { .. }
                | EditorEvent::FieldValuesChanged { .. }
                | EditorEvent::SpellingAvailabilityChanged
                | EditorEvent::TableRefused(_) => Vec::new(),
                EditorEvent::PasteAssets(_)
                | EditorEvent::PasteFolio(_)
                | EditorEvent::MoveRows(_)
                | EditorEvent::FollowTerm(_)
                | EditorEvent::OpenLink(_)
                | EditorEvent::FollowContents(_)
                | EditorEvent::FollowRecord { .. }
                | EditorEvent::FollowReference { .. }
                | EditorEvent::LinkedHistory { .. } => {
                    panic!("standalone text script routed an edit or jump to the workspace")
                }
            });
        })
    });
    let all = Selection { anchor: 0, head: 5 };
    key(&mut cx, window, "cmd-a");
    check(&mut cx, window, "draft", all);
    key(&mut cx, window, "cmd-c");
    assert_eq!(
        cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .as_deref(),
        Some("draft")
    );
    key(&mut cx, window, "cmd-x");
    check(&mut cx, window, "", Selection::caret(0));
    key(&mut cx, window, "cmd-v");
    check(&mut cx, window, "draft", Selection::caret(5));
    key(&mut cx, window, "cmd-z");
    check(&mut cx, window, "", Selection::caret(0));
    key(&mut cx, window, "cmd-z");
    check(&mut cx, window, "draft", all);
    key(&mut cx, window, "cmd-shift-z");
    check(&mut cx, window, "", Selection::caret(0));
    key(&mut cx, window, "cmd-shift-z");
    check(&mut cx, window, "draft", Selection::caret(5));
    assert_eq!(
        *events.borrow(),
        vec![
            vec![],
            vec![(0..5, 0..0)],
            vec![],
            vec![(0..0, 0..5)],
            vec![],
            vec![(0..5, 0..0)],
            vec![],
            vec![(0..0, 0..5)],
            vec![],
            vec![(0..5, 0..0)],
            vec![],
            vec![(0..0, 0..5)],
            vec![],
        ]
    );
}

#[test]
fn wrapping_and_hit_testing_keep_bidi_and_graphemes_in_source_order() {
    use unicode_segmentation::UnicodeSegmentation as _;

    let source = "First clause with spaces to wrap.\nالبند الأول موجود هنا مع النص التالي.\nA🇪🇸e\u{301} 日本語";
    let (mut cx, window) = open(source.as_bytes(), 165., 600., false);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let viewport = editor.viewport.as_ref().unwrap();
            let boundaries: Vec<_> = source
                .grapheme_indices(true)
                .map(|(index, _)| index)
                .chain(std::iter::once(source.len()))
                .collect();
            let mut previous = None;
            for (index, row) in viewport.rows.iter().enumerate() {
                let range = row.range();
                assert!(boundaries.contains(&range.start) && boundaries.contains(&range.end));
                if let Some((number, end)) = previous {
                    assert_eq!(range.start, end + usize::from(row.source_row() != number));
                    assert_eq!(row.is_first(), row.source_row() != number);
                }
                previous = Some((row.source_row(), range.end));
                let x = viewport.layout.text_left + row.shaped.width() * 0.6;
                let position = point(x, viewport.y(index) + px(8.));
                assert!(range.start <= viewport.hit(position).offset);
                assert!(viewport.hit(position).offset <= range.end);
            }
            let first = &viewport.rows[0];
            let second = &viewport.rows[1];
            assert_eq!(first.source_row(), second.source_row());
            let rtl_index = viewport
                .rows
                .iter()
                .position(|row| row.source_row() == 1)
                .unwrap();
            assert_eq!(viewport.rows[rtl_index + 1].source_row(), 1);
            let y = viewport.y(rtl_index) + px(8.);
            let left = viewport.layout.text_left;
            let right = left + viewport.rows[rtl_index].shaped.width();
            assert!(viewport.hit(point(left, y)).offset > viewport.hit(point(right, y)).offset);
            assert!(
                viewport
                    .rows
                    .last()
                    .unwrap()
                    .range()
                    .contains(&(source.len() - 3))
            );
        })
        .unwrap();

    let wrapped_end = window
        .update(&mut cx, |editor, _, _| {
            editor.viewport.as_ref().unwrap().rows[0].range().end
        })
        .unwrap();
    key(&mut cx, window, "end");
    check(&mut cx, window, source, Selection::caret(wrapped_end));
    key(&mut cx, window, "x");
    key(&mut cx, window, "cmd-z");
    check(&mut cx, window, source, Selection::caret(wrapped_end));
    key(&mut cx, window, "home");
    check(&mut cx, window, source, Selection::caret(0));
    key(&mut cx, window, "shift-down");
    check(
        &mut cx,
        window,
        source,
        Selection {
            anchor: 0,
            head: wrapped_end,
        },
    );
}

#[test]
fn drag_shift_and_triple_click_select_source_bytes() {
    let source = "one clause\nnext clause";
    let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
    draw(&mut cx, window);
    let caret = |cx: &mut HeadlessAppContext, offset| {
        window
            .update(cx, |editor, _, _| {
                let viewport = editor.viewport.as_ref().unwrap();
                let caret = viewport
                    .caret_bounds(layout::Caret {
                        offset,
                        affinity: crate::Affinity::After,
                    })
                    .unwrap();
                caret.origin + point(px(0.), px(8.))
            })
            .unwrap()
    };
    let one = caret(&mut cx, 1);
    let clause = caret(&mut cx, 8);
    let next = caret(&mut cx, 14);
    cx.update_window(window.into(), |_, window, cx| {
        for event in [
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: one,
                click_count: 1,
                ..Default::default()
            }),
            PlatformInput::MouseMove(MouseMoveEvent {
                position: clause,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: clause,
                click_count: 1,
                ..Default::default()
            }),
        ] {
            window.dispatch_event(event, cx);
        }
    })
    .unwrap();
    check(&mut cx, window, source, Selection { anchor: 1, head: 8 });
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: next,
                click_count: 1,
                modifiers: Modifiers {
                    shift: true,
                    ..Default::default()
                },
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: next,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    check(
        &mut cx,
        window,
        source,
        Selection {
            anchor: 1,
            head: 14,
        },
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: clause,
                click_count: 3,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    check(
        &mut cx,
        window,
        source,
        Selection {
            anchor: 0,
            head: 11,
        },
    );
}

#[test]
fn viewport_stays_on_its_text_after_an_edit_above_it() {
    let source: String = (0..100).map(|row| format!("Clause {row}\n")).collect();
    let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, window, cx| {
            assert!(editor.scroll_by(layout::ROW_HEIGHT * 40 + px(7.), window));
            cx.notify();
        })
        .unwrap();
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, window, cx| {
            let viewport = editor.viewport.as_ref().unwrap();
            assert_eq!(viewport.rows[0].source_row(), 40);
            assert_eq!(viewport.rows[0].shaped.text(), "Clause 40");
            assert_eq!(viewport.y(0), viewport.layout.bounds.top() - px(7.));
            assert!(viewport.rows.len() < 12);
            assert!(editor.replace_source_range(0..0, "Preface\n", window, cx));
        })
        .unwrap();
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let viewport = editor.viewport.as_ref().unwrap();
            assert_eq!(viewport.rows[0].source_row(), 41);
            assert_eq!(viewport.rows[0].shaped.text(), "Clause 40");
            assert_eq!(viewport.y(0), viewport.layout.bounds.top() - px(7.));
        })
        .unwrap();
    let edited = format!("Preface\n{source}");
    check(&mut cx, window, &edited, Selection::caret(8));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, &source, Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, &edited, Selection::caret(8));
}

#[cfg(not(debug_assertions))]
fn long_document() -> String {
    (0..10_000)
        .map(|row| {
            format!("{row:05} The parties agree to deliver the records at the address above.\n")
        })
        .collect()
}

#[cfg(not(debug_assertions))]
#[test]
#[ignore = "release-mode input-to-offscreen-frame benchmark"]
fn input_to_frame_10000_lines() {
    use std::time::Instant;

    let source = long_document();
    let (mut cx, window) = open(source.as_bytes(), 960., 640., true);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, window, cx| {
            let middle = editor
                .snapshot()
                .point_to_offset(crate::buffer::Point::new(5000, 25));
            editor.set_selections(vec![Selection::caret(middle)], window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    cx.capture_screenshot(window.into()).unwrap();
    let mut frame_times = Vec::new();
    let mut image_times = Vec::new();
    for _ in 0..100 {
        let start = window
            .update(&mut cx, |editor, window, cx| {
                let start = Instant::now();
                editor.replace_text_in_range(None, "x", window, cx);
                start
            })
            .unwrap();
        draw(&mut cx, window);
        frame_times.push(start.elapsed());
        cx.capture_screenshot(window.into()).unwrap();
        image_times.push(start.elapsed());
    }
    assert_eq!(
        window
            .update(&mut cx, |editor, _, _| editor.snapshot().len())
            .unwrap(),
        source.len() + 100
    );
    frame_times.sort_unstable();
    image_times.sort_unstable();
    println!(
        "GPUI frame p50 {:?}, p95 {:?}; Metal raster + readback p50 {:?}, p95 {:?}",
        frame_times[49], frame_times[94], image_times[49], image_times[94]
    );
}

fn formatted_options(show_markup: bool) -> crate::FormattedOptions {
    crate::FormattedOptions {
        show_markup,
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
    }
}

fn open_formatted(source: &str) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_formatted(Some(formatted_options(false)), cx)
        })
        .unwrap();
    draw(&mut cx, window);
    (cx, window)
}

struct Picture(Vec<u8>);

impl folio_format::Resources for Picture {
    fn asset(&self, path: &str) -> std::io::Result<Vec<u8>> {
        assert_eq!(path, "assets/figure.png");
        Ok(self.0.clone())
    }
}

fn open_picture(
    source: &str,
    width: f32,
    height: f32,
) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let (mut cx, window) = open(source.as_bytes(), width, height, false);
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(2400, 1800)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_resources(Some(Rc::new(Picture(encoded.into_inner()))), cx);
            editor.set_formatted(Some(formatted_options(false)), cx);
        })
        .unwrap();
    draw(&mut cx, window);
    (cx, window)
}

fn picture_bounds(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) -> Bounds<Pixels> {
    window
        .update(cx, |editor, _, _| {
            editor
                .viewport
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .find_map(|row| row.figure().map(|(_, bounds)| bounds))
                .unwrap()
        })
        .unwrap()
}

fn picture_click(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    at: Point<Pixels>,
    count: usize,
) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                click_count: count,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                click_count: count,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    draw(cx, window);
}

fn check_picture(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, source: &str) {
    let text = source.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let start = text.find("![").unwrap();
    let end = text[start..]
        .find('\n')
        .map_or(text.len(), |line| start + line + 1);
    check(
        cx,
        window,
        source,
        Selection {
            anchor: start,
            head: end,
        },
    );
    window
        .update(cx, |editor, _, _| {
            assert_eq!(editor.selected_figure(), Some(start..end));
        })
        .unwrap();
}

#[test]
fn tall_figure_reveal_starts_at_the_image_top() {
    let (mut cx, window) = open_picture("![Diagram](assets/figure.png)", 520., 220.);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![Selection::caret(editor.snapshot().len())], window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    let image = picture_bounds(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let layout = &editor.viewport.as_ref().unwrap().layout;
            assert_eq!(image.top(), layout.bounds.top());
            assert_eq!(image.left(), layout.text_left);
            assert_eq!(image.size.width, layout.figure_column());
            assert!(image.bottom() > layout.bounds.bottom());
        })
        .unwrap();
}

#[test]
fn figure_resize_previews_reflow_and_commits_once_then_double_click_resets() {
    let source = "\u{feff}![Diagram](assets/figure.png) {width=40% align=center}\r\n";
    let (mut cx, window) = open_picture(source, 520., 450.);
    let image = picture_bounds(&mut cx, window);
    picture_click(&mut cx, window, image.center(), 1);
    check_picture(&mut cx, window, source);
    let column = window
        .update(&mut cx, |editor, _, _| {
            editor.viewport.as_ref().unwrap().layout.figure_column()
        })
        .unwrap();
    let handle = point(image.right() - px(4.), image.bottom() - px(4.));
    let end = handle + point(column * 0.2, column * 0.15);
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: handle,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: end,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, window);
    check_picture(&mut cx, window, source);
    let preview = picture_bounds(&mut cx, window);
    assert_eq!(preview.size.width, column * 0.6);
    assert_eq!(preview.size.height, preview.size.width * 0.75);
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: end,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    let resized = source.replace("40%", "60%");
    check_picture(&mut cx, window, &resized);
    action(&mut cx, window, command::Undo);
    check_picture(&mut cx, window, source);
    action(&mut cx, window, command::Redo);
    check_picture(&mut cx, window, &resized);
    draw(&mut cx, window);
    let image = picture_bounds(&mut cx, window);
    assert_eq!(image, preview);
    picture_click(
        &mut cx,
        window,
        point(image.left() + px(4.), image.top() + px(4.)),
        2,
    );
    let natural = source.replace("width=40% ", "");
    check_picture(&mut cx, window, &natural);
    action(&mut cx, window, command::Undo);
    check_picture(&mut cx, window, &resized);
    action(&mut cx, window, command::Redo);
    check_picture(&mut cx, window, &natural);
}

#[test]
fn cropping_keeps_the_size_of_what_is_left_and_undoes_once() {
    let source = "![Diagram](assets/figure.png) {width=40% align=center}\r\n";
    let (mut cx, window) = open_picture(source, 520., 450.);
    let image = picture_bounds(&mut cx, window);
    picture_click(&mut cx, window, image.center(), 1);
    let crop = |cx: &mut HeadlessAppContext| {
        window
            .update(cx, |editor, _, cx| editor.crop_picture(cx))
            .unwrap();
        draw(cx, window);
    };
    crop(&mut cx);
    assert_eq!(picture_bounds(&mut cx, window), image);
    let handle = point(image.right() - px(4.), image.center().y);
    let end = handle - point(image.size.width * 0.25, px(0.));
    let drag = |cx: &mut HeadlessAppContext, from: Point<Pixels>, to: Point<Pixels>| {
        cx.update_window(window.into(), |_, window, cx| {
            let (button, click_count) = (MouseButton::Left, 1);
            for event in [
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position: from,
                    click_count,
                    ..Default::default()
                }),
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: to,
                    pressed_button: Some(button),
                    ..Default::default()
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position: to,
                    click_count,
                    ..Default::default()
                }),
            ] {
                window.dispatch_event(event, cx);
            }
        })
        .unwrap();
        draw(cx, window);
    };
    drag(&mut cx, handle, end);
    let cropped = source.replace("40% align=center", "30% align=center crop=0,25,0,0");
    check_picture(&mut cx, window, &cropped);
    // The whole picture stays in sight, and the frame moves over it.
    assert_eq!(picture_bounds(&mut cx, window).size, image.size);
    let middle = image.center() - point(image.size.width * 0.1, px(0.));
    drag(&mut cx, middle, middle + point(px(500.), px(0.)));
    let moved = cropped.replace("0,25,0,0", "0,0,0,25");
    check_picture(&mut cx, window, &moved);
    crop(&mut cx);
    let shown = picture_bounds(&mut cx, window).size;
    assert!((shown.width - image.size.width * 0.75).abs() < px(1.));
    assert!((shown.height - image.size.height).abs() < px(1.));
    action(&mut cx, window, command::Undo);
    check_picture(&mut cx, window, &cropped);
    action(&mut cx, window, command::Undo);
    check_picture(&mut cx, window, source);
    action(&mut cx, window, command::Redo);
    check_picture(&mut cx, window, &cropped);
}

#[test]
fn picture_alignment_alt_and_deletion_restore_object_selection_on_undo() {
    use folio_format::BlockAlignment::{Center, Right};

    let source = "First\r\n\r\n![](assets/figure.png \"Caption\") {#map width=040%}\r\n\r\nNext";
    let (mut cx, window) = open_picture(source, 520., 450.);
    let image = picture_bounds(&mut cx, window);
    picture_click(&mut cx, window, image.center(), 1);
    check_picture(&mut cx, window, source);
    let mut before = source.to_owned();
    for (alignment, suffix) in [
        (Some(Center), " align=center"),
        (Some(Right), " align=right"),
        (None, ""),
    ] {
        let after = source.replace("%}", &format!("%{suffix}}}"));
        window
            .update(&mut cx, |editor, window, cx| {
                editor.align_figure(alignment, window, cx)
            })
            .unwrap();
        check_picture(&mut cx, window, &after);
        action(&mut cx, window, command::Undo);
        check_picture(&mut cx, window, &before);
        action(&mut cx, window, command::Redo);
        check_picture(&mut cx, window, &after);
        before = after;
    }
    let after = source.replace("![]", r"![Café \[A\]\\B]");
    window
        .update(&mut cx, |editor, window, cx| {
            assert_eq!(editor.selected_picture_alt().as_deref(), Some(""));
            editor.set_picture_alt(r"Café [A]\B", window, cx);
            assert_eq!(
                editor.selected_picture_alt().as_deref(),
                Some(r"Café [A]\B")
            );
        })
        .unwrap();
    check_picture(&mut cx, window, &after);
    action(&mut cx, window, command::Undo);
    check_picture(&mut cx, window, source);
    action(&mut cx, window, command::Redo);
    check_picture(&mut cx, window, &after);
    for delete in ["delete", "backspace"] {
        key(&mut cx, window, delete);
        let deleted = "First\r\n\r\n\r\nNext";
        check(&mut cx, window, deleted, Selection::caret(7));
        action(&mut cx, window, command::Undo);
        check_picture(&mut cx, window, &after);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, deleted, Selection::caret(7));
        action(&mut cx, window, command::Undo);
        check_picture(&mut cx, window, &after);
    }
}

#[test]
fn a_logo_in_a_header_is_picked_and_dragged_larger() {
    let source = "[header]\r\n  ![Logo](assets/figure.png){box=2x1.5} Alder\r\nText\r\n";
    let (mut cx, window) = open_picture(source, 520., 450.);
    let logo = |cx: &mut HeadlessAppContext| {
        let find = |editor: &mut Editor, _: &mut Window, _: &mut Context<Editor>| {
            let view = editor.viewport.as_ref().unwrap();
            let mut pictures = view.rows.iter().flat_map(|row| row.pictures(&view.layout));
            pictures.next().unwrap().2
        };
        window.update(cx, find).unwrap()
    };
    let bounds = logo(&mut cx);
    picture_click(&mut cx, window, bounds.center(), 1);
    let picked = |text: &str| Selection {
        anchor: text.find("![").unwrap() - 1,
        head: text.find(" Alder").unwrap() - 1,
    };
    check(&mut cx, window, source, picked(source));
    let corner = bounds.bottom_right() - point(px(2.), px(2.));
    let to = corner + point(bounds.size.width, bounds.size.height);
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: corner,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(button),
            modifiers,
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: to,
            modifiers,
            click_count: 1,
        }),
    ] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
        })
        .unwrap();
        draw(&mut cx, window);
    }
    let larger = source.replace("2x1.5", "4x3");
    check(&mut cx, window, &larger, picked(&larger));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, picked(source));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, &larger, picked(&larger));
}

#[test]
fn a_picture_among_words_is_cropped_named_and_reset() {
    let source = "By ![Logo](assets/figure.png){box=4x3} Alder\r\n";
    let (mut cx, window) = open_picture(source, 520., 450.);
    let logo = |cx: &mut HeadlessAppContext| {
        let find = |editor: &mut Editor, _: &mut Window, _: &mut Context<Editor>| {
            let view = editor.viewport.as_ref().unwrap();
            let mut pictures = view.rows.iter().flat_map(|row| row.pictures(&view.layout));
            pictures.next().unwrap().2
        };
        window.update(cx, find).unwrap()
    };
    let bounds = logo(&mut cx);
    picture_click(&mut cx, window, bounds.center(), 1);
    window
        .update(&mut cx, |editor, _, cx| editor.crop_picture(cx))
        .unwrap();
    draw(&mut cx, window);
    let from = point(bounds.right() - px(4.), bounds.center().y);
    let to = from - point(bounds.size.width * 0.5, px(0.));
    let (button, click_count) = (MouseButton::Left, 1);
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: from,
            click_count,
            ..Default::default()
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: to,
            click_count,
            ..Default::default()
        }),
    ] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
        })
        .unwrap();
        draw(&mut cx, window);
    }
    let text = |cx: &mut HeadlessAppContext| {
        let text = |editor: &mut Editor, _: &mut Window, _: &mut Context<Editor>| {
            String::from_utf8(editor.bytes()).unwrap()
        };
        window.update(cx, text).unwrap()
    };
    let cropped = source.replace("box=4x3", "box=2x3 crop=0,50,0,0");
    assert_eq!(text(&mut cx), cropped);
    // The whole picture stays in sight until one is done.
    assert_eq!(logo(&mut cx).size, bounds.size);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_picture_alt("A [logo]", window, cx);
            assert_eq!(editor.selected_picture_alt().as_deref(), Some("A [logo]"));
        })
        .unwrap();
    let named = cropped.replace("![Logo]", "![A \\[logo\\]]");
    assert_eq!(text(&mut cx), named);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.reset_picture(window, cx)
        })
        .unwrap();
    let whole = named.replace("{box=2x3 crop=0,50,0,0}", "");
    assert_eq!(text(&mut cx), whole);
    for step in [&named[..], &cropped, source] {
        action(&mut cx, window, command::Undo);
        assert_eq!(text(&mut cx), step);
    }
}

#[test]
fn hovering_a_picture_shows_its_alt_text() {
    let source = "![Signed \\[copy\\]](assets/figure.png \"Schedule\") {#plan}\n";
    let (mut cx, window) = open_picture(source, 520., 450.);
    let image = picture_bounds(&mut cx, window);
    let alt = source.find("Signed").unwrap()..source.find("](").unwrap();
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            assert_eq!(view.inline_tooltip_at(image.center()), Some(alt.clone()));
            let projection = editor.projection.as_ref().unwrap().borrow();
            assert_eq!(
                projection.inline_tooltip(alt, None).as_deref(),
                Some("Signed [copy]")
            );
            let caption = view.rows.iter().find(|row| row.figure().is_some()).unwrap();
            assert_eq!(
                caption.shaped.text().to_string(),
                "Schedule \u{2009}#plan\u{2009}"
            );
        })
        .unwrap();
    // A picture without alt text has nothing to show.
    let source = "![](assets/figure.png)\n";
    let (mut cx, window) = open_picture(source, 520., 450.);
    let image = picture_bounds(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            assert_eq!(view.inline_tooltip_at(image.center()), None);
        })
        .unwrap();
}

#[test]
fn arrows_and_escape_leave_a_selected_figure() {
    let source = "First\n\n![Diagram](assets/figure.png) {width=40%}\n\nNext";
    let (mut cx, window) = open_picture(source, 520., 450.);
    for key in ["left", "right", "up", "down", "escape"] {
        draw(&mut cx, window);
        let image = picture_bounds(&mut cx, window);
        picture_click(&mut cx, window, image.center(), 1);
        check_picture(&mut cx, window, source);
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse(host_key(key)).unwrap(), cx);
        })
        .unwrap();
        window
            .update(&mut cx, |editor, _, _| {
                assert_eq!(editor.selected_figure(), None, "{key}");
                let [selection] = editor.selections().try_into().unwrap();
                assert_eq!(selection.anchor, selection.head);
                assert_eq!(editor.bytes(), source.as_bytes());
            })
            .unwrap();
    }
}

#[test]
fn quotes_and_dashes_are_improved_and_one_undo_gives_back_the_key() {
    let (mut cx, window) = open_formatted("");
    let mut type_at = |source: &str, at: usize, keys: &str, after: &str, undone: &str| {
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_smart_typing(true);
                let all = 0..editor.snapshot().len();
                editor.replace_ranges(
                    &[all],
                    source,
                    crate::document::EditKind::Source,
                    window,
                    cx,
                );
                editor.set_selections(vec![Selection::caret(at)], window, cx);
                for key in keys.chars() {
                    editor.replace_text_in_range(None, &key.to_string(), window, cx);
                }
                assert_eq!(editor.snapshot().text(), after);
                editor.undo_or_redo(false, window, cx);
                assert_eq!(editor.snapshot().text(), undone);
            })
            .unwrap();
    };
    type_at("The **a**", 6, "\"", "The “**a**", "The \"**a**");
    type_at("The **a**", 7, "\"", "The **a”**", "The **a\"**");
    type_at("One", 3, " - ", "One – ", "One - ");
    type_at(
        "|= A |\n| b |\n",
        10,
        "'",
        "|= A |\n| b’ |\n",
        "|= A |\n| b' |\n",
    );
    type_at("A `b` c", 4, "\"", "A `b\"` c", "A `b` c");
}

#[test]
fn formatted_edits_preserve_syntax_and_restore_selections() {
    struct Case {
        source: &'static str,
        before: Selection,
        action: &'static str,
        edited: &'static str,
        after: usize,
    }
    let cases = [
        Case {
            source: "**word**",
            before: Selection::caret(6),
            action: "x",
            edited: "**wordx**",
            after: 7,
        },
        Case {
            source: "a**word**",
            before: Selection::caret(1),
            action: "backspace",
            edited: "**word**",
            after: 0,
        },
        Case {
            source: "a**word**",
            before: Selection::caret(4),
            action: "backspace",
            edited: "a**ord**",
            after: 1,
        },
        Case {
            source: "**word**",
            before: Selection { anchor: 2, head: 6 },
            action: "backspace",
            edited: "",
            after: 0,
        },
        Case {
            source: "**a** __b__",
            before: Selection { anchor: 3, head: 9 },
            action: "delete",
            edited: "**a**",
            after: 3,
        },
        Case {
            source: "#. Pay",
            before: Selection::caret(6),
            action: "enter",
            edited: "#. Pay\n#. ",
            after: 10,
        },
        Case {
            source: "- Pay\n- ",
            before: Selection::caret(8),
            action: "enter",
            edited: "- Pay\n",
            after: 6,
        },
        Case {
            source: "Signature\nName",
            before: Selection::caret(3),
            action: "enter",
            edited: "Sig\nnature\nName",
            after: 4,
        },
        Case {
            source: "Signature\nName",
            before: Selection::caret(3),
            action: "shift-enter",
            edited: "Sig\nnature\nName",
            after: 4,
        },
        Case {
            source: "> First text\n> Second",
            before: Selection::caret(8),
            action: "enter",
            edited: "> First \n> text\n> Second",
            after: 11,
        },
        Case {
            source: "1. Pay",
            before: Selection::caret(6),
            action: "enter",
            edited: "1. Pay\n",
            after: 7,
        },
        Case {
            source: "#. One\n#. Two",
            before: Selection::caret(11),
            action: "tab",
            edited: "#. One\n   #. Two",
            after: 14,
        },
        Case {
            source: "#. One\n   #. Two",
            before: Selection::caret(14),
            action: "shift-tab",
            edited: "#. One\n#. Two",
            after: 11,
        },
        Case {
            source: "a [word]{color=red} b",
            before: Selection::caret(7),
            action: "x",
            edited: "a [wordx]{color=red} b",
            after: 8,
        },
        Case {
            source: "a [word]{color=red} b",
            before: Selection::caret(5),
            action: "enter",
            edited: "a [wo]{color=red}\n[rd]{color=red} b",
            after: 19,
        },
        Case {
            source: "a [w]{color=red} b",
            before: Selection::caret(4),
            action: "backspace",
            edited: "a  b",
            after: 2,
        },
        Case {
            source: "a []{color=red} b",
            before: Selection::caret(3),
            action: "x",
            edited: "a [x]{color=red} b",
            after: 4,
        },
        Case {
            source: "Red {color=red}",
            before: Selection::caret(3),
            action: "enter",
            edited: "Red {color=red}\n",
            after: 16,
        },
    ];
    for case in cases {
        let (mut cx, window) = open_formatted(case.source);
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![case.before], window, cx)
            })
            .unwrap();
        draw(&mut cx, window);
        key(&mut cx, window, case.action);
        check(&mut cx, window, case.edited, Selection::caret(case.after));
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, case.source, case.before);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, case.edited, Selection::caret(case.after));
    }
}

#[test]
fn formatted_double_click_replaces_bold_word_and_ime_composes_inside_italic() {
    let source = "# Agreement\n\nseek **agreement** and *consent*";
    let (mut cx, window) = open_formatted(source);
    let at = source.find("agreement").unwrap();
    let click = window
        .update(&mut cx, |editor, _, _| {
            let viewport = editor.viewport.as_ref().unwrap();
            assert!(viewport.rows[0].height > viewport.rows[2].height);
            viewport
                .caret_bounds(layout::Caret {
                    offset: at + 2,
                    affinity: crate::Affinity::After,
                })
                .unwrap()
                .origin
                + point(px(1.), px(8.))
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: click,
                click_count: 2,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: click,
                click_count: 2,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    let before = Selection {
        anchor: at,
        head: at + "agreement".len(),
    };
    check(&mut cx, window, source, before);
    key(&mut cx, window, "x");
    let edited = "# Agreement\n\nseek **x** and *consent*";
    check(&mut cx, window, edited, Selection::caret(at + 1));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, before);
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, edited, Selection::caret(at + 1));

    let italic_end = edited.find("consent").unwrap() + "consent".len();
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![Selection::caret(italic_end)], window, cx);
            editor.replace_and_mark_text_in_range(None, "に", Some(1..1), window, cx);
            assert_eq!(
                editor.marked_text_range(window, cx),
                Some(italic_end..italic_end + 1)
            );
            assert!(
                editor
                    .bounds_for_range(italic_end..italic_end + 1, Default::default(), window, cx)
                    .is_some()
            );
            editor.replace_and_mark_text_in_range(None, "日本", Some(2..2), window, cx);
            editor.replace_text_in_range(None, "日本", window, cx);
            assert_eq!(editor.marked_text_range(window, cx), None);
        })
        .unwrap();
    let composed = "# Agreement\n\nseek **x** and *consent日本*";
    check(
        &mut cx,
        window,
        composed,
        Selection::caret(italic_end + "日本".len()),
    );
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, edited, Selection::caret(italic_end));
    action(&mut cx, window, command::Redo);
    check(
        &mut cx,
        window,
        composed,
        Selection::caret(italic_end + "日本".len()),
    );
}

#[test]
fn switching_projections_preserves_exact_source_selection_and_scroll() {
    let source = "# First\n\nFirst prose line\nSecond prose **line**.\n\n".repeat(12);
    let (mut cx, window) = open_formatted(&source);
    let selected = Selection { anchor: 4, head: 1 };
    let scroll = window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![selected], window, cx);
            editor.scroll_by(px(149.), window);
            editor.set_formatted(None, cx);
            editor.scroll
        })
        .unwrap();
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, cx| {
            assert_eq!(editor.scroll.anchor, scroll.anchor);
            assert_eq!(editor.scroll.inset, scroll.inset);
            editor.set_formatted(Some(formatted_options(true)), cx);
        })
        .unwrap();
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, cx| {
            assert_eq!(
                editor.scroll.anchor.to_offset(&editor.document.buffer),
                scroll.anchor.to_offset(&editor.document.buffer)
            );
            assert_eq!(editor.scroll.inset, scroll.inset);
            assert!(
                editor
                    .viewport
                    .as_ref()
                    .unwrap()
                    .rows
                    .iter()
                    .any(|row| row.shaped.text().contains("**"))
            );
            editor.set_formatted(Some(formatted_options(false)), cx);
        })
        .unwrap();
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            assert!(
                editor
                    .viewport
                    .as_ref()
                    .unwrap()
                    .rows
                    .iter()
                    .any(|row| row.shaped.text() == "Second prose line.")
            );
        })
        .unwrap();
    check(&mut cx, window, &source, selected);
}

#[test]
fn formatted_paste_escapes_only_parsed_markup_and_copy_exposes_visible_text() {
    let (mut cx, window) = open_formatted("");
    // Not Markdown, so the paste is literal.
    let input = "#. Heading\n==marked== and {{buyer}}";
    window
        .update(&mut cx, |editor, window, cx| {
            editor.paste(
                gpui_kit::ClipboardItem::new_string(input.to_owned()),
                window,
                cx,
            );
        })
        .unwrap();
    let escaped = "\\#. Heading\n\\==marked== and \\{{buyer}}";
    check(&mut cx, window, escaped, Selection::caret(escaped.len()));
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let rows = &editor.viewport.as_ref().unwrap().rows;
            assert_eq!(rows[0].shaped.text(), "#. Heading");
            assert_eq!(rows[1].shaped.text(), "==marked== and {{buyer}}");
        })
        .unwrap();
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, "", Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, escaped, Selection::caret(escaped.len()));
    action(&mut cx, window, command::SelectAll);
    action(&mut cx, window, command::Copy);
    cx.update(|cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), input));
}

/// Give the editor the settings and fields of a folio as one JSON.
fn set_fields(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, json: &str) {
    let fields = folio_format::Fields::from_json(json.as_bytes()).unwrap();
    window
        .update(cx, |editor, _, cx| {
            editor.set_package_fields(Some(std::sync::Arc::new(fields)), cx)
        })
        .unwrap();
    draw(cx, window);
}

#[test]
fn formatted_field_is_one_caret_step_and_one_edit() {
    let source = "Pay {{buyer}} today.";
    let start = source.find("{{buyer}}").unwrap();
    let end = start + "{{buyer}}".len();
    let (mut cx, window) = open_formatted(source);
    set_fields(&mut cx, window, r#"{"buyer": "The library"}"#);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![Selection::caret(start)], window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    key(&mut cx, window, "right");
    check(&mut cx, window, source, Selection::caret(end));
    key(&mut cx, window, "left");
    check(&mut cx, window, source, Selection::caret(start));
    key(&mut cx, window, "delete");
    let edited = "Pay  today.";
    check(&mut cx, window, edited, Selection::caret(start));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, Selection::caret(start));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, edited, Selection::caret(start));
}

#[test]
fn labels_and_start_values_show_as_tags_that_never_take_the_caret() {
    let source = "#. Sale {start=3 #sale}\nNext\n";
    let end = source.find(" {").unwrap();
    let next = source.find("Next").unwrap();
    let (mut cx, window) = open_formatted(source);
    let row_text = |cx: &mut HeadlessAppContext| {
        window
            .update(cx, |editor, _, _| {
                editor.viewport.as_ref().unwrap().rows[0]
                    .shaped
                    .text()
                    .to_string()
            })
            .unwrap()
    };
    assert_eq!(
        row_text(&mut cx),
        "3.  Sale \u{2009}Start\u{a0}3\u{2009} \u{2009}#sale\u{2009}"
    );
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![Selection::caret(end)], window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    key(&mut cx, window, "right");
    check(&mut cx, window, source, Selection::caret(next));
    key(&mut cx, window, "left");
    check(&mut cx, window, source, Selection::caret(end));
    key(&mut cx, window, "s");
    let typed = "#. Sales {start=3 #sale}\nNext\n";
    check(&mut cx, window, typed, Selection::caret(end + 1));
    key(&mut cx, window, "backspace");
    key(&mut cx, window, "backspace");
    let deleted = "#. Sal {start=3 #sale}\nNext\n";
    check(&mut cx, window, deleted, Selection::caret(end - 1));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, Selection::caret(end));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, deleted, Selection::caret(end - 1));
    // Show Markup shows the syntax itself, without tags.
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_formatted(Some(formatted_options(true)), cx);
        })
        .unwrap();
    draw(&mut cx, window);
    assert_eq!(row_text(&mut cx), "#. Sal {start=3 #sale}");
}

#[test]
fn hovering_a_cross_reference_names_its_target() {
    use crate::Affinity::{After, Before};

    let source = "#. Sale {#sale}\nSee [](#sale) now.\n";
    let (mut cx, window) = open_formatted(source);
    let start = source.find("[](#sale)").unwrap();
    let end = start + "[](#sale)".len();
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let caret = |offset, affinity| {
                view.caret_bounds(layout::Caret { offset, affinity })
                    .unwrap()
            };
            let (left, right) = (caret(start, After), caret(end, Before));
            let middle = point((left.left() + right.left()) / 2., left.center().y);
            assert_eq!(view.inline_tooltip_at(middle), Some(start..end));
            let text = caret(start - 2, After);
            assert_eq!(view.inline_tooltip_at(text.center()), None);
            let projection = editor.projection.as_ref().unwrap().borrow();
            assert_eq!(
                projection.inline_tooltip(start..end, None).as_deref(),
                Some("#sale\nSale")
            );
        })
        .unwrap();
}

#[test]
fn a_click_ticks_a_checkbox_and_a_drag_selects_it() {
    use crate::Affinity::{After, Before};

    let source = "- ☐ Read\r\n- ☒ Sign\r\n";
    let (mut cx, window) = open_formatted(source);
    let place = |cx: &mut HeadlessAppContext, at: usize| {
        window
            .update(cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                let caret = |offset, affinity| {
                    view.caret_bounds(layout::Caret { offset, affinity })
                        .unwrap()
                };
                let (left, right) = (caret(at, After), caret(at + 3, Before));
                let quarter = (right.left() - left.left()) / 4.;
                let y = left.center().y;
                [
                    point(left.left() + quarter, y),
                    point(right.left() - quarter, y),
                    point(right.left() + quarter * 8., y),
                ]
            })
            .unwrap()
    };
    let click = |cx: &mut HeadlessAppContext, at| {
        drag_mouse_down(cx, window, at);
        drag_mouse_up(cx, window, at);
        draw(cx, window);
    };
    // Either half of the box, and each click after the other.
    let [left, right, away] = place(&mut cx, 2);
    click(&mut cx, left);
    let ticked = source.replace('☐', "☑");
    check(&mut cx, window, &ticked, Selection::caret(2));
    click(&mut cx, right);
    check(&mut cx, window, source, Selection::caret(5));
    click(&mut cx, right);
    check(&mut cx, window, &ticked, Selection::caret(5));
    key(&mut cx, window, "cmd-z");
    check(&mut cx, window, source, Selection::caret(5));

    // A box that Word crossed is ticked. The buffer has no carriage return.
    let second = source.replace('\r', "").find('☒').unwrap();
    let [cross, ..] = place(&mut cx, second);
    click(&mut cx, cross);
    let off = source.replace('☒', "☐");
    check(&mut cx, window, &off, Selection::caret(second));

    // A drag from the box selects, and changes nothing.
    drag_mouse_down(&mut cx, window, left);
    drag_mouse_move(&mut cx, window, away);
    drag_mouse_up(&mut cx, window, away);
    draw(&mut cx, window);
    let selection = window
        .update(&mut cx, |editor, _, _| editor.selections()[0])
        .unwrap();
    assert!(!selection.range().is_empty());
    check(&mut cx, window, &off, selection);

    // The signs of the source are text.
    window
        .update(&mut cx, |editor, _, cx| editor.set_formatted(None, cx))
        .unwrap();
    draw(&mut cx, window);
    let [left, ..] = place(&mut cx, 2);
    click(&mut cx, left);
    check(&mut cx, window, &off, Selection::caret(2));
}

#[test]
fn a_footnote_is_one_step_in_rich_text_and_a_click_opens_it() {
    use crate::Affinity::{After, Before};

    let source = "Read[footnote: Note text.].\r\n";
    let (mut cx, window) = open_formatted(source);
    let start = source.find('[').unwrap();
    let end = source.find(']').unwrap() + 1;
    let at = window
        .update(&mut cx, |editor, window, cx| {
            let view = editor.viewport.as_ref().unwrap();
            let caret = |offset, affinity| {
                view.caret_bounds(layout::Caret { offset, affinity })
                    .unwrap()
            };
            let (left, right) = (caret(start, After), caret(end, Before));
            let at = point((left.left() + right.left()) / 2., left.center().y);
            assert_eq!(view.inline_tooltip_at(at), Some(start..end));
            assert_eq!(view.footnote_at(at), Some(start..end));
            // A match or a misspelling in the note shows on its number.
            let word = start + 11..start + 15;
            let number = view.highlights(0, start..end, false);
            assert_eq!(number.len(), 1);
            assert_eq!(view.highlights(0, word, false), number);
            assert_eq!(editor.feedback_formatted_line(start), "Read1.");
            editor.set_selections(vec![Selection::caret(start - 1)], window, cx);
            at
        })
        .unwrap();
    draw(&mut cx, window);
    for caret in [start, end, end + 1] {
        key(&mut cx, window, "right");
        check(&mut cx, window, source, Selection::caret(caret));
    }
    let opened = Rc::new(RefCell::new(Vec::new()));
    let events = opened.clone();
    window
        .update(&mut cx, |_, _, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event, _| {
                if let EditorEvent::OpenFootnote(note) = event {
                    events.borrow_mut().push(note.clone());
                }
            })
            .detach();
        })
        .unwrap();
    drag_mouse_down(&mut cx, window, at);
    assert_eq!(*opened.borrow(), vec![start..end]);
    check(&mut cx, window, source, Selection::caret(end));

    // A selection takes a note whole, and a caret stands beside it.
    window
        .update(&mut cx, |editor, window, cx| {
            let inside = start + 14;
            editor.set_selections(vec![Selection::caret(inside)], window, cx);
            assert_eq!(editor.selections(), [Selection::caret(end)]);
            let (anchor, head) = (inside, 0);
            editor.set_selections(vec![Selection { anchor, head }], window, cx);
            assert_eq!(editor.selections(), [Selection { anchor: end, head }]);
            editor.set_formatted(None, cx);
            editor.set_selections(vec![Selection::caret(inside)], window, cx);
            assert_eq!(editor.selections(), [Selection::caret(inside)]);
            editor.set_formatted(Some(formatted_options(false)), cx);
            assert_eq!(editor.selections(), [Selection::caret(end)]);
        })
        .unwrap();
}

#[test]
fn deleted_review_inlays_wrap_scroll_and_never_enter_a_source_selection() {
    use folio_format::compare::ChangeKind;

    let source = "Seller shall deliver.";
    let deleted = "several words from an earlier version ".repeat(18);
    for formatted in [false, true] {
        let (mut cx, window) = open(source.as_bytes(), 235., 135., false);
        window
            .update(&mut cx, |editor, _, cx| {
                if formatted {
                    editor.set_formatted(Some(formatted_options(false)), cx);
                }
                editor.set_review_marks(
                    vec![crate::ReviewMark {
                        range: 7..7,
                        kind: ChangeKind::Delete,
                        deleted: Some(deleted.clone().into()),
                        proposed: None,
                        remove_live: false,
                        agent_proposal: None,
                    }],
                    cx,
                );
            })
            .unwrap();
        draw(&mut cx, window);
        for _ in 0..8 {
            key(&mut cx, window, "right");
        }
        check(&mut cx, window, source, Selection::caret(8));
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, window, _| {
                assert!(editor.scroll_by(px(-88.), window));
            })
            .unwrap();
        draw(&mut cx, window);
        let hit = window
            .update(&mut cx, |editor, _, _| {
                let viewport = editor.viewport.as_ref().unwrap();
                let (index, row) = viewport
                    .rows
                    .iter()
                    .enumerate()
                    .find(|(_, row)| row.shaped.text().contains("earlier"))
                    .unwrap();
                assert!(viewport.layout.review_changed(row));
                assert!(
                    viewport
                        .highlights(index, 0..source.len(), false)
                        .is_empty()
                );
                point(row.left + row.shaped.width() / 2., row.text_y() + px(8.))
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: hit,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
        check(&mut cx, window, source, Selection::caret(7));
    }
}

/// A deleted clause does not run into the one that is there now, and has no
/// line number: it is not a line of the document. The line before has no bar.
#[test]
fn deleted_lines_stand_on_lines_of_their_own() {
    use folio_format::compare::ChangeKind;

    let source = "1. One\n2. Three";
    let deletions = [
        (
            "1. One\n\n2. Three",
            7,
            "2. Two",
            [
                ("1. One", Some(0), false),
                ("2. Two", Some(1), true),
                ("2. Three", Some(2), false),
            ],
        ),
        (
            source,
            7,
            "2. Two\n",
            [
                ("1. One", Some(0), false),
                ("2. Two", None, true),
                ("2. Three", Some(1), true),
            ],
        ),
        (
            source,
            source.len(),
            "\n3. Four",
            [
                ("1. One", Some(0), false),
                ("2. Three", Some(1), false),
                ("3. Four", None, true),
            ],
        ),
    ];
    for formatted in [false, true] {
        for (source, at, deleted, expected) in deletions {
            let (mut cx, window) = open(source.as_bytes(), 400., 300., false);
            window
                .update(&mut cx, |editor, _, cx| {
                    if formatted {
                        editor.set_formatted(Some(formatted_options(false)), cx);
                    }
                    let mark = crate::ReviewMark {
                        range: at..at,
                        kind: ChangeKind::Delete,
                        deleted: Some(deleted.into()),
                        proposed: None,
                        remove_live: false,
                        agent_proposal: None,
                    };
                    editor.set_review_marks(vec![mark], cx);
                })
                .unwrap();
            draw(&mut cx, window);
            let rows = window
                .update(&mut cx, |editor, _, _| {
                    let viewport = editor.viewport.as_ref().unwrap();
                    let rows = viewport.rows.iter().map(|row| {
                        let changed = viewport.layout.review_changed(row);
                        (row.shaped.text().to_string(), row.number(), changed)
                    });
                    rows.collect::<Vec<_>>()
                })
                .unwrap();
            let expected =
                expected.map(|(text, number, changed)| (text.to_owned(), number, changed));
            assert_eq!(rows, expected, "formatted: {formatted}");
            check(&mut cx, window, source, Selection::caret(0));
        }
    }
}

#[test]
fn spelling_suggestions_preserve_source_bytes_selection_and_history() {
    for formatted in [false, true] {
        for (source, pieces, expected, after) in [
            (
                "**agrement**\r\n",
                std::iter::once(2..10).collect::<Vec<_>>(),
                "**agreement**\r\n",
                11,
            ),
            ("**pay**mnt\r\n", vec![2..5, 7..10], "**payment**\r\n", 9),
            ("pay**mnt**\r\n", vec![0..3, 5..8], "payment\r\n", 7),
        ] {
            let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
            let before = Selection {
                anchor: pieces.last().unwrap().end,
                head: pieces[0].start,
            };
            let suggestion = if source.contains("pay") {
                "payment"
            } else {
                "agreement"
            };
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.ensure_projection();
                    if formatted {
                        editor.set_formatted(
                            Some(crate::FormattedOptions {
                                show_markup: false,
                                dark: false,
                                page_break: "".into(),
                                repeat: crate::tests::repeat_label(),
                                repeat_end: "End of repeat".into(),
                                header: "Header".into(),
                                footer: "Footer".into(),
                                text_box: "Text box".into(),
                                line: "Line".into(),
                                contents: "Contents".into(),
                                repeated_contents: "Repeated contents".into(),
                                start_tag: "".into(),
                                unchecked_tag: Some("".into()),
                                figure_width_unit: "%".into(),
                                drag_table: "".into(),
                                drag_table_row: "".into(),
                            }),
                            cx,
                        );
                    }
                    editor.set_selections(vec![before], window, cx);
                    editor.replace_spelling(&pieces, suggestion, window, cx);
                })
                .unwrap();
            check(&mut cx, window, expected, Selection::caret(after));
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.undo_or_redo(false, window, cx)
                })
                .unwrap();
            check(&mut cx, window, source, before);
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.undo_or_redo(true, window, cx)
                })
                .unwrap();
            check(&mut cx, window, expected, Selection::caret(after));
        }
    }
}

#[test]
fn a_value_wider_than_its_row_wraps_and_no_row_starts_with_a_space() {
    let source = "By {{seller_company_name}} (company number 12).";
    for width in (150..=420).step_by(10) {
        let (mut cx, window) = open(source.as_bytes(), width as f32, 400., false);
        window
            .update(&mut cx, |editor, _, cx| {
                editor.set_formatted(Some(formatted_options(false)), cx)
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let rows = &editor.viewport.as_ref().unwrap().rows;
                let text: String = rows.iter().map(|row| row.shaped.text()).collect();
                assert_eq!(text, "By [seller_company_name] (company number 12).");
                let edge = editor.viewport.as_ref().unwrap().layout.bounds.right();
                for row in rows {
                    let text = row.shaped.text();
                    assert!(!text.starts_with(' '), "{width}");
                    // Every word is on the page; spaces may hang off the row.
                    if !text.ends_with(' ') {
                        assert!(row.left + row.shaped.width() <= edge, "{width}");
                    }
                }
            })
            .unwrap();
    }
}

#[test]
fn a_value_over_two_rows_is_still_one_step_for_the_caret() {
    let source = "By {{seller}} here.";
    let start = source.find("{{").unwrap();
    let end = source.find("}}").unwrap() + 2;
    let (mut cx, window) = open(source.as_bytes(), 200., 400., false);
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_formatted(Some(formatted_options(false)), cx)
        })
        .unwrap();
    set_fields(
        &mut cx,
        window,
        r#"{"seller": "Alder Basin Instruments Holdings Limited of Bristol"}"#,
    );
    let rows = window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![Selection::caret(start)], window, cx);
            editor.viewport.as_ref().unwrap().rows.len()
        })
        .unwrap();
    assert!(rows >= 3, "{rows}");
    draw(&mut cx, window);
    key(&mut cx, window, "right");
    check(&mut cx, window, source, Selection::caret(end));
    key(&mut cx, window, "left");
    check(&mut cx, window, source, Selection::caret(start));
    // Down through every row and back up, the caret is never inside it.
    for direction in ["down", "up"] {
        for _ in 0..rows {
            key(&mut cx, window, direction);
            window
                .update(&mut cx, |editor, _, _| {
                    let head = editor.selections()[0].head;
                    assert!(head <= start || head >= end, "{direction}: {head}");
                })
                .unwrap();
        }
        let expected = if direction == "down" { end } else { start };
        window
            .update(&mut cx, |editor, _, _| {
                let head = editor.selections()[0].head;
                if direction == "down" {
                    assert!(head >= expected, "{head}");
                } else {
                    assert!(head <= expected, "{head}");
                }
            })
            .unwrap();
    }
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![Selection::caret(end)], window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    key(&mut cx, window, "backspace");
    check(&mut cx, window, "By  here.", Selection::caret(start));
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, Selection::caret(end));
}

#[test]
fn the_space_beside_the_text_shrinks_with_a_page_that_has_no_room() {
    let (mut cx, window) = open(b"Agreement", 424., 160., false);
    for (whole, inset) in [
        (400., 48.),
        (300., 48.),
        (800., 24.),
        (900., 48. * 400. / 900.),
    ] {
        window
            .update(&mut cx, |editor, _, cx| {
                editor.page_width().set(Some(px(whole)));
                editor.set_appearance(
                    crate::EditorAppearance {
                        page: Some(crate::PageStyle {
                            trailing: false,
                            margin: px(24.),
                            desk: px(0.),
                            text_inset: px(48.),
                            radius: px(8.),
                            background: gpui_kit::rgb(0xffffff).into(),
                        }),
                        ..Default::default()
                    },
                    cx,
                );
                cx.notify();
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let viewport = editor.viewport.as_ref().unwrap();
                assert_eq!(viewport.layout.text_inset(), px(inset));
                // The sheet still has its top edge.
                assert!(viewport.shows_page_top());
            })
            .unwrap();
    }
}

#[test]
fn a_page_stands_in_the_middle_of_its_room_or_at_its_right() {
    let (mut cx, window) = open(b"Agreement", 1000., 160., false);
    for (trailing, left) in [(false, px(288.)), (true, px(588.))] {
        window
            .update(&mut cx, |editor, _, cx| {
                editor.page_width().set(Some(px(400.)));
                editor.set_appearance(
                    crate::EditorAppearance {
                        page: Some(crate::PageStyle {
                            trailing,
                            margin: px(24.),
                            desk: px(0.),
                            text_inset: crate::layout::PAGE_TEXT_INSET,
                            radius: px(8.),
                            background: gpui_kit::rgb(0xffffff).into(),
                        }),
                        ..Default::default()
                    },
                    cx,
                );
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let page = editor.viewport.as_ref().unwrap().layout.bounds;
                assert_eq!((page.left(), page.size.width), (left, px(400.)));
            })
            .unwrap();
    }
}

#[test]
fn both_views_use_interface_numbers_and_scroll_the_page_margin() {
    use gpui_kit::{font, rgb};

    let source = format!("# Agreement\n\n{}", "First paragraph.\n\n".repeat(12));
    for formatted in [false, true] {
        let (mut cx, window) = open(source.as_bytes(), 400., 160., false);
        window
            .update(&mut cx, |editor, _, cx| {
                editor.set_formatted(formatted.then(|| formatted_options(false)), cx);
                editor.set_appearance(
                    crate::EditorAppearance {
                        gutter_font: font("Helvetica"),
                        gutter_size: px(15.),
                        page: Some(crate::PageStyle {
                            trailing: false,
                            margin: px(24.),
                            desk: px(0.),
                            text_inset: crate::layout::PAGE_TEXT_INSET,
                            radius: px(8.),
                            background: rgb(0xffffff).into(),
                        }),
                        ..Default::default()
                    },
                    cx,
                );
            })
            .unwrap();
        let check_margin = |cx: &mut HeadlessAppContext, margin| {
            draw(cx, window);
            window
                .update(cx, |editor, window, _| {
                    let viewport = editor.viewport.as_ref().unwrap();
                    let layout = &viewport.layout;
                    let first = viewport.drag_row_bounds(&viewport.rows[0]).start;
                    assert_eq!(first - layout.bounds.top(), margin);
                    assert_eq!(viewport.rows[0].text_y(), first);
                    assert_eq!(viewport.rows[0].number(), Some(0));
                    assert_eq!(viewport.rows[1].number(), Some(1));
                    assert_eq!(viewport.rows[2].number(), Some(2));
                    assert_eq!(viewport.rows[3].number(), Some(3));
                    assert_eq!(
                        editor.scrollbar.handle().metrics.get().offset,
                        px(32.) - margin
                    );
                    let label = layout.shape_number(1.to_string(), false, false, window);
                    let mut expected = font("Helvetica");
                    expected.features = gpui_kit::FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
                    assert_eq!(
                        label.runs[0].font_id,
                        window.text_system().resolve_font(&expected)
                    );
                    assert_eq!(label.font_size, px(15.));
                    for number in 2..10 {
                        assert_eq!(
                            layout
                                .shape_number(number.to_string(), false, false, window)
                                .width,
                            label.width
                        );
                    }
                })
                .unwrap();
        };
        check_margin(&mut cx, px(32.));
        window
            .update(&mut cx, |editor, window, _| {
                assert!(editor.scroll_by(px(10.), window))
            })
            .unwrap();
        check_margin(&mut cx, px(22.));
        window
            .update(&mut cx, |editor, window, _| {
                assert!(editor.scroll_by(px(-100.), window))
            })
            .unwrap();
        check_margin(&mut cx, px(32.));
        window
            .update(&mut cx, |editor, window, _| {
                assert!(editor.scroll_by(px(10_000.), window))
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let viewport = editor.viewport.as_ref().unwrap();
                assert_eq!(viewport.rows.last().unwrap().range().end, source.len());
                assert!((viewport.bottom() - viewport.layout.bounds.bottom()).abs() < px(0.01));
            })
            .unwrap();
    }
}

#[test]
fn page_insets_and_three_digit_gutter_in_both_editing_views() {
    let source = (1..=12).map(|i| format!("Line {i}\n")).collect::<String>();
    for rich in [false, true] {
        let (mut cx, window) = open_drag_page(&source, rich, 450.);
        for numbers in [false, true] {
            for zoom in [0.75, 1., 1.5] {
                window
                    .update(&mut cx, |editor, _, cx| {
                        editor.set_appearance(
                            crate::EditorAppearance {
                                line_numbers: numbers,
                                gutter_size: px(12. * zoom),
                                ..editor.appearance.clone()
                            },
                            cx,
                        );
                    })
                    .unwrap();
                draw(&mut cx, window);
                window
                    .update(&mut cx, |editor, window, _| {
                        let view = editor.viewport.as_ref().unwrap();
                        let layout = &view.layout;
                        let first = &view.rows[0];
                        let last = view.rows.last().unwrap();
                        let equal = |actual: Pixels, expected: Pixels| {
                            assert!(
                                (actual - expected).abs() < px(0.01),
                                "{actual:?} != {expected:?}"
                            );
                        };
                        if numbers {
                            let label = layout.shape_number(999.to_string(), false, false, window);
                            equal(
                                layout.number_right - label.width - layout.bounds.left(),
                                px(12.),
                            );
                            equal(layout.gutter_right - layout.number_right, px(12.));
                            equal(layout.text_left - layout.gutter_right, px(32.));
                        } else {
                            equal(layout.text_left - layout.bounds.left(), px(32.));
                        }
                        equal(first.left, layout.text_left);
                        equal(
                            view.drag_row_bounds(first).start - layout.bounds.top(),
                            px(32.),
                        );
                        equal(view.bottom() - view.drag_row_bounds(last).end, px(32.));
                        equal(
                            layout.bounds.right() - layout.text_left - layout.figure_column(),
                            px(32.),
                        );
                        let measure = px(320. * zoom);
                        equal(
                            editor.width_for_measure(measure, window)
                                - (layout.text_left - layout.bounds.left())
                                - px(32.),
                            measure,
                        );
                    })
                    .unwrap();
            }
        }
    }
}

#[test]
fn input_rebuild_keeps_the_painted_page_column() {
    let (mut cx, window) = open_drag_page("Visible text", true, 200.);
    window
        .update(&mut cx, |editor, _, _| {
            editor.page_width().set(Some(px(280.)))
        })
        .unwrap();
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, window, cx| {
            let bounds = editor.viewport.as_ref().unwrap().layout.bounds;
            assert!(bounds.left() > px(0.));
            assert_eq!(bounds.size.width, px(280.));
            editor.set_appearance(
                crate::EditorAppearance {
                    line_numbers: false,
                    ..editor.appearance.clone()
                },
                cx,
            );
            assert_eq!(editor.input_viewport(window).unwrap().layout.bounds, bounds);
        })
        .unwrap();
}

fn gutter_point(view: &layout::Viewport, row: &layout::VisualRow) -> Point<Pixels> {
    let layout = &view.layout;
    let right = if layout.shows_numbers() {
        layout.gutter_right
    } else {
        layout.text_left
    };
    let extent = view.drag_row_bounds(row);
    point(
        (layout.bounds.left() + right) / 2.,
        (extent.start + extent.end) / 2.,
    )
}

fn hover(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, at: Point<Pixels>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    draw(cx, window);
}

#[test]
fn gutter_tint_only_shows_over_line_numbers_and_spans_their_wrapped_rows() {
    let wrapped = "A paragraph that wraps across multiple rows at this width. ".repeat(3);
    let source = format!(
        "Short.\n\n{wrapped}\n\n#. Parent\n   #. Child\n\n![Diagram](assets/figure.png) {{width=20%}}\n\nLast."
    );
    let (mut cx, window) = open_picture(&source, 360., 550.);
    let accent = gpui_kit::Background::from(
        shell::palette::Palette::new(false, Default::default()).selection,
    );
    let cases = [
        (0, source.find('\n').unwrap() + 1, false),
        (
            source.find(&wrapped).unwrap(),
            source.find("#. Parent").unwrap() - 1,
            true,
        ),
        (
            source.find("#. Parent").unwrap(),
            source.find("   #. Child").unwrap(),
            false,
        ),
        (
            source.find("![Diagram]").unwrap(),
            source.find("Last.").unwrap() - 1,
            false,
        ),
    ];
    for numbers in [false, true] {
        window
            .update(&mut cx, |editor, _, cx| {
                editor.set_appearance(
                    crate::EditorAppearance {
                        line_numbers: numbers,
                        ..editor.appearance.clone()
                    },
                    cx,
                );
            })
            .unwrap();
        draw(&mut cx, window);
        for (start, end, wrapped) in cases {
            let (gutter, text, tint) = window
                .update(&mut cx, |editor, _, _| {
                    let view = editor.viewport.as_ref().unwrap();
                    let mut rows = view
                        .rows
                        .iter()
                        .filter(|row| (start..end).contains(&row.drag_start()));
                    let first = rows.next().unwrap();
                    let last = rows.next_back().unwrap_or(first);
                    let row = if wrapped { last } else { first };
                    if wrapped {
                        assert!(!row.is_first());
                    }
                    if start == source.find("![Diagram]").unwrap() {
                        assert!(row.figure().is_some());
                    }
                    let pointer = gutter_point(view, row);
                    let left = view.layout.bounds.left() + px(2.);
                    let right = if numbers {
                        view.layout.gutter_right
                    } else {
                        view.layout.text_left
                    } - px(2.);
                    let top = view.drag_row_bounds(first).start;
                    let bottom = view.drag_row_bounds(last).end;
                    (
                        pointer,
                        point(view.layout.text_left + px(4.), pointer.y),
                        Bounds::new(point(left, top), size(right - left, bottom - top)),
                    )
                })
                .unwrap();
            for pointer in [gutter, text, gutter] {
                hover(&mut cx, window, pointer);
                window
                    .update(&mut cx, |_, window, _| {
                        let tint = tint.scale(window.scale_factor());
                        let quads = window.painted_quads();
                        assert_eq!(
                            quads.iter().any(|quad| {
                                quad.bounds.left() == tint.left().round()
                                    && quad.bounds.right() == tint.right().round()
                                    && quad.bounds.top() == tint.top().round()
                                    && quad.bounds.bottom() == tint.bottom().round()
                                    && quad.background == accent
                                    && quad.corner_radii.top_left
                                        == px(4.).scale(window.scale_factor())
                            }),
                            numbers && pointer == gutter,
                            "tint for {start}..{end} at {pointer:?}"
                        );
                        let dot = px(3.).scale(window.scale_factor());
                        assert!(!quads.iter().any(|quad| quad.bounds.size == size(dot, dot)));
                    })
                    .unwrap();
            }
        }
    }
}

#[test]
fn gutter_click_selects_lines_only_when_released_below_the_drag_threshold() {
    let source = "#. Parent\n   #. Child\n\nLast.";
    for rich in [false, true] {
        for numbers in [false, true] {
            let (mut cx, window) = open_drag_page(source, rich, 240.);
            window
                .update(&mut cx, |editor, _, cx| {
                    editor.set_appearance(
                        crate::EditorAppearance {
                            line_numbers: numbers,
                            ..editor.appearance.clone()
                        },
                        cx,
                    );
                })
                .unwrap();
            draw(&mut cx, window);
            let start = window
                .update(&mut cx, |editor, _, _| {
                    let view = editor.viewport.as_ref().unwrap();
                    gutter_point(view, &view.rows[0])
                })
                .unwrap();
            drag_mouse_down(&mut cx, window, start);
            check(&mut cx, window, source, Selection::caret(0));
            let jitter = start + point(px(2.), px(0.));
            drag_mouse_move(&mut cx, window, jitter);
            draw(&mut cx, window);
            check(&mut cx, window, source, Selection::caret(0));
            drag_mouse_up(&mut cx, window, jitter);
            let end = source.find('\n').unwrap() + 1;
            let selected = Selection {
                anchor: 0,
                head: end,
            };
            check(&mut cx, window, source, selected);
            action(&mut cx, window, command::Undo);
            check(&mut cx, window, source, selected);
        }
    }
}

#[test]
fn picture_moves_from_its_gutter_in_one_undo_step() {
    let picture = "![Diagram](assets/figure.png) {width=20%}";
    let source = format!("{picture}\n\nLast.");
    let expected = format!("Last.\n\n{picture}");
    let (mut cx, window) = open_picture(&source, 360., 450.);
    let before = Selection { anchor: 2, head: 4 };
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![before], window, cx);
        })
        .unwrap();
    let last = source.find("Last.").unwrap();
    drag_row(&mut cx, window, 0, last, true, false);
    let after = Selection::caret(expected.find(picture).unwrap());
    check(&mut cx, window, &expected, after);
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, &source, before);
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, &expected, after);
}

#[test]
fn paragraph_drag_targets_collapsed_slots_and_previews_every_drop() {
    let source = "Hello\n\n\nfd\n\nfd\n\nf\n\ndf\n\n\nfd";
    // Plain Text swaps source lines. Rich Text also preserves the existing
    // paragraph spacing by carrying a spare blank when one is available.
    let drops = [
        "Hello\n\n\nfd\n\nfd\n\nf\n\ndf\n\n\nfd",
        "\nHello\n\nfd\n\nfd\n\nf\n\ndf\n\n\nfd",
        "\nHello\n\nfd\n\nfd\n\nf\n\ndf\n\n\nfd",
        "\nfd\n\nHello\n\nfd\n\nf\n\ndf\n\n\nfd",
        "\nfd\n\nHello\n\nfd\n\nf\n\ndf\n\n\nfd",
        "\nfd\n\nfd\n\nHello\n\nf\n\ndf\n\n\nfd",
        "\nfd\n\nfd\n\nHello\n\nf\n\ndf\n\n\nfd",
        "\nfd\n\nfd\n\nf\n\nHello\n\ndf\n\n\nfd",
        "\nfd\n\nfd\n\nf\n\nHello\n\ndf\n\n\nfd",
        "\nfd\n\nfd\n\nf\n\ndf\n\nHello\n\n\nfd",
        "\n\nfd\n\nfd\n\nf\n\ndf\n\nHello\n\nfd",
        "\nfd\n\nfd\n\nf\n\ndf\n\n\nHello\n\nfd",
        "\nfd\n\nfd\n\nf\n\ndf\n\n\nfd\n\nHello",
    ];
    for rich in [false, true] {
        for (row, result) in drops.into_iter().enumerate() {
            let mut lines: Vec<_> = source.split('\n').collect();
            let moved = lines.remove(0);
            lines.insert(row, moved);
            let literal = lines.join("\n");
            let result = if rich { result } else { &literal };
            check_stepped_paragraph_drag(source, (rich, true), 0, row, true, result, "Hello");
        }
        let result = if rich {
            "fd\n\nHello\n\n\nfd\n\nfd\n\nf\n\ndf\n"
        } else {
            "fd\nHello\n\n\nfd\n\nfd\n\nf\n\ndf\n\n"
        };
        for numbers in [false, true] {
            check_stepped_paragraph_drag(source, (rich, numbers), 12, 0, false, result, "fd");
        }
    }
}

fn open_drag_page(
    source: &str,
    rich: bool,
    height: f32,
) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let (mut cx, window) = open(source.as_bytes(), 500., height, false);
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_formatted(rich.then(|| formatted_options(false)), cx);
            editor.set_appearance(
                crate::EditorAppearance {
                    page: Some(crate::PageStyle {
                        trailing: false,
                        margin: px(12.),
                        desk: px(0.),
                        text_inset: crate::layout::PAGE_TEXT_INSET,
                        radius: px(8.),
                        background: gpui_kit::rgb(0xffffff).into(),
                    }),
                    ..Default::default()
                },
                cx,
            );
        })
        .unwrap();
    draw(&mut cx, window);
    (cx, window)
}

fn drag_mouse_down(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, at: Point<Pixels>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: at,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
}

fn drag_mouse_move(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, at: Point<Pixels>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
}

fn drag_mouse_up(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, at: Point<Pixels>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: at,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
}

fn laid_out_rows(view: &layout::Viewport) -> Vec<(String, Option<u32>, Pixels, Pixels)> {
    view.rows
        .iter()
        .map(|row| {
            let extent = view.drag_row_bounds(row);
            (
                row.shaped.text().to_string(),
                row.number(),
                extent.start,
                extent.end,
            )
        })
        .collect()
}

fn scroll_position(editor: &Editor) -> (usize, Pixels, isize) {
    let scroll = editor.scroll;
    (
        scroll.anchor.to_offset(&editor.document.buffer),
        scroll.inset,
        scroll.row_delta,
    )
}

fn check_stepped_paragraph_drag(
    source: &str,
    (rich, numbers): (bool, bool),
    from: usize,
    to: usize,
    below: bool,
    expected: &str,
    moved: &str,
) {
    use std::time::Duration;

    let (mut cx, window) = open_drag_page(source, rich, 500.);
    let before = Selection { anchor: 2, head: 1 };
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![before], window, cx);
            editor.set_appearance(
                crate::EditorAppearance {
                    line_numbers: numbers,
                    ..editor.appearance.clone()
                },
                cx,
            );
        })
        .unwrap();
    draw(&mut cx, window);
    let (start, end, rows, slots, height, scroll) = window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            assert!(view.bottom() < view.layout.bounds.bottom());
            assert_eq!(view.rows.len(), source.lines().count());
            let rows = laid_out_rows(view);
            let start = gutter_point(view, &view.rows[from]);
            let (top, bottom) = (rows[from].2, rows[from].3);
            let height = bottom - top;
            let mut slots: Vec<_> = view
                .rows
                .iter()
                .zip(&rows)
                .map(|(row, (_, _, top, _))| (row.drag_start(), *top))
                .collect();
            slots.push((source.len(), rows.last().unwrap().3));
            let original = to + usize::from(below);
            let destination = original - usize::from(original > from);
            slots.remove(from + 1);
            for (_, y) in &mut slots[from + 1..] {
                *y -= height;
            }
            let end = point(start.x, slots[destination].1 + height / 2.);
            (start, end, rows, slots, height, scroll_position(editor))
        })
        .unwrap();

    drag_mouse_down(&mut cx, window, start);
    // Activate even for a drop at the original slot, while keeping the hand's y.
    let mut position = start + point(px(3.), px(0.));
    let end = point(position.x, end.y);
    let mut previous = None;
    loop {
        drag_mouse_move(&mut cx, window, position);
        draw(&mut cx, window);
        let boundary = window
            .update(&mut cx, |editor, _, _| {
                let drag = editor.row_drag.as_ref().unwrap();
                assert!(drag.dragging);
                let target_y = position.y - height / 2.;
                let (expected, _) = slots
                    .iter()
                    .min_by(|(_, a), (_, b)| {
                        (*a - target_y)
                            .abs()
                            .partial_cmp(&(*b - target_y).abs())
                            .unwrap()
                    })
                    .unwrap();
                let landing = drag.landing.as_ref().unwrap();
                assert_eq!(
                    landing.boundary, *expected,
                    "rich={rich}, y={:?}",
                    position.y
                );
                let view = editor.viewport.as_ref().unwrap();
                assert_eq!(laid_out_rows(view), rows);
                assert_eq!(scroll_position(editor), scroll);
                assert_eq!(editor.bytes(), source.as_bytes());
                assert_eq!(editor.selections(), vec![before]);
                landing.boundary
            })
            .unwrap();
        if let Some(previous) = previous {
            if end.y < start.y {
                assert!(previous >= boundary);
            } else {
                assert!(previous <= boundary);
            }
        }
        previous = Some(boundary);
        cx.advance_clock(Duration::from_millis(16));
        if position == end {
            break;
        }
        position.y += (end.y - position.y).clamp(px(-3.), px(3.));
    }
    for _ in 0..10 {
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let drag = editor.row_drag.as_ref().unwrap();
                assert_eq!(
                    drag.landing.as_ref().map(|landing| landing.boundary),
                    previous
                );
            })
            .unwrap();
        cx.advance_clock(Duration::from_millis(16));
    }
    draw(&mut cx, window);
    let preview = window
        .update(&mut cx, |editor, window, _| {
            let drag = editor.row_drag.as_ref().unwrap();
            let frame = drag.frame.as_ref().unwrap();
            let preview = laid_out_rows(&frame.viewport);
            let row = if expected == source {
                from
            } else {
                expected[..expected.find(moved).unwrap()]
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count()
            };
            let extent = preview[row].2..preview[row].3;
            assert_eq!(frame.gap, Some(extent.clone()));
            let quads = window.painted_quads();
            let extent = extent.start.scale(window.scale_factor()).round()
                ..extent.end.scale(window.scale_factor()).round();
            assert!(quads.iter().any(|quad| {
                quad.border_style == gpui_kit::BorderStyle::Dashed
                    && quad.bounds.top() == extent.start
                    && quad.bounds.bottom() == extent.end
            }));
            preview
        })
        .unwrap();
    drag_mouse_up(&mut cx, window, end);
    let after = if expected == source {
        before
    } else {
        let anchor = expected.find(moved).unwrap();
        Selection {
            anchor,
            head: if rich {
                anchor
            } else {
                anchor
                    + moved.len()
                    + usize::from(expected.as_bytes().get(anchor + moved.len()) == Some(&b'\n'))
            },
        }
    };
    check(&mut cx, window, expected, after);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            assert_eq!(laid_out_rows(editor.viewport.as_ref().unwrap()), preview);
            assert_eq!(scroll_position(editor), scroll);
        })
        .unwrap();
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, before);
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, expected, after);
}

#[test]
fn row_drag_scrolls_only_within_the_visible_edge_zone_and_toward_hidden_content() {
    use std::time::Duration;

    for rich in [false, true] {
        let source = (0..24)
            .map(|i| format!("#. Clause {i}.\n"))
            .collect::<String>();
        let (mut cx, window) = open_drag_page(&source, rich, 200.);
        let (start, edge_handle, bounds, initial, clicked) = window
            .update(&mut cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                let start = gutter_point(view, &view.rows[0]);
                let edge_handle = gutter_point(view, view.rows.last().unwrap());
                (
                    start,
                    edge_handle,
                    view.layout.bounds,
                    scroll_position(editor),
                    editor.row_drag_unit(view.rows.last().unwrap()).unwrap(),
                )
            })
            .unwrap();
        let tick = |cx: &mut HeadlessAppContext| {
            cx.advance_clock(Duration::from_millis(16));
            draw(cx, window);
            window
                .update(cx, |editor, _, _| scroll_position(editor))
                .unwrap()
        };
        assert!(bounds.contains(&edge_handle) && edge_handle.y > bounds.bottom() - px(24.));
        drag_mouse_down(&mut cx, window, edge_handle);
        let under_threshold = edge_handle + point(px(2.), px(0.));
        drag_mouse_move(&mut cx, window, under_threshold);
        assert_eq!(tick(&mut cx), initial, "movement below the drag threshold");
        drag_mouse_up(&mut cx, window, under_threshold);
        let selected = Selection {
            anchor: clicked.start,
            head: clicked.end,
        };
        check(&mut cx, window, &source, selected);
        draw(&mut cx, window);

        drag_mouse_down(&mut cx, window, start);
        assert_eq!(tick(&mut cx), initial);
        drag_mouse_move(&mut cx, window, point(start.x, bounds.top() + px(1.)));
        assert_eq!(tick(&mut cx), initial, "top already visible");
        drag_mouse_move(&mut cx, window, point(start.x, bounds.bottom() - px(25.)));
        assert_eq!(tick(&mut cx), initial, "outside the bottom edge zone");
        drag_mouse_move(&mut cx, window, point(start.x, bounds.bottom() - px(23.)));
        let down = tick(&mut cx);
        assert!(
            down > initial,
            "content below the viewport should scroll in"
        );
        drag_mouse_move(&mut cx, window, point(start.x, bounds.top() + px(25.)));
        assert_eq!(tick(&mut cx), down, "outside the top edge zone");
        drag_mouse_move(&mut cx, window, point(start.x, bounds.top() + px(23.)));
        assert_eq!(
            tick(&mut cx),
            initial,
            "content above the viewport should scroll in"
        );
        drag_mouse_move(&mut cx, window, point(start.x, bounds.bottom() + px(8.)));
        for _ in 0..180 {
            tick(&mut cx);
        }
        let bottom = tick(&mut cx);
        assert!(bottom > down);
        window
            .update(&mut cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                assert_eq!(view.bottom(), bounds.bottom());
                assert_eq!(view.rows.last().unwrap().drag_start(), source.len());
            })
            .unwrap();
        assert_eq!(tick(&mut cx), bottom, "bottom already visible");
        key(&mut cx, window, "escape");
        check(&mut cx, window, &source, selected);
    }
}

#[test]
fn paragraph_drop_keeps_the_scroll_position_of_a_visible_move() {
    let source = (0..24)
        .map(|i| format!("Paragraph {i}.\n\n"))
        .collect::<String>();
    for rich in [false, true] {
        let (mut cx, window) = open_drag_page(&source, rich, 200.);
        window
            .update(&mut cx, |editor, window, _| {
                let layout = &editor.viewport.as_ref().unwrap().layout;
                let delta = layout.page_margin() + layout.row_height * 4.;
                assert!(editor.scroll_by(delta, window));
            })
            .unwrap();
        draw(&mut cx, window);
        let (from, to, scroll) = window
            .update(&mut cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                let from = view.rows[0].drag_start();
                assert_eq!(from, source.find("Paragraph 2.").unwrap());
                let to = view
                    .rows
                    .iter()
                    .rfind(|row| {
                        // A blank before the slot lets the moved paragraph
                        // start at the slot without a separator above it.
                        row.source_row() % 2 == 1
                            && view.drag_row_bounds(row).end <= view.layout.bounds.bottom()
                    })
                    .unwrap()
                    .drag_start();
                (from, to, scroll_position(editor))
            })
            .unwrap();
        drag_row(&mut cx, window, from, to, true, false);
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                assert_ne!(editor.bytes(), source.as_bytes());
                assert_eq!(scroll_position(editor), scroll);
                let view = editor.viewport.as_ref().unwrap();
                let start = editor.selections()[0].range().start;
                let rect = view
                    .caret_bounds(layout::Caret {
                        offset: start,
                        affinity: crate::Affinity::After,
                    })
                    .unwrap();
                assert!(rect.top() >= view.layout.bounds.top());
                assert!(rect.bottom() <= view.layout.bounds.bottom());
            })
            .unwrap();
    }
}

#[test]
fn dropping_at_the_original_slot_leaves_the_previous_edit_at_the_top_of_undo_history() {
    for rich in [false, true] {
        let (mut cx, window) = open_drag_page("Hello\n\nLast", rich, 200.);
        key(&mut cx, window, "x");
        drag_row(&mut cx, window, 0, 0, true, false);
        check(&mut cx, window, "xHello\n\nLast", Selection::caret(1));
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, "Hello\n\nLast", Selection::caret(0));
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, "xHello\n\nLast", Selection::caret(1));
    }
}

#[test]
fn drop_between_blank_rows_keeps_the_gap_in_both_views() {
    let source = "First\n\n\nLast";
    for rich in [false, true] {
        for (from, blank, after, expected, moved) in [
            (0, 6, true, "\nFirst\n\nLast", 1..7),
            (0, 7, false, "\nFirst\n\nLast", 1..7),
            (8, 6, true, "First\n\nLast\n", 7..12),
            (8, 7, false, "First\n\nLast\n", 7..12),
        ] {
            let (mut cx, window) = if rich {
                open_formatted(source)
            } else {
                open(source.as_bytes(), 500., 200., false)
            };
            let old = Selection { anchor: 2, head: 1 };
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.set_selections(vec![old], window, cx)
                })
                .unwrap();
            drag_row(&mut cx, window, from, blank, after, false);
            let new = Selection {
                anchor: moved.start,
                head: if rich { moved.start } else { moved.end },
            };
            check(&mut cx, window, expected, new);
            action(&mut cx, window, command::Undo);
            check(&mut cx, window, source, old);
            action(&mut cx, window, command::Redo);
            check(&mut cx, window, expected, new);
        }
    }
}

#[test]
fn drop_after_the_final_empty_row_keeps_it_before_the_moved_block() {
    let source = "First\n\nLast\n";
    // The blank row that separated First travels with it, so the document
    // does not start with an empty row.
    for rich in [false, true] {
        let (result, start) = if rich {
            ("Last\n\n\nFirst", 7)
        } else {
            ("\nLast\n\nFirst", 7)
        };
        let (mut cx, window) = if rich {
            open_formatted(source)
        } else {
            open(source.as_bytes(), 500., 200., false)
        };
        let old = Selection::caret(0);
        drag_row(&mut cx, window, 0, source.len(), true, false);
        let new = Selection {
            anchor: start,
            head: if rich { start } else { result.len() },
        };
        check(&mut cx, window, result, new);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, old);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, result, new);
    }
}

#[test]
fn rich_drop_on_a_blank_row_preserves_the_surrounding_blocks() {
    for (source, from, to, after, expected, moved) in [
        ("First\n\n\nLast", 8, 6, false, "First\n\nLast\n", 7),
        ("First\n\n\nLast", 0, 7, true, "\nFirst\n\nLast", 1),
        ("\n\nFirst\n\nLast", 2, 0, false, "First\n\n\n\nLast", 0),
        ("First\n\nLast\n\n", 0, 12, true, "\nLast\n\nFirst\n", 7),
        (
            "First\nline.\n\n\nLast",
            0,
            12,
            true,
            "line.\n\nFirst\n\nLast",
            7,
        ),
        (
            "- Parent\n  - Child\n\n\nLast\n",
            9,
            19,
            true,
            "- Parent\n\n- Child\n\nLast\n",
            10,
        ),
        (
            "First\r\n \n\t\r\nLast",
            0,
            6,
            true,
            " \nFirst\r\n\t\r\nLast",
            2,
        ),
    ] {
        let (mut cx, window) = open_formatted(source);
        let old = Selection::caret(0);
        drag_row(&mut cx, window, from, to, after, false);
        let new = Selection::caret(moved);
        check(&mut cx, window, expected, new);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, old);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, expected, new);
    }
}

fn drag_row(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    from: usize,
    to: usize,
    after: bool,
    cancel: bool,
) {
    draw(cx, window);
    let (start, end) = window
        .update(cx, |editor, window, _| {
            use folio_format::commands::Target;

            let view = editor.viewport.as_ref().unwrap();
            let row = |offset| {
                view.rows
                    .iter()
                    .find(|row| row.drag_start() == offset)
                    .unwrap()
            };
            let source = row(from);
            let start = gutter_point(view, source);
            let unit = editor.row_drag_unit(source).unwrap();
            let (_, _, height) = view
                .layout
                .drag_rows(&editor.document.buffer, &unit, window);
            let y = if let Some((target, boundary)) = editor.row_boundary(row(to), after) {
                let final_empty = target == Target::After(boundary)
                    && boundary == editor.snapshot().len()
                    && editor.document.buffer.max_point().column == 0;
                let wanted = if boundary == unit.end && !final_empty {
                    unit.start
                } else {
                    boundary
                };
                editor
                    .collapsed_slots(view, &unit, height, window)
                    .into_iter()
                    .find(|slot| slot.boundary == wanted && (!final_empty || slot.target == target))
                    .unwrap()
                    .y
                    + height / 2.
            } else {
                view.drag_row_bounds(row(to)).start + px(1.)
            };
            (start, point(view.layout.text_left + px(25.), y))
        })
        .unwrap();
    drag_mouse_down(cx, window, start);
    drag_mouse_move(cx, window, end);
    if cancel {
        key(cx, window, "escape");
    }
    drag_mouse_up(cx, window, end);
}

#[test]
fn a_moved_table_row_keeps_the_caret_in_the_table() {
    let source = "|= H |= I |\n| a | b |\n| c | d |\n";
    let (mut cx, window) = open_formatted(source);
    let row = |text: &str| source.find(text).unwrap();
    drag_row(&mut cx, window, row("| a"), row("| c"), true, false);
    let moved = "|= H |= I |\n| c | d |\n| a | b |\n";
    window
        .update(&mut cx, |editor, _, _| {
            assert_eq!(editor.bytes(), moved.as_bytes());
            let caret = Selection::caret(moved.find("a |").unwrap());
            assert_eq!(editor.selections(), [caret]);
            assert!(editor.table_context().is_some());
        })
        .unwrap();
}

#[test]
fn row_handle_moves_individual_body_and_group_leads_in_one_transaction() {
    for (source, from, to, result, moved) in [
        (
            "First.\n\nSecond.\n\nThird.\n",
            "First.",
            "Third.",
            // The separator between Third and First is the blank row that
            // followed First, so no double gap stays behind.
            "Second.\n\nThird.\n\nFirst.\n",
            "First.",
        ),
        (
            "First line.\nNext line.\n\nSecond.\n",
            "First line.",
            "Second.",
            "Next line.\n\nSecond.\nFirst line.\n",
            "First line.",
        ),
        (
            "#. First.\n   #. Child.\n#. Second.\n",
            "#. First.",
            "#. Second.",
            "   #. Child.\n#. Second.\n#. First.\n",
            "#. First.",
        ),
        (
            "# First\n\nBody A.\n\n# Second\n\nBody B.\n",
            "# First",
            "# Second",
            "\nBody A.\n\n# Second\n# First\n\nBody B.\n",
            "# First",
        ),
    ] {
        let (mut cx, window) = open_formatted(source);
        let old = Selection { anchor: 2, head: 3 };
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![old], window, cx)
            })
            .unwrap();
        drag_row(
            &mut cx,
            window,
            source.find(from).unwrap(),
            source.find(to).unwrap(),
            true,
            false,
        );
        let new = Selection::caret(result.find(moved).unwrap());
        check(&mut cx, window, result, new);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, old);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, result, new);
    }
}

#[test]
fn a_dragged_paragraph_never_joins_the_prose_where_it_lands() {
    let source = "# Title\n\n**Date:** 1 May\\\n**Buyer:** Juniper\n\nThis agreement.\n\nEnd.\n";
    let moved = source.find("This").unwrap();
    let date = source.find("**Date").unwrap();
    let buyer = source.find("**Buyer").unwrap();
    for rich in [false, true] {
        let expected = if rich {
            "# Title\n\nThis agreement.\n\n**Date:** 1 May\\\n**Buyer:** Juniper\n\nEnd.\n"
        } else {
            "# Title\n\nThis agreement.\n**Date:** 1 May\\\n**Buyer:** Juniper\n\n\nEnd.\n"
        };
        let (mut cx, window) = if rich {
            open_formatted(source)
        } else {
            open(source.as_bytes(), 500., 200., false)
        };
        let old = Selection::caret(0);
        drag_row(&mut cx, window, moved, date, false, false);
        let new = Selection {
            anchor: date,
            head: if rich {
                date
            } else {
                date + "This agreement.\n".len()
            },
        };
        check(&mut cx, window, expected, new);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, old);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, expected, new);

        // This slot preserves a Rich Text paragraph's surrounding blank.
        // Plain Text moves it across the blank.
        let (mut cx, window) = if rich {
            open_formatted(source)
        } else {
            open(source.as_bytes(), 500., 200., false)
        };
        drag_row(&mut cx, window, moved, buyer, true, false);
        if rich {
            check(&mut cx, window, source, old);
        } else {
            let expected =
                "# Title\n\n**Date:** 1 May\\\n**Buyer:** Juniper\nThis agreement.\n\n\nEnd.\n";
            let after = Selection {
                anchor: moved - 1,
                head: moved - 1 + "This agreement.\n".len(),
            };
            check(&mut cx, window, expected, after);
            action(&mut cx, window, command::Undo);
            check(&mut cx, window, source, old);
            action(&mut cx, window, command::Redo);
            check(&mut cx, window, expected, after);
        }
    }

    // Source rows move independently inside a run of consecutive paragraphs.
    let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
    drag_row(&mut cx, window, buyer, date, false, false);
    check(
        &mut cx,
        window,
        "# Title\n\n**Buyer:** Juniper\n**Date:** 1 May\\\n\nThis agreement.\n\nEnd.\n",
        Selection {
            anchor: date,
            head: date + "**Buyer:** Juniper\n".len(),
        },
    );
}

#[test]
fn plain_row_handle_moves_only_the_hovered_line_with_its_line_ending() {
    for (source, result) in [
        (
            "alpha\nbravo\ncharlie\ndelta\n",
            "alpha\ncharlie\ndelta\nbravo\n",
        ),
        (
            "alpha\r\nbravo\r\ncharlie\r\ndelta\r\n",
            "alpha\r\ncharlie\r\ndelta\r\nbravo\r\n",
        ),
        (
            "alpha\r\nbravo\ncharlie\r\ndelta\n",
            "alpha\r\ncharlie\r\ndelta\nbravo\n",
        ),
    ] {
        let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
        let old = Selection {
            anchor: 7,
            head: 17,
        };
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![old], window, cx)
            })
            .unwrap();
        drag_row(&mut cx, window, 6, 20, true, false);
        let new = Selection {
            anchor: 20,
            head: 26,
        };
        check(&mut cx, window, result, new);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, old);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, result, new);
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(24))]
    #[test]
    fn gutter_drag_permutates_original_mixed_ending_rows(
        rows in proptest::collection::vec(("[a-zéü]{2,9}", proptest::bool::ANY), 4..8),
        from in proptest::prelude::any::<usize>(),
        to in proptest::prelude::any::<usize>(),
    ) {
        let rows: Vec<_> = rows.into_iter().enumerate().map(|(index, (body, crlf))| {
            format!("Row {index} {body}{}", if crlf { "\r\n" } else { "\n" })
        }).collect();
        let from = from % (rows.len() - 2) + 1;
        let to = to % (rows.len() - 2) + 1;
        proptest::prop_assume!(from != to);
        let normalized_len = |row: &str| row.len() - usize::from(row.ends_with("\r\n"));
        let start = |rows: &[String], index| rows[..index].iter().map(|row| normalized_len(row)).sum();
        let source = format!("\u{feff}{}", rows.concat());
        let (mut cx, window) = open(source.as_bytes(), 620., 450., false);
        let before = Selection { anchor: 3, head: 1 };
        clipboard_select(&mut cx, window, &[before]);
        let from_offset = start(&rows, from);
        let to_offset = start(&rows, to);
        drag_row(&mut cx, window, from_offset, to_offset, to > from, false);
        let mut reordered = rows;
        let moved = reordered.remove(from);
        let moved_len = normalized_len(&moved);
        reordered.insert(to, moved);
        let expected = format!("\u{feff}{}", reordered.concat());
        let at = start(&reordered, to);
        let after = Selection { anchor: at, head: at + moved_len };
        clipboard_assert_edit(&mut cx, window, &source, &[before], &expected, &[after]);
    }

    #[test]
    fn formatted_replacement_keeps_unselected_bytes_and_directed_history(
        body in "[a-zéü]{2,16}",
        replacement in "[甲éx]{1,6}",
        a in proptest::prelude::any::<usize>(),
        b in proptest::prelude::any::<usize>(),
    ) {
        const PREFIX: &str = "\u{feff}Before\r\n\t**start";
        const SUFFIX: &str = "end** and _literal_\nAfter\u{a0}אב";
        let source = format!("{PREFIX}{body}{SUFFIX}");
        let first = crate::normalized_source(PREFIX.as_bytes()).unwrap().len();
        let boundaries: Vec<_> = body.char_indices().map(|(at, _)| at)
            .chain(std::iter::once(body.len())).collect();
        let [a, b] = [a, b].map(|i| boundaries[i % boundaries.len()]);
        let before = Selection { anchor: first + a, head: first + b };
        let mut expected = source.clone();
        expected.replace_range(PREFIX.len() + a.min(b)..PREFIX.len() + a.max(b), &replacement);
        proptest::prop_assume!(expected != source);
        let after = Selection::caret(first + a.min(b) + replacement.len());
        let (mut cx, window) = open_formatted(&source);
        clipboard_select(&mut cx, window, &[before]);
        window.update(&mut cx, |editor, window, cx| {
            editor.replace_text_in_range(None, &replacement, window, cx);
        }).unwrap();
        clipboard_assert_edit(&mut cx, window, &source, &[before], &expected, &[after]);
    }
}

#[test]
fn row_drop_uses_block_boundaries_and_ignores_noops_and_escape() {
    let source = "First.\n\nSecond.\n";
    for rich in [false, true] {
        let (mut cx, window) = if rich {
            open_formatted(source)
        } else {
            open(source.as_bytes(), 500., 200., false)
        };
        let first = source.find("First.").unwrap();
        let second = source.find("Second.").unwrap();
        let old = Selection::caret(0);
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                let row = view
                    .rows
                    .iter()
                    .find(|row| row.drag_start() == second)
                    .unwrap();
                assert_eq!(
                    editor.row_boundary(row, false),
                    Some((folio_format::commands::Target::Before(second), second))
                );
                assert_eq!(
                    editor.row_boundary(row, true),
                    Some((folio_format::commands::Target::After(second), source.len()))
                );
            })
            .unwrap();
        drag_row(&mut cx, window, second, second, true, false);
        drag_row(&mut cx, window, second, first, false, true);
        check(&mut cx, window, source, old);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, old);
    }
}

#[test]
fn rich_row_drag_renumbers_wrapped_clauses_only_on_drop() {
    let wrapped = "The parties agree to deliver the records at the address above. ".repeat(3);
    let source =
        format!("#. Previous.\n#. {wrapped}\n   #. Child.\n#. Second.\n#. Third.\n#. Fourth.\n");
    let expected =
        format!("#. Previous.\n   #. Child.\n#. Second.\n#. Third.\n#. {wrapped}\n#. Fourth.\n");
    let (mut cx, window) = open_formatted(&source);
    let before = Selection { anchor: 4, head: 8 };
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![before], window, cx);
        })
        .unwrap();
    let edit_count = Rc::new(RefCell::new(0));
    let entity = window.update(&mut cx, |_, _, cx| cx.entity()).unwrap();
    let _subscription = cx.update(|cx| {
        let edit_count = edit_count.clone();
        cx.subscribe(&entity, move |_, event, _| {
            if matches!(event, EditorEvent::Edited { .. }) {
                *edit_count.borrow_mut() += 1;
            }
        })
    });
    let third = source.find("#. Third.").unwrap();
    let from = source.find("#. The parties").unwrap();
    drag_row(&mut cx, window, from, third, true, true);
    check(&mut cx, window, &source, before);
    assert_eq!(*edit_count.borrow(), 0);
    drag_row(&mut cx, window, from, third, true, false);

    let after = Selection::caret(expected.find("#. The parties").unwrap());
    check(&mut cx, window, &expected, after);
    assert_eq!(*edit_count.borrow(), 1);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            assert!(view.rows[0].shaped.text().starts_with("1.  Previous."));
            assert!(view.rows[1].shaped.text().starts_with("1.1  Child."));
            assert!(view.rows[2].shaped.text().starts_with("2.  Second."));
            assert!(view.rows[3].shaped.text().starts_with("3.  Third."));
            assert!(view.rows[4].shaped.text().starts_with("4.  The parties"));
            assert_eq!(view.rows[4].drag_start(), view.rows[5].drag_start());
        })
        .unwrap();
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, &source, before);
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, &expected, after);
}

#[test]
fn rich_row_drag_reindents_at_the_new_depth_on_drop() {
    let source = "#. Parent\n   #. Existing child\n#. Move\n";
    let expected = "#. Parent\n   #. Move\n   #. Existing child\n";
    let (mut cx, window) = open_formatted(source);
    drag_row(
        &mut cx,
        window,
        source.find("#. Move").unwrap(),
        source.find("   #. Existing child").unwrap(),
        false,
        false,
    );
    let after = Selection::caret(expected.find("#. Move").unwrap());
    check(&mut cx, window, expected, after);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            assert!(view.rows[1].shaped.text().starts_with("1.1  Move"));
            assert!(view.rows[1].left > view.rows[0].left);
        })
        .unwrap();
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, expected, after);
}

#[test]
fn occurrence_highlights_use_visible_glyphs_in_both_editing_views() {
    let source = "café **café** ca**fé** cafés CAFÉ\n\ncafé\n";
    for mode in [None, Some(false), Some(true)] {
        let (mut cx, window) = open(source.as_bytes(), 500., 43., false);
        window
            .update(&mut cx, |editor, _, cx| {
                editor.set_formatted(mode.map(formatted_options), cx);
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, window, _| {
                let viewport = editor.viewport.as_ref().unwrap();
                let word = viewport
                    .occurrence_word(
                        &editor.document.buffer,
                        Selection::caret(2),
                        layout::Caret {
                            offset: 2,
                            affinity: crate::Affinity::After,
                        },
                        window,
                    )
                    .unwrap();
                assert_eq!(word.text, "café");
                assert_eq!(
                    viewport.occurrence_highlights(&word).len(),
                    if mode == Some(true) {
                        3
                    } else if mode.is_some() {
                        2
                    } else {
                        1
                    }
                );
            })
            .unwrap();
    }
}

#[test]
fn occurrence_highlights_require_a_selected_word() {
    use std::time::Duration;

    let (mut cx, window) = open(b"repeat repeat", 500., 200., false);
    let color = gpui_kit::Hsla::from(gpui_kit::rgb(0x20bb6c));
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_occurrence_highlight(Some(color), cx);
        })
        .unwrap();
    for (selection, expected) in [
        (Selection::caret(2), false),
        (Selection { anchor: 0, head: 6 }, true),
        (Selection::caret(2), false),
    ] {
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![selection], window, cx);
            })
            .unwrap();
        draw(&mut cx, window);
        cx.advance_clock(Duration::from_millis(100));
        draw(&mut cx, window);
        window
            .update(&mut cx, |_, window, _| {
                let highlighted = window
                    .painted_quads()
                    .iter()
                    .any(|quad| quad.background == color.into());
                assert_eq!(highlighted, expected, "{selection:?}");
            })
            .unwrap();
    }
}

#[test]
fn a_defined_term_shows_its_definition_until_the_text_changes() {
    use crate::Affinity::After;

    let source = "The Sale **Shares** pass.\n";
    let (mut cx, window) = open_formatted(source);
    let start = source.find("Sale").unwrap();
    let range = start..source.find("** pass").unwrap();
    let hint = crate::TermHint {
        range: range.clone(),
        tooltip: "clause 1.1\nmeans all shares".into(),
    };
    window
        .update(&mut cx, |editor, _, cx| editor.set_terms(vec![hint], cx))
        .unwrap();
    draw(&mut cx, window);
    let at = |cx: &mut HeadlessAppContext, offset| {
        window
            .update(cx, |editor, _, _| {
                let caret = layout::Caret {
                    offset,
                    affinity: After,
                };
                let view = editor.viewport.as_ref().unwrap();
                view.caret_bounds(caret).unwrap().center() + point(px(3.), px(0.))
            })
            .unwrap()
    };
    let (inside, outside) = (at(&mut cx, start + 1), at(&mut cx, 0));
    hover(&mut cx, window, inside);
    window
        .update(&mut cx, |editor, window, cx| {
            assert_eq!(editor.inline_hover, Some(range.clone()));
            assert_eq!(
                editor.inline_tooltip(range.clone()).as_deref(),
                Some("clause 1.1\nmeans all shares")
            );
            let view = editor.viewport.clone().unwrap();
            assert_eq!(editor.hover_at(&view, outside), None);
            editor.replace_source_range(0..3, "All", window, cx);
            assert_eq!(editor.term_at(start), None);
        })
        .unwrap();
}

#[test]
fn missing_reference_pills_have_hover_targets() {
    let source = "See [](#due) and [the **date**](#due).";
    let (mut cx, window) = open_formatted(source);
    window
        .update(&mut cx, |editor, _, _| {
            let viewport = editor.viewport.as_ref().unwrap();
            let pills: Vec<_> = (0..viewport.rows.len())
                .flat_map(|index| viewport.style_backgrounds(index))
                .map(|(bounds, _)| {
                    let range = viewport.inline_tooltip_at(bounds.center()).unwrap();
                    &source[range]
                })
                .collect();
            assert_eq!(pills.len(), 2);
            assert_eq!(pills[0], "[](#due)");
            assert!(matches!(pills[1], "the " | "date"));
        })
        .unwrap();
}

#[test]
fn filled_field_value_has_a_hover_target_without_a_background() {
    let source = "{{first_party_name}} and {{buyer}}.\n";
    let (mut cx, window) = open_formatted(source);
    set_fields(&mut cx, window, r#"{"first_party_name": "Acme Limited"}"#);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let start = source.find("{{first_party_name}}").unwrap();
            let end = start + "{{first_party_name}}".len();
            let index = view
                .rows
                .iter()
                .position(|row| row.drag_start() == start)
                .unwrap();
            let [(field, rect)] = view
                .filled_field_bounds(index)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            assert_eq!(field, start);
            assert!(
                view.style_backgrounds(index)
                    .iter()
                    .all(|(item, _)| !item.intersects(&rect))
            );
            assert_eq!(view.style_backgrounds(index).len(), 1);
            let hit = rect.origin + point(px(4.), px(4.));
            assert_eq!(view.inline_tooltip_at(hit), Some(start..end));
            assert_eq!(view.fields_target(hit, true), Some(start));
            assert_eq!(
                crate::field_label("first_party_name").as_ref(),
                "First party name"
            );
        })
        .unwrap();
}

#[test]
fn filled_field_moves_to_the_next_row_when_it_fits_there() {
    let source = "The parties agree to pay {{buyer}}.\n";
    let (mut cx, window) = open(source.as_bytes(), 290., 200., false);
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_formatted(Some(formatted_options(false)), cx);
        })
        .unwrap();
    set_fields(&mut cx, window, r#"{"buyer": "Harbor Analytics Ltd."}"#);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let field = view
                .rows
                .iter()
                .enumerate()
                .flat_map(|(index, _)| view.filled_field_bounds(index))
                .next()
                .unwrap()
                .1;
            let paragraph = view
                .rows
                .iter()
                .find(|row| row.drag_start() == source.find("The parties").unwrap())
                .unwrap();
            assert!(field.top() > paragraph.text_y());
            assert!(field.right() < view.layout.bounds.right());
            let next = view
                .rows
                .iter()
                .find(|row| row.text_y() == field.top())
                .unwrap();
            assert_eq!(
                next.range().end,
                source.len(),
                "punctuation belongs on the same row"
            );
        })
        .unwrap();
}

#[test]
fn scrollbar_seeks_to_both_edges_without_changing_selection() {
    let source = "A line with sufficient text to wrap across the viewport.\n\n".repeat(12);
    for rich in [false, true] {
        let (mut cx, window) = open(source.as_bytes(), 240., 142., false);
        window
            .update(&mut cx, |editor, _, cx| {
                editor.set_formatted(rich.then(|| formatted_options(false)), cx);
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let handle = editor.scrollbar.handle();
                let metrics = handle.metrics.get();
                assert_eq!(metrics.offset, px(0.));
                assert!(metrics.height > metrics.bounds.size.height);
                handle
                    .requested
                    .set(Some(metrics.height - metrics.bounds.size.height));
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let handle = editor.scrollbar.handle();
                let metrics = handle.metrics.get();
                let viewport = editor.viewport.as_ref().unwrap();
                assert_eq!(viewport.bottom(), viewport.layout.bounds.bottom());
                assert_eq!(metrics.offset, metrics.height - metrics.bounds.size.height);
                handle.requested.set(Some(px(0.)));
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                assert_eq!(editor.scrollbar.handle().metrics.get().offset, px(0.));
            })
            .unwrap();
        check(&mut cx, window, &source, Selection::caret(0));
    }
}

#[test]
fn rich_text_toggles_entire_clause_styles_and_preserves_field_tokens() {
    use folio_format::commands::{InlineStyle, ToggleState, inline_state, toggle_inline};

    let source = "1. The parties **agree** to pay {{buyer}} at the address above. Section 4917.\n";
    let originally_selected = Selection {
        anchor: 0,
        head: source.len() - 1,
    };
    for (style, delimiter) in [
        (InlineStyle::Bold, "**"),
        (InlineStyle::Italic, "*"),
        (InlineStyle::Underline, "__"),
        (InlineStyle::Strike, "~~"),
        (InlineStyle::Highlight, "=="),
    ] {
        let (mut cx, window) = open_formatted(source);
        let body = if style == InlineStyle::Bold {
            source[3..].trim_end().replace("**", "")
        } else {
            source[3..].trim_end().to_owned()
        };
        let styled = format!("1. {delimiter}{body}{delimiter}\n");
        let applied = Selection {
            anchor: 0,
            head: styled.len() - 1 - delimiter.len(),
        };
        let unstyled = format!("1. {body}\n");
        let removed = Selection {
            anchor: 0,
            head: unstyled.len() - 1,
        };
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![originally_selected], window, cx);
            })
            .unwrap();
        let toggle = |cx: &mut HeadlessAppContext| {
            window
                .update(cx, |editor, window, cx| {
                    let selections = editor.formatting_selections();
                    let change = toggle_inline(
                        &editor.projection.as_ref().unwrap().borrow().syntax,
                        &selections,
                        style,
                    );
                    editor.apply_format_change(change, window, cx);
                })
                .unwrap();
        };
        toggle(&mut cx);
        check(&mut cx, window, &styled, applied);
        let assert_field = |cx: &mut HeadlessAppContext, expected_style| {
            window
                .update(cx, |editor, _, _| {
                    let projection = editor.projection.as_ref().unwrap().borrow();
                    let state = inline_state(&projection.syntax, &editor.formatting_selections());
                    assert_eq!(
                        match style {
                            InlineStyle::Bold => state.bold,
                            InlineStyle::Italic => state.italic,
                            InlineStyle::Underline => state.underline,
                            InlineStyle::Strike => state.strike,
                            InlineStyle::Highlight => state.highlight,
                            InlineStyle::Superscript
                            | InlineStyle::Subscript
                            | InlineStyle::Code => unreachable!(),
                        },
                        expected_style,
                        "{style:?}"
                    );
                    let blocks = projection.blocks(0, false);
                    let block = &blocks[0];
                    let field = block
                        .segments
                        .iter()
                        .find(|segment| {
                            segment.treatment == crate::projection::Treatment::UnfilledField
                        })
                        .unwrap();
                    assert!(field.atomic);
                    assert_eq!(&block.text[field.display.clone()], "[buyer]");
                    assert_eq!(
                        &projection.syntax.source()[field.source.clone()],
                        "{{buyer}}"
                    );
                })
                .unwrap()
        };
        assert_field(&mut cx, ToggleState::On);
        toggle(&mut cx);
        assert_eq!(
            window
                .update(&mut cx, |editor, _, _| editor.bytes())
                .unwrap(),
            unstyled.as_bytes(),
            "{style:?} stayed applied"
        );
        check(&mut cx, window, &unstyled, removed);
        assert_field(&mut cx, ToggleState::Off);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, &styled, applied);
        assert_field(&mut cx, ToggleState::On);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, originally_selected);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, &styled, applied);
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, &unstyled, removed);
    }
}

#[test]
fn hand_drag_uses_the_same_collapsed_slots_when_a_tall_item_slides() {
    use std::time::Duration;

    let source = "Move.\n\n![Diagram](assets/figure.png) {width=60%}\n\nLast.";
    let (mut cx, window) = open_picture(source, 360., 550.);
    let (start, height, before_figure, after_figure) = window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let first = &view.rows[0];
            let first_extent = view.drag_row_bounds(first);
            let height = first_extent.end - first_extent.start;
            let figure = view.rows.iter().find(|row| row.figure().is_some()).unwrap();
            let extent = view.drag_row_bounds(figure);
            let first_y = extent.start - height;
            let last_y = extent.end - height;
            assert!(last_y - first_y > height * 3.);
            (gutter_point(view, first), height, first_y, last_y)
        })
        .unwrap();
    drag_mouse_down(&mut cx, window, start);
    let mut y = before_figure + height / 2.;
    let end = after_figure + height / 2.;
    let before = source.find("![Diagram]").unwrap();
    let after = source.find("\n\nLast.").unwrap() + 1;
    while y <= end {
        drag_mouse_move(&mut cx, window, point(start.x, y));
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let point = y - height / 2.;
                let expected = if point <= (before_figure + after_figure) / 2. {
                    before
                } else {
                    after
                };
                assert_eq!(
                    editor
                        .row_drag
                        .as_ref()
                        .unwrap()
                        .landing
                        .as_ref()
                        .unwrap()
                        .boundary,
                    expected
                );
            })
            .unwrap();
        cx.advance_clock(Duration::from_millis(16));
        y += px(3.);
    }
    key(&mut cx, window, "escape");
    check(&mut cx, window, source, Selection::caret(0));
}

#[test]
fn caret_beside_a_picture_stands_at_its_edge_as_tall_as_the_picture() {
    let source = "![Diagram](assets/figure.png) {width=20%}\n\nText";
    let (mut cx, window) = open_picture(source, 520., 400.);
    let image = picture_bounds(&mut cx, window);
    let end = source.find('\n').unwrap();
    for (offset, x) in [(0, image.left() - px(3.)), (end, image.right() + px(2.))] {
        let caret = window
            .update(&mut cx, |editor, _, _| {
                editor
                    .viewport
                    .as_ref()
                    .unwrap()
                    .caret_bounds(crate::Caret {
                        offset,
                        affinity: Default::default(),
                    })
            })
            .unwrap()
            .unwrap();
        assert_eq!(caret.left(), x);
        assert_eq!(caret.top(), image.top());
        assert_eq!(caret.size.height, image.size.height);
    }
}

#[test]
fn a_picture_without_caption_has_no_empty_line_under_it() {
    let source = "![Logo](assets/figure.png) {width=20%}\nText";
    let (mut cx, window) = open_picture(source, 520., 400.);
    let image = picture_bounds(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let figure = &view.rows[0];
            let next = &view.rows[1];
            assert_eq!(view.drag_row_bounds(figure).start, image.top());
            assert_eq!(view.drag_row_bounds(figure).end, image.bottom());
            assert_eq!(view.drag_row_bounds(next).start, image.bottom());
        })
        .unwrap();
}

#[test]
fn a_picture_with_a_caption_or_label_keeps_its_text_row() {
    for (figure, text) in [
        ("![Logo](assets/figure.png) {width=20% #logo}", "#logo"),
        (
            "![Logo](assets/figure.png \"Exhibit\") {width=20%}",
            "Exhibit",
        ),
    ] {
        let source = format!("{figure}\nText");
        let (mut cx, window) = open_picture(&source, 520., 400.);
        let image = picture_bounds(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                let row = &view.rows[0];
                assert_eq!(row.shaped.text().trim(), text);
                assert_eq!(row.text_y(), image.bottom() + px(6.));
                assert!(row.height > px(0.));
                assert_eq!(
                    view.drag_row_bounds(&view.rows[1]).start,
                    row.text_y() + row.height + px(4.)
                );
            })
            .unwrap();
    }
}

/// Walk the pointer in 3 px increments through every reachable drop slot
/// with unfolded lines and folded headings, including container boundaries.
#[test]
fn owner_probe_every_drop_keeps_blocks_text_and_rows() {
    use std::{collections::BTreeSet, time::Duration};

    const PROSE: &str =
        "# Title\n\n**Date:** 1 May\\\n**Buyer:** Juniper\n\nThis agreement is made.\n\nEnd.\n";
    const CONTAINERS: &str = "# Before\nPrelude\n# Move\nMoving prose\n# After\n|= Header |\n| Cell |\n\x60\x60\x60\ncode\n\x60\x60\x60\n[^note]: Note\n  Continuation\nEnd.\n";
    let blocks = |text: &str| {
        let doc = folio_format::parse(text);
        assert_eq!(
            doc.blocks().map(|block| block.text()).collect::<String>(),
            text
        );
        for node in doc
            .blocks()
            .flat_map(|root| std::iter::once(root).chain(root.descendants()))
        {
            if matches!(
                node.kind(),
                folio_format::Kind::Paragraph
                    | folio_format::Kind::Heading(_)
                    | folio_format::Kind::Figure
            ) {
                assert_eq!(
                    node.text().lines().count(),
                    1,
                    "joined source lines in {node:?}"
                );
            }
        }
        let mut blocks: Vec<_> = doc
            .blocks()
            .filter(|block| block.kind() != folio_format::Kind::Blank)
            .map(|block| {
                (
                    block.kind(),
                    block.text().trim_end_matches(['\r', '\n']).to_owned(),
                )
            })
            .collect();
        blocks.sort_unstable_by(|a, b| a.1.cmp(&b.1));
        blocks
    };
    let lines = |text: &str| {
        let mut lines: Vec<_> = text
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        lines.sort_unstable();
        lines
    };

    for rich in [false, true] {
        for (source, marker, folded) in [
            (PROSE, "This", false),
            (CONTAINERS, "# Move", false),
            (CONTAINERS, "# Move", true),
        ] {
            let from = source.find(marker).unwrap();
            let open = || {
                let (mut cx, window) = open_drag_page(source, rich, 500.);
                if folded {
                    fold_at(&mut cx, window, from);
                }
                (cx, window)
            };
            let (mut cx, window) = open();
            let (start, top, bottom, unit) = window
                .update(&mut cx, |editor, _, _| {
                    let view = editor.viewport.as_ref().unwrap();
                    let row = view
                        .rows
                        .iter()
                        .find(|row| row.drag_start() == from)
                        .unwrap();
                    let first = view.drag_row_bounds(&view.rows[0]).start;
                    let last = view.drag_row_bounds(view.rows.last().unwrap()).end;
                    (
                        gutter_point(view, row),
                        first,
                        last,
                        editor.row_drag_unit(row).unwrap(),
                    )
                })
                .unwrap();
            let mut target = top;
            let mut outcomes = BTreeSet::new();
            while target <= bottom {
                let (mut cx, window) = open();
                drag_mouse_down(&mut cx, window, start);
                let mut y = start.y;
                let mut previous: Option<usize> = None;
                let mut landing = None;
                while y != target {
                    y += (target - y).clamp(px(-3.), px(3.));
                    drag_mouse_move(&mut cx, window, point(start.x, y));
                    draw(&mut cx, window);
                    landing = window
                        .update(&mut cx, |editor, _, _| {
                            assert_eq!(editor.bytes(), source.as_bytes(), "edited mid-drag");
                            editor.row_drag.as_ref().and_then(|drag| drag.landing)
                        })
                        .unwrap();
                    let boundary = landing.map(|landing| landing.boundary);
                    if let (Some(old), Some(new)) = (previous, boundary) {
                        if target < start.y {
                            assert!(
                                new <= old,
                                "rich={rich} folded={folded} y={y:?}: {old} -> {new}"
                            );
                        } else {
                            assert!(
                                new >= old,
                                "rich={rich} folded={folded} y={y:?}: {old} -> {new}"
                            );
                        }
                    }
                    previous = boundary.or(previous);
                    cx.advance_clock(Duration::from_millis(16));
                }
                drag_mouse_up(&mut cx, window, point(start.x, target));
                let after = window
                    .update(&mut cx, |editor, _, _| {
                        String::from_utf8(editor.bytes().to_vec()).unwrap()
                    })
                    .unwrap();
                assert_eq!(
                    lines(&after),
                    lines(source),
                    "rich={rich} folded={folded}: {after:?}"
                );
                assert_eq!(
                    after.split('\n').count(),
                    source.split('\n').count(),
                    "rich={rich} folded={folded}: rows changed {after:?}"
                );
                if rich || folded || source == PROSE {
                    assert_eq!(
                        blocks(&after),
                        blocks(source),
                        "rich={rich} folded={folded}: {after:?}"
                    );
                } else {
                    // Plain Text may deliberately insert a line into a container.
                    // Check the full literal permutation and the corresponding parse.
                    let mut expected: Vec<_> = source.split('\n').collect();
                    if let Some(slot) = landing {
                        let [from, to] = [unit.start, slot.boundary]
                            .map(|at| source[..at].bytes().filter(|&b| b == b'\n').count());
                        let after_empty =
                            slot.target == folio_format::commands::Target::After(source.len());
                        let line = expected.remove(from);
                        let index = to + usize::from(after_empty) - usize::from(to > from);
                        expected.insert(index, line);
                    }
                    let expected = expected.join("\n");
                    assert_eq!(after, expected);
                    blocks(&after);
                }
                if after != source {
                    action(&mut cx, window, command::Undo);
                    check(&mut cx, window, source, Selection::caret(0));
                }
                outcomes.insert(after);
                target += px(3.);
            }
            assert!(
                outcomes.len() >= 3,
                "rich={rich} folded={folded}: {outcomes:#?}"
            );
        }
    }
    // The Rich Text handle belongs to the physical row even when a cell wraps.
    let header = "|= Seller |= Value {align=right} |\n";
    let first = format!("| {}| 1 |\n", "Long seller name ".repeat(12));
    let second = "| Second | 2 |\n";
    let table = [header, &first, second].concat();
    let source = [&table, "Tail\n"].concat();
    let (mut cx, window) = open_drag_page(&source, true, 600.);
    let first_at = header.len();
    let second_at = first_at + first.len();
    step_drag(
        &mut cx,
        window,
        &source,
        first_at..second_at,
        second_at,
        true,
        false,
    );
    let swapped = [header, second, &first, "Tail\n"].concat();
    let moved_row = Selection::caret(first_at + second.len() + "| ".len());
    check(&mut cx, window, &swapped, moved_row);
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, &source, Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, &swapped, moved_row);
    action(&mut cx, window, command::Undo);
    draw(&mut cx, window);
    step_drag(
        &mut cx,
        window,
        &source,
        0..table.len(),
        table.len(),
        true,
        false,
    );
    let moved_table = ["Tail\n", &table].concat();
    check(
        &mut cx,
        window,
        &moved_table,
        Selection::caret(5 + "|= ".len()),
    );
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, &source, Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(
        &mut cx,
        window,
        &moved_table,
        Selection::caret(5 + "|= ".len()),
    );
}

#[test]
fn agreement_line_five_hovers_selects_and_drags_independently() {
    use std::time::Duration;

    let source = concat!(
        "# Share Purchase Agreement\n\nParties\n\n",
        "**Agreement date:** {{agreement_date}}\n",
        "**Company:** {{company_name}}\n",
        "**Buyer:** {{buyer_name}}\n\n",
        "This agreement.\n",
    );
    let (mut cx, window) = open_drag_page(source, true, 480.);
    let start = source.find("**Agreement date:**").unwrap();
    let end = source.find("**Company:**").unwrap();
    let buyer = source.find("**Buyer:**").unwrap();
    let (gutter, text, destination, bounds) = window
        .update(&mut cx, |editor, window, _| {
            let view = editor.viewport.as_ref().unwrap();
            let from = view
                .rows
                .iter()
                .find(|row| row.drag_start() == start)
                .unwrap();
            let to = view
                .rows
                .iter()
                .find(|row| row.drag_start() == buyer)
                .unwrap();
            assert_eq!(from.source_row(), 4);
            let gutter = gutter_point(view, from);
            let text = point(view.layout.text_left + px(25.), gutter.y);
            let bounds = view.drag_row_bounds(from);
            let unit = editor.row_drag_unit(from).unwrap();
            assert_eq!(unit, start..end);
            let (_, _, height) = view
                .layout
                .drag_rows(&editor.document.buffer, &unit, window);
            let (_, boundary) = editor.row_boundary(to, true).unwrap();
            let slot = editor
                .collapsed_slots(view, &unit, height, window)
                .into_iter()
                .find(|slot| slot.boundary == boundary)
                .unwrap();
            (gutter, text, point(gutter.x, slot.y + height / 2.), bounds)
        })
        .unwrap();

    hover(&mut cx, window, gutter);
    window
        .update(&mut cx, |editor, window, _| {
            let view = editor.viewport.as_ref().unwrap();
            assert_eq!(editor.hovered_drag_unit(view, text), Some(start..end));
            let tint = gpui_kit::Background::from(
                shell::palette::Palette::new(false, Default::default()).selection,
            );
            let quads = window.painted_quads();
            let mut quads = quads
                .iter()
                .filter(|quad| quad.background == tint)
                .peekable();
            assert!(quads.peek().is_some());
            let bounds = Bounds::new(
                point(px(0.), bounds.start),
                size(px(1.), bounds.end - bounds.start),
            )
            .scale(window.scale_factor());
            assert!(quads.all(|quad| {
                quad.bounds.top() == bounds.top().round()
                    && quad.bounds.bottom() == bounds.bottom().round()
            }));
        })
        .unwrap();

    drag_mouse_down(&mut cx, window, gutter);
    drag_mouse_up(&mut cx, window, gutter);
    let selected = Selection {
        anchor: start,
        head: end,
    };
    check(&mut cx, window, source, selected);
    draw(&mut cx, window);

    drag_mouse_down(&mut cx, window, gutter);
    let mut position = gutter;
    while position != destination {
        position.y += (destination.y - position.y).clamp(px(-3.), px(3.));
        drag_mouse_move(&mut cx, window, position);
        draw(&mut cx, window);
        check(&mut cx, window, source, selected);
        cx.advance_clock(Duration::from_millis(16));
    }
    window
        .update(&mut cx, |editor, _, _| {
            let drag = editor.row_drag.as_ref().unwrap();
            assert!(drag.dragging);
            assert_eq!(drag.unit, start..end);
        })
        .unwrap();
    drag_mouse_up(&mut cx, window, destination);
    let moved = concat!(
        "# Share Purchase Agreement\n\nParties\n\n",
        "**Company:** {{company_name}}\n",
        "**Buyer:** {{buyer_name}}\n",
        "**Agreement date:** {{agreement_date}}\n\n",
        "This agreement.\n",
    );
    let after = Selection::caret(moved.find("**Agreement date:**").unwrap());
    check(&mut cx, window, moved, after);
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, selected);
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, moved, after);
}

fn fold_controls() -> crate::FoldControls {
    crate::FoldControls {
        icon_size: px(16.),
        gap: px(4.),
        radius: px(4.),
        fold: "Fold".into(),
        unfold: "Unfold".into(),
        hidden_lines: |n| format!("… {n} lines").into(),
    }
}

fn fold_at(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, start: usize) {
    window
        .update(cx, |editor, window, cx| {
            editor.enable_folding();
            editor.toggle_fold(start, window, cx);
        })
        .unwrap();
    draw(cx, window);
}

fn visible_numbers(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) -> Vec<u32> {
    window
        .update(cx, |editor, _, _| {
            editor
                .viewport
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .filter_map(|row| row.number())
                .collect()
        })
        .unwrap()
}

#[test]
fn folds_follow_the_tab_and_reveal_navigation_find_and_source_edits() {
    let source = "# First\nBody text\n## Nested\nNeedle\n# Second\nTail\n";
    let (mut cx, window) = open_drag_page(source, true, 480.);
    let needle = source.find("Needle").unwrap();
    let command = |cx: &mut HeadlessAppContext, command| {
        window
            .update(cx, |editor, window, cx| editor.fold(command, window, cx))
            .unwrap();
        draw(cx, window);
    };
    let modes = |cx: &mut HeadlessAppContext, rich: bool| {
        window
            .update(cx, |editor, _, cx| {
                editor.set_formatted(rich.then(|| formatted_options(false)), cx)
            })
            .unwrap();
        draw(cx, window);
    };
    let all: Vec<_> = (0..7).collect();
    command(&mut cx, crate::FoldCommand::Fold);
    check(&mut cx, window, source, Selection::caret(0));
    assert_eq!(visible_numbers(&mut cx, window), [0, 4, 5, 6]);
    modes(&mut cx, false);
    assert_eq!(visible_numbers(&mut cx, window), [0, 4, 5, 6]);
    modes(&mut cx, true);
    assert_eq!(visible_numbers(&mut cx, window), [0, 4, 5, 6]);
    command(&mut cx, crate::FoldCommand::Unfold);
    assert_eq!(visible_numbers(&mut cx, window), all);

    fold_at(&mut cx, window, 0);
    window
        .update(&mut cx, |editor, window, cx| {
            let result = Selection {
                anchor: needle,
                head: needle + "Needle".len(),
            };
            editor.set_highlights(std::sync::Arc::from([result.range()]), cx);
            editor.jump_to(result, window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    assert_eq!(visible_numbers(&mut cx, window), all);
    check(
        &mut cx,
        window,
        source,
        Selection {
            anchor: needle,
            head: needle + 6,
        },
    );
    command(&mut cx, crate::FoldCommand::FoldAllHeadings);
    assert_eq!(visible_numbers(&mut cx, window), [0, 4, 6]);
    check(&mut cx, window, source, Selection::caret(0));
    action(&mut cx, window, command::MoveDown);
    draw(&mut cx, window);
    assert_eq!(visible_numbers(&mut cx, window), [0, 1, 2, 4, 6]);
    check(
        &mut cx,
        window,
        source,
        Selection::caret(source.find("Body").unwrap()),
    );
    command(&mut cx, crate::FoldCommand::UnfoldAll);
    assert_eq!(visible_numbers(&mut cx, window), all);

    fold_at(&mut cx, window, 0);
    window
        .update(&mut cx, |editor, window, cx| {
            editor.replace_source_range(needle..needle + 6, "Found", window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    assert_eq!(visible_numbers(&mut cx, window), all);
    fold_at(&mut cx, window, 0);
    action(&mut cx, window, command::Undo);
    draw(&mut cx, window);
    assert_eq!(visible_numbers(&mut cx, window), all);
    check(&mut cx, window, source, Selection::caret(0));
}

#[test]
fn chevron_and_folded_line_number_are_separate_targets() {
    let source = "# Group\nBody\n# Next\n";
    for rich in [false, true] {
        let (mut cx, window) = open_drag_page(source, rich, 360.);
        window
            .update(&mut cx, |editor, _, _| {
                editor.set_fold_controls(fold_controls())
            })
            .unwrap();
        draw(&mut cx, window);
        let (number, chevron) = window
            .update(&mut cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                let row = &view.rows[0];
                (
                    gutter_point(view, row),
                    view.fold_button(row, editor.fold_controls.as_ref().unwrap())
                        .center(),
                )
            })
            .unwrap();
        let mut pointer = number;
        while pointer != chevron {
            pointer.x += (chevron.x - pointer.x).clamp(px(-3.), px(3.));
            pointer.y += (chevron.y - pointer.y).clamp(px(-3.), px(3.));
            hover(&mut cx, window, pointer);
        }
        drag_mouse_down(&mut cx, window, chevron);
        drag_mouse_up(&mut cx, window, chevron);
        draw(&mut cx, window);
        assert_eq!(visible_numbers(&mut cx, window), [0, 2, 3]);
        drag_mouse_down(&mut cx, window, number);
        drag_mouse_up(&mut cx, window, number);
        draw(&mut cx, window);
        let group = Selection {
            anchor: 0,
            head: source.find("# Next").unwrap(),
        };
        check(&mut cx, window, source, group);
        assert_eq!(visible_numbers(&mut cx, window), [0, 2, 3]);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, group);
        hover(&mut cx, window, chevron);
        drag_mouse_down(&mut cx, window, chevron);
        drag_mouse_up(&mut cx, window, chevron);
        draw(&mut cx, window);
        assert_eq!(visible_numbers(&mut cx, window), [0, 1, 2, 3]);
    }
}

fn step_drag(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    source: &str,
    unit: std::ops::Range<usize>,
    to: usize,
    after: bool,
    outside: bool,
) {
    let (start, end) = window
        .update(cx, |editor, window, _| {
            let view = editor.viewport.as_ref().unwrap();
            let row = |offset| {
                view.rows
                    .iter()
                    .find(|row| row.drag_start() == offset)
                    .unwrap()
            };
            let start = gutter_point(view, row(unit.start));
            assert_eq!(editor.row_drag_unit(row(unit.start)), Some(unit.clone()));
            let target = row(to);
            let y = if outside {
                let extent = view.drag_row_bounds(target);
                (extent.start + extent.end) / 2.
            } else {
                let (_, _, height) = view
                    .layout
                    .drag_rows(&editor.document.buffer, &unit, window);
                let (_, boundary) = editor.row_boundary(target, after).unwrap();
                editor
                    .collapsed_slots(view, &unit, height, window)
                    .into_iter()
                    .find(|slot| slot.boundary == boundary)
                    .unwrap_or_else(|| panic!("no slot at {boundary} for {unit:?}"))
                    .y
                    + height / 2.
            };
            (start, point(view.layout.text_left + px(36.), y))
        })
        .unwrap();
    let mut pointer = point(end.x, start.y);
    while pointer != start {
        pointer.x += (start.x - pointer.x).clamp(px(-3.), px(3.));
        hover(cx, window, pointer);
        window
            .update(cx, |editor, _, _| {
                let view = editor.viewport.as_ref().unwrap();
                assert_eq!(editor.hovered_drag_unit(view, pointer), Some(unit.clone()));
            })
            .unwrap();
    }
    let before = window
        .update(cx, |editor, _, _| editor.selections())
        .unwrap();
    drag_mouse_down(cx, window, start);
    while pointer != end {
        pointer.x += (end.x - pointer.x).clamp(px(-3.), px(3.));
        pointer.y += (end.y - pointer.y).clamp(px(-3.), px(3.));
        drag_mouse_move(cx, window, pointer);
        draw(cx, window);
        window
            .update(cx, |editor, _, _| {
                assert_eq!(editor.row_drag.as_ref().unwrap().unit, unit);
                assert_eq!(editor.bytes(), source.as_bytes());
                assert_eq!(editor.selections(), before);
                if outside && pointer == end {
                    assert!(editor.row_drag.as_ref().unwrap().landing.is_none());
                }
            })
            .unwrap();
    }
    drag_mouse_up(cx, window, end);
}

#[test]
fn stepped_gutter_drag_moves_one_line_until_the_group_is_folded() {
    for rich in [false, true] {
        for (lead, body, rest) in [
            ("# Move\n", "Body\n", "## Nested\n# Stay\nTail\n"),
            ("#. Move\n", "   #. Child\n", "#. Stay\nTail\n"),
            ("- Move\n", "  - Child\n", "- Stay\nTail\n"),
        ] {
            for folded in [false, true] {
                let body = if lead.starts_with("# ") {
                    format!("{body}## Nested\n")
                } else {
                    body.to_owned()
                };
                let rest = rest.strip_prefix("## Nested\n").unwrap_or(rest);
                let source = [lead, &body, rest].concat();
                let (mut cx, window) = open_drag_page(&source, rich, 500.);
                if folded {
                    fold_at(&mut cx, window, 0);
                }
                let length = lead.len() + if folded { body.len() } else { 0 };
                let tail = source.find("Tail").unwrap();
                let expected = [&source[length..], &source[..length]].concat();
                step_drag(&mut cx, window, &source, 0..length, tail, true, false);
                let at = expected.len() - length;
                let selection = Selection {
                    anchor: at,
                    head: if rich { at } else { expected.len() },
                };
                check(&mut cx, window, &expected, selection);
                if folded {
                    draw(&mut cx, window);
                    window
                        .update(&mut cx, |editor, _, _| {
                            let view = editor.viewport.as_ref().unwrap();
                            let fold = view.layout.fold_at(at).expect("moved group stays folded");
                            assert_eq!(fold.body, at + lead.len()..at + length);
                            assert!(
                                !view
                                    .rows
                                    .iter()
                                    .any(|row| fold.body.contains(&row.drag_start()))
                            );
                        })
                        .unwrap();
                }
                action(&mut cx, window, command::Undo);
                check(&mut cx, window, &source, Selection::caret(0));
                action(&mut cx, window, command::Redo);
                check(&mut cx, window, &expected, selection);
            }
        }
    }
}

#[test]
fn rich_container_handles_keep_roles_and_membership() {
    for (lead, first, second, closer) in [
        ("|= Left |= Right |\n", "| A | 1 |\n", "| B | 2 |\n", ""),
        ("\x60\x60\x60text\n", "alpha\n", "beta\n", "\x60\x60\x60\n"),
    ] {
        let container = [lead, first, second, closer].concat();
        let source = [&container, "Tail\n"].concat();
        let first_at = lead.len();
        let second_at = first_at + first.len();
        let tail = container.len();
        let (mut cx, window) = open_drag_page(&source, true, 500.);
        if lead.starts_with('|') {
            window
                .update(&mut cx, |editor, _, _| {
                    let viewport = editor.viewport.as_ref().unwrap();
                    let numbers: Vec<_> = viewport
                        .rows
                        .iter()
                        .filter_map(|row| row.number())
                        .collect();
                    assert_eq!(&numbers[..4], &[0, 1, 2, 3]);
                })
                .unwrap();
        }
        if !closer.is_empty() {
            let marker = second_at + second.len();
            let pointer = window
                .update(&mut cx, |editor, _, _| {
                    let view = editor.viewport.as_ref().unwrap();
                    let row = view
                        .rows
                        .iter()
                        .find(|row| row.drag_start() == marker)
                        .unwrap();
                    gutter_point(view, row)
                })
                .unwrap();
            // Count the steps: repeated float subtraction can step past
            // the pointer without ever equalling it.
            for step in (0..16).rev() {
                let probe = pointer + point(px(3. * step as f32), px(0.));
                hover(&mut cx, window, probe);
                window
                    .update(&mut cx, |editor, _, _| {
                        assert!(
                            editor
                                .hovered_drag_unit(editor.viewport.as_ref().unwrap(), probe)
                                .is_none()
                        );
                    })
                    .unwrap();
            }
            drag_mouse_down(&mut cx, window, pointer);
            window
                .update(&mut cx, |editor, _, _| assert!(editor.row_drag.is_none()))
                .unwrap();
            drag_mouse_up(&mut cx, window, pointer);
        }
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![Selection::caret(0)], window, cx);
            })
            .unwrap();
        draw(&mut cx, window);
        step_drag(
            &mut cx,
            window,
            &source,
            first_at..second_at,
            tail,
            false,
            true,
        );
        check(&mut cx, window, &source, Selection::caret(0));

        let expected = [lead, second, first, closer, "Tail\n"].concat();
        // The caret goes to the text of a table's row.
        let marker = if first.starts_with('|') { 2 } else { 0 };
        let moved = Selection::caret(first_at + second.len() + marker);
        step_drag(
            &mut cx,
            window,
            &source,
            first_at..second_at,
            second_at,
            true,
            false,
        );
        check(&mut cx, window, &expected, moved);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, &source, Selection::caret(0));
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, &expected, moved);

        action(&mut cx, window, command::Undo);
        draw(&mut cx, window);
        let expected = ["Tail\n", &container].concat();
        // The caret goes to the text of a table's row.
        let marker = if container.starts_with('|') { 3 } else { 0 };
        let moved = Selection::caret(5 + marker);
        step_drag(&mut cx, window, &source, 0..tail, tail, true, false);
        check(&mut cx, window, &expected, moved);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, &source, Selection::caret(0));
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, &expected, moved);
    }
}

#[test]
fn plain_container_lines_move_literally_with_exact_undo() {
    for (source, line, expected) in [
        (
            "|= A |= B |\n| One | Two |\nTail\n",
            "| One | Two |\n",
            "|= A |= B |\nTail\n| One | Two |\n",
        ),
        (
            "\x60\x60\x60\nalpha\nbeta\n\x60\x60\x60\nTail\n",
            "alpha\n",
            "\x60\x60\x60\nbeta\n\x60\x60\x60\nTail\nalpha\n",
        ),
    ] {
        let (mut cx, window) = open_drag_page(source, false, 500.);
        let at = source.find(line).unwrap();
        step_drag(
            &mut cx,
            window,
            source,
            at..at + line.len(),
            source.find("Tail").unwrap(),
            true,
            false,
        );
        let selection = Selection {
            anchor: expected.len() - line.len(),
            head: expected.len(),
        };
        check(&mut cx, window, expected, selection);
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, Selection::caret(0));
        action(&mut cx, window, command::Redo);
        check(&mut cx, window, expected, selection);
    }
}

#[test]
fn rich_container_move_carries_one_spare_blank_without_growing_the_page() {
    let source = "Before\n\n|= Head |\n| Cell |\n \nAfter\n";
    let moved = "|= Head |\n| Cell |\n";
    let (mut cx, window) = open_drag_page(source, true, 500.);
    let start = source.find(moved).unwrap();
    let after = source.find("After").unwrap();
    step_drag(
        &mut cx,
        window,
        source,
        start..start + moved.len(),
        after,
        true,
        false,
    );
    let expected = ["Before\n\nAfter\n \n", moved].concat();
    let selection = Selection::caret(expected.find("Head").unwrap());
    check(&mut cx, window, &expected, selection);
    assert_eq!(expected.lines().count(), source.lines().count());
    action(&mut cx, window, command::Undo);
    check(&mut cx, window, source, Selection::caret(0));
    action(&mut cx, window, command::Redo);
    check(&mut cx, window, &expected, selection);
}

fn clipboard_editor(source: &str, rich: bool) -> (HeadlessAppContext, WindowHandle<Editor>) {
    if rich {
        open_formatted(source)
    } else {
        let (mut cx, window) = open(source.as_bytes(), 500., 200., false);
        draw(&mut cx, window);
        (cx, window)
    }
}

fn clipboard_select(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    selections: &[Selection],
) {
    window
        .update(cx, |editor, window, cx| {
            editor.set_selections(selections.to_vec(), window, cx);
        })
        .unwrap();
}

fn clipboard_assert_edit(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Editor>,
    source: &str,
    before: &[Selection],
    result: &str,
    after: &[Selection],
) {
    let check = |cx: &mut HeadlessAppContext, expected: &str, selections: &[Selection]| {
        window
            .update(cx, |editor, _, _| {
                assert_eq!(String::from_utf8(editor.bytes()).unwrap(), expected);
                assert_eq!(editor.selections(), selections);
            })
            .unwrap();
    };
    check(cx, result, after);
    action(cx, window, command::Undo);
    check(cx, source, before);
    action(cx, window, command::Redo);
    check(cx, result, after);
}

#[test]
fn clipboard_text_source_by_destination_and_match_style() {
    let source = "#. First\nSecond\n**bold** and {{buyer}}\n";
    for (origin, rich) in [(Some(false), false), (Some(true), true), (None, false)] {
        let (mut cx, window) = clipboard_editor(source, rich);
        let item = if origin.is_some() {
            action(&mut cx, window, command::SelectAll);
            action(&mut cx, window, command::Copy);
            cx.update(|cx| cx.read_from_clipboard().unwrap())
        } else {
            gpui_kit::ClipboardItem::new_string(source.to_owned())
        };
        let plain = if origin == Some(true) {
            "1.  First\nSecond\nbold and [buyer]\n"
        } else {
            source
        };
        assert_eq!(item.text().as_deref(), Some(plain));
        for (destination, match_style) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let (mut cx, window) = clipboard_editor("", destination);
            cx.update(|cx| cx.write_to_clipboard(item.clone()));
            if match_style {
                key(&mut cx, window, "cmd-alt-shift-v");
            } else {
                action(&mut cx, window, command::Paste);
            }
            let expected = match (origin, destination, match_style) {
                (Some(true), false, true) => plain,
                (Some(true), true, true) => "\\1.  First\nSecond\nbold and [buyer]\n",
                (_, true, true) => "\\#. First\nSecond\n\\**bold** and \\{{buyer}}\n",
                // `**bold**` makes the foreign text Markdown, which imports.
                (None, true, false) => "\\#. First\nSecond\n**bold** and \\{{buyer}}\n",
                _ => source,
            };
            clipboard_assert_edit(
                &mut cx,
                window,
                "",
                &[Selection::caret(0)],
                expected,
                &[Selection::caret(expected.len())],
            );
        }
    }
}

#[test]
fn foreign_paste_preserves_literal_punctuation_and_applies_the_join_and_container_rules() {
    for (source, at, text, expected, after) in [
        (
            "#. First\n\n",
            9,
            "#. Second\nNext\n",
            "#. First\n\\#. Second\nNext\n\n",
            25,
        ),
        ("#\n", 1, " heading", "#heading\n", 8),
        ("1.\n", 2, " heading", "1.heading\n", 9),
        ("- One.\n", 6, " Two", "- One. Two\n", 10),
        ("One. \n", 5, " Two", "One. Two\n", 8),
        (
            "#. First\n   [page break]\n",
            8,
            "\nOutside",
            "#. First\nOutside\n   [page break]\n",
            16,
        ),
        ("a\r\nb\nc\r\n", 0, "x", "xa\r\nb\nc\r\n", 1),
        (
            "a\r\nb\nc\r\n",
            2,
            "\u{feff} \tprice [draft] a_b\r\n\t3. Ready\r\n",
            "a\r\nprice [draft] a_b\n\\3. Ready\nb\nc\r\n",
            30,
        ),
    ] {
        let (mut cx, window) = clipboard_editor(source, true);
        let before = Selection::caret(at);
        clipboard_select(&mut cx, window, &[before]);
        cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_owned())));
        action(&mut cx, window, command::Paste);
        clipboard_assert_edit(
            &mut cx,
            window,
            source,
            &[before],
            expected,
            &[Selection::caret(after)],
        );
    }
    let before = folio_format::parse("#. First\n   [page break]\n");
    let after = folio_format::parse("#. First\nOutside\n   [page break]\n");
    assert_eq!(
        before.block(0).unwrap().children().last().unwrap().kind(),
        folio_format::Kind::PageBreak
    );
    assert_eq!(
        after.block(2).unwrap().kind(),
        folio_format::Kind::Paragraph
    );
    assert_eq!(
        before.block(0).unwrap().children().last().unwrap().text(),
        after.block(2).unwrap().text()
    );
}

#[test]
fn markdown_paste_imports_lists_lines_tables_and_addresses() {
    let markdown = concat!(
        "---\ntitle: Memo\n---\n",
        "# Memo\n",
        "* one\n",
        "+ two **bold**\n",
        "- three\n",
        "***\n",
        "See <https://example.test> or <legal@example.test>.\n",
        "\n",
        "| A | B |\n",
        "| :-: | --: |\n",
        "| 1 | 2 |\n",
    );
    let expected = concat!(
        "# Memo\n",
        "- one\n",
        "- two **bold**\n",
        "- three\n",
        "[line]\n",
        "See https://example.test or legal@example.test.\n",
        "\n",
        "|= A {align=center} |= B {align=right} |\n",
        "| 1 | 2 |\n",
    );
    let (mut cx, window) = clipboard_editor("", true);
    let before = Selection::caret(0);
    clipboard_select(&mut cx, window, &[before]);
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(markdown.into())));
    action(&mut cx, window, command::Paste);
    clipboard_assert_edit(
        &mut cx,
        window,
        "",
        &[before],
        expected,
        &[Selection::caret(expected.len())],
    );
}

fn paste_markdown(markdown: &str) -> String {
    let (mut cx, window) = clipboard_editor("", true);
    clipboard_select(&mut cx, window, &[Selection::caret(0)]);
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(markdown.into())));
    action(&mut cx, window, command::Paste);
    window
        .update(&mut cx, |editor, _, _| editor.snapshot().text())
        .unwrap()
}

#[test]
fn markdown_paste_imports_all_its_structure() {
    let markdown = concat!(
        "Title\n",
        "=====\n",
        "\n",
        "Some _emphasis_, __strong__, ~~gone~~ and `code`.  \n",
        "Next line \\*not italic\\* with {{field}} and [a link](<https://example.test/a b> \"Terms\").\n",
        "\n",
        "> quoted\n",
        "lazy line\n",
        "\n",
        "3. third\n",
        "4. fourth\n",
        "   - nested *item*\n",
        "     more\n",
        "\n",
        "* [x] done\n",
        "\n",
        "```rust\n",
        "let a = 1;\n",
        "```\n",
        "\n",
        "See [the terms][t] and ![logo](https://example.test/logo.png).[^1]\n",
        "\n",
        "[t]: https://example.test/terms\n",
        "[^1]: A note.\n",
    );
    let expected = concat!(
        "# Title\n",
        "\n",
        "Some *emphasis*, **strong**, ~~gone~~ and `code`.\n",
        "Next line \\*not italic* with \\{{field}} and [a link](https://example.test/a%20b \"Terms\").\n",
        "\n",
        "> quoted\n",
        "> lazy line\n",
        "\n",
        "#. third {start=3}\n",
        "#. fourth\n",
        "   - nested *item*\n",
        "     more\n",
        "\n",
        "- [x] done\n",
        "\n",
        "```rust\n",
        "let a = 1;\n",
        "```\n",
        "\n",
        "See [the terms](https://example.test/terms) and [logo](https://example.test/logo.png).[footnote: A note.]\n",
    );
    assert_eq!(paste_markdown(markdown), expected);
}

#[test]
fn markdown_paste_handles_awkward_content() {
    for (markdown, expected) in [
        (
            "| A | B |\n| --- | :-: |\n| x \\| y | = z |\n",
            "|= A |= B {align=center} |\n| x \\| y | \\= z |\n",
        ),
        (
            "~~~\n```\ninner\n```\n~~~\n",
            "````\n```\ninner\n```\n````\n",
        ),
        ("> outer\n> > inner\n", "> outer\n> inner\n"),
        (
            "Text[^Note-1].\n\n[^Note-1]: First.\n\n    Second.\n",
            "Text[footnote: First. \\ Second.].\n",
        ),
        (
            "[a [b] c](https://example.test/x)\n",
            "[a \\[b\\] c](https://example.test/x)\n",
        ),
        ("0. zero\n1. one\n", "#. zero\n#. one\n"),
        ("- \n- two\n", "- \n- two\n"),
        ("# Heading <b>bold</b>\n", "# Heading <b>bold</b>\n"),
        (
            "Visit <https://example.test>.\n\n---\n",
            "Visit https://example.test.\n\n[line]\n",
        ),
    ] {
        assert_eq!(paste_markdown(markdown), expected, "{markdown:?}");
    }
}

#[test]
fn plain_text_and_markdown_without_structure_paste_literally() {
    for (text, expected) in [
        ("A *note* here\n", "A \\*note* here\n"),
        ("    indented\n", "indented\n"),
        // A box of Folio is one, as when somebody types it.
        (
            "::: box {fill=cloud}\nA *note*\n:::\n",
            "::: box {fill=cloud}\nA \\*note*\n:::\n",
        ),
        (
            "Mail legal@example.test or https://example.test\n",
            "Mail legal@example.test or https://example.test\n",
        ),
        // The Markdown parser panics on this; the paste stays literal.
        (
            "[r]: /x\n===\n| a | b |\n===\n",
            "[r]: /x\n===\n\\| a \\| b \\|\n===\n",
        ),
    ] {
        assert_eq!(paste_markdown(text), expected, "{text:?}");
    }
}

#[test]
fn enter_uses_the_current_lines_ending_in_both_views() {
    for rich in [false, true] {
        let source = "a\r\nb\nc\r\n";
        let (mut cx, window) = clipboard_editor(source, rich);
        clipboard_select(&mut cx, window, &[Selection::caret(3)]);
        key(&mut cx, window, "enter");
        clipboard_assert_edit(
            &mut cx,
            window,
            source,
            &[Selection::caret(3)],
            "a\r\nb\n\nc\r\n",
            &[Selection::caret(4)],
        );
    }
}

#[test]
fn whole_line_copy_cut_and_paste_keep_the_line_boundary_and_history() {
    for rich in [false, true] {
        let source = "# Heading\r\nFirst\r\nLast";
        let (mut cx, window) = clipboard_editor(source, rich);
        clipboard_select(&mut cx, window, &[Selection::caret(13)]);
        action(&mut cx, window, command::Copy);
        assert_eq!(
            cx.update(|cx| cx.read_from_clipboard().unwrap().text())
                .as_deref(),
            Some(if rich { "First\n" } else { "First\r\n" })
        );
        clipboard_select(&mut cx, window, &[Selection::caret(18)]);
        action(&mut cx, window, command::Paste);
        clipboard_assert_edit(
            &mut cx,
            window,
            source,
            &[Selection::caret(18)],
            "# Heading\r\nFirst\r\nFirst\r\nLast",
            &[Selection::caret(22)],
        );

        let (mut cx, window) = clipboard_editor(source, rich);
        clipboard_select(&mut cx, window, &[Selection::caret(18)]);
        action(&mut cx, window, command::Cut);
        clipboard_assert_edit(
            &mut cx,
            window,
            source,
            &[Selection::caret(18)],
            "# Heading\r\nFirst",
            &[Selection::caret(15)],
        );
        clipboard_select(&mut cx, window, &[Selection::caret(6)]);
        action(&mut cx, window, command::Paste);
        clipboard_assert_edit(
            &mut cx,
            window,
            "# Heading\r\nFirst",
            &[Selection::caret(6)],
            "Last\r\n# Heading\r\nFirst",
            &[Selection::caret(5)],
        );
    }
}

#[test]
fn clipboard_anchor_copy_and_pending_cut_follow_one_transaction_each() {
    let source = "#. First {#id}\nSee [](#id).\n\n#. Reserved {#id-2}\nOutside [](#id).\n";
    let at = "#. First {#id}\nSee [](#id).\n".len();
    let all = Selection {
        anchor: at,
        head: 0,
    };
    let (mut cx, window) = clipboard_editor(source, true);
    for cutting in [false, true] {
        clipboard_select(&mut cx, window, &[all]);
        if cutting {
            action(&mut cx, window, command::Cut);
            clipboard_assert_edit(
                &mut cx,
                window,
                source,
                &[all],
                &source[at..],
                &[Selection::caret(0)],
            );
        } else {
            action(&mut cx, window, command::Copy);
        }
        let has_pending_cut = |cx: &mut HeadlessAppContext| {
            cx.update(|cx| {
                cx.read_from_clipboard()
                    .unwrap()
                    .metadata()
                    .unwrap()
                    .contains("\"pending_cut\":true")
            })
        };
        assert_eq!(has_pending_cut(&mut cx), cutting);
        let before = if cutting { &source[at..] } else { source };
        let caret = Selection::caret(before.len());
        clipboard_select(&mut cx, window, &[caret]);
        action(&mut cx, window, command::Paste);
        assert!(!has_pending_cut(&mut cx));
        let suffix = if cutting {
            &source[..at]
        } else {
            "#. First {#id-3}\nSee [](#id-3).\n"
        };
        let expected = format!("{before}{suffix}");
        clipboard_assert_edit(
            &mut cx,
            window,
            before,
            &[caret],
            &expected,
            &[Selection::caret(expected.len())],
        );
        if cutting {
            let caret = Selection::caret(expected.len());
            clipboard_select(&mut cx, window, &[caret]);
            action(&mut cx, window, command::Paste);
            let final_source = format!("{expected}#. First {{#id-3}}\nSee [](#id-3).\n");
            clipboard_assert_edit(
                &mut cx,
                window,
                &expected,
                &[caret],
                &final_source,
                &[Selection::caret(final_source.len())],
            );
        } else {
            action(&mut cx, window, command::Undo);
        }
    }
}

#[test]
fn clipboard_distributes_fragments_or_foreign_lines_in_selection_order() {
    let source = "a\nb\nskip\nc";
    let selected = [
        Selection {
            anchor: 10,
            head: 9,
        },
        Selection { anchor: 0, head: 3 },
    ];
    let (mut cx, window) = clipboard_editor(source, true);
    clipboard_select(&mut cx, window, &selected);
    action(&mut cx, window, command::Copy);
    let item = cx.update(|cx| cx.read_from_clipboard().unwrap());
    assert_eq!(item.text().as_deref(), Some("c\na\nb"));
    for rich in [false, true] {
        for (item, expected, first, second) in [
            (item.clone(), "a\nb!\nc!", 6, 3),
            (
                gpui_kit::ClipboardItem::new_string("x\r\ny\r\n".into()),
                "y!\nx!",
                4,
                1,
            ),
            (
                gpui_kit::ClipboardItem::new_string("x".into()),
                "x!\nx!",
                4,
                1,
            ),
        ] {
            let (mut cx, window) = clipboard_editor("!\n!", rich);
            let before = [Selection::caret(2), Selection::caret(0)];
            clipboard_select(&mut cx, window, &before);
            cx.update(|cx| cx.write_to_clipboard(item));
            action(&mut cx, window, command::Paste);
            clipboard_assert_edit(
                &mut cx,
                window,
                "!\n!",
                &before,
                expected,
                &[Selection::caret(first), Selection::caret(second)],
            );
        }
    }
}

#[test]
fn clipboard_round_trip_properties_for_both_views() {
    use proptest::{
        prelude::*,
        test_runner::{Config, TestRunner},
    };

    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    let mut files: Vec<_> = std::fs::read_dir(corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "fdoc"))
        .collect();
    files.sort();
    let corpus: Vec<_> = files
        .into_iter()
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect();
    let documents = prop_oneof![
        prop::sample::select(corpus),
        prop::collection::vec(
            (
                prop_oneof![
                    Just("#. Item {#item}".to_owned()),
                    Just("[](#item)".to_owned()),
                    Just("Start\u{feff}é\u{a0}אב".to_owned()),
                    "[áa-z _|*]{1,14}"
                ],
                any::<bool>()
            ),
            1..8,
        )
        .prop_map(|lines| lines
            .into_iter()
            .map(|(line, crlf)| { format!("{}{}", line, if crlf { "\r\n" } else { "\n" }) })
            .collect()),
    ];
    let mut runner = TestRunner::new(Config {
        cases: 96,
        failure_persistence: None,
        ..Config::default()
    });
    runner
        .run(&(documents, any::<[u16; 4]>()), |(source, random)| {
            let normalized = crate::normalized_source(source.as_bytes()).unwrap();
            let boundaries: Vec<_> = normalized
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(normalized.len()))
                .collect();
            if boundaries.len() < 2 {
                return Ok(());
            }
            let mut offsets = random.map(|index| boundaries[usize::from(index) % boundaries.len()]);
            offsets.sort_unstable();
            let mut ranges: Vec<_> = [offsets[0]..offsets[1], offsets[2]..offsets[3]]
                .into_iter()
                .filter(|range| !range.is_empty())
                .collect();
            if ranges.is_empty() {
                ranges.push(0..normalized.len());
            }
            let selections: Vec<_> = ranges
                .iter()
                .rev()
                .map(|r| Selection {
                    anchor: r.end,
                    head: r.start,
                })
                .collect();

            for rich in [false, true] {
                let (mut cx, window) = clipboard_editor(&source, rich);
                clipboard_select(&mut cx, window, &selections);
                // Rich Text selects a whole footnote or nothing of it.
                let selections = window
                    .update(&mut cx, |editor, _, _| editor.selections())
                    .unwrap();
                action(&mut cx, window, command::Copy);
                action(&mut cx, window, command::Paste);
                let caret = selections
                    .iter()
                    .map(|selection| Selection::caret(selection.anchor))
                    .collect::<Vec<_>>();
                clipboard_assert_edit(&mut cx, window, &source, &selections, &source, &caret);

                let (mut cx, window) = clipboard_editor(&source, rich);
                let ranges = selections.iter().map(|selection| selection.range());
                let first = &ranges.min_by_key(|range| range.start).unwrap();
                clipboard_select(
                    &mut cx,
                    window,
                    &[Selection {
                        anchor: first.start,
                        head: first.end,
                    }],
                );
                action(&mut cx, window, command::Copy);
                let item = cx.update(|cx| cx.read_from_clipboard().unwrap());
                let (mut cx, window) = clipboard_editor("", true);
                cx.update(|cx| cx.write_to_clipboard(item));
                action(&mut cx, window, command::Paste);
                let text = |range: std::ops::Range<usize>| normalized[range].to_owned();
                let expected = &if rich {
                    let projection = crate::projection::Projection::new(&normalized);
                    crate::formatted_edit::whole_marks(&projection, first, text)
                } else {
                    text(first.clone())
                };
                let actual = window
                    .update(&mut cx, |editor, _, _| {
                        String::from_utf8(editor.bytes()).unwrap()
                    })
                    .unwrap();
                // A fragment can contain duplicate labels even in a new
                // document. Only those later labels may change.
                let syntax = folio_format::parse(expected);
                let pasted = folio_format::parse(&actual);
                let originals: Vec<_> = syntax.labels().map(|(name, _)| name).collect();
                let mut seen = std::collections::HashSet::new();
                let pasted_labels: Vec<_> = pasted.labels().collect();
                prop_assert_eq!(pasted_labels.len(), originals.len());
                let mut edits = Vec::new();
                let mut original_names = std::collections::HashSet::new();
                for ((name, node), original) in pasted_labels.into_iter().zip(originals) {
                    prop_assert!(seen.insert(name));
                    if original_names.insert(original) {
                        prop_assert_eq!(name, original);
                    } else {
                        prop_assert!(
                            name.strip_prefix(original)
                                .is_some_and(|suffix| suffix.starts_with('-'))
                        );
                        let span = node
                            .children()
                            .find(|node| node.kind() == folio_format::Kind::Attributes)
                            .unwrap()
                            .children()
                            .find(|node| node.kind() == folio_format::Kind::Label)
                            .unwrap()
                            .span();
                        edits.push((span, original));
                    }
                }
                let mut restored = actual.clone();
                for (range, name) in edits.into_iter().rev() {
                    restored.replace_range(range, name);
                }
                prop_assert_eq!(&restored, expected);
                if actual.is_empty() {
                    check(&mut cx, window, &actual, Selection::caret(0));
                } else {
                    clipboard_assert_edit(
                        &mut cx,
                        window,
                        "",
                        &[Selection::caret(0)],
                        &actual,
                        &[Selection::caret(actual.len())],
                    );
                }
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn folio_clipboard_keeps_a_fragment_leading_internal_bom() {
    let source = "\u{feff}First \u{feff}word\r\nLast";
    let normalized = crate::normalized_source(source.as_bytes()).unwrap();
    let start = normalized.find('\u{feff}').unwrap();
    let at = normalized.find("Last").unwrap();
    let selection = Selection {
        anchor: start,
        head: at - 1,
    };
    for rich in [false, true] {
        let (mut cx, window) = clipboard_editor(source, rich);
        clipboard_select(&mut cx, window, &[selection]);
        action(&mut cx, window, command::Copy);
        let before = Selection::caret(at);
        clipboard_select(&mut cx, window, &[before]);
        action(&mut cx, window, command::Paste);
        let expected = source.replace("Last", "\u{feff}wordLast");
        let after = Selection::caret(at + "\u{feff}word".len());
        clipboard_assert_edit(&mut cx, window, source, &[before], &expected, &[after]);
    }
}

#[test]
fn clipboard_can_paste_figure_source_when_rich_text_copy_has_no_visible_string() {
    let source = "![Picture](assets/picture.png)";
    let (mut cx, window) = clipboard_editor(source, true);
    action(&mut cx, window, command::SelectAll);
    action(&mut cx, window, command::Copy);
    let item = cx.update(|cx| cx.read_from_clipboard().unwrap());
    assert!(item.text().is_none());
    let (mut cx, window) = clipboard_editor("", true);
    cx.update(|cx| cx.write_to_clipboard(item));
    action(&mut cx, window, command::Paste);
    clipboard_assert_edit(
        &mut cx,
        window,
        "",
        &[Selection::caret(0)],
        source,
        &[Selection::caret(source.len())],
    );
}

#[test]
fn rich_clipboard_copy_projects_filled_fields_and_table_cells() {
    let source = "#. Pay {{buyer}}\n\n|= Item |= Cost |\n| **Paper** | £4 |\n";
    let at = source.find("#.").unwrap();
    let (mut cx, window) = clipboard_editor(source, true);
    set_fields(&mut cx, window, r#"{"buyer": "The library"}"#);
    let selected = Selection {
        anchor: at,
        head: source.len(),
    };
    clipboard_select(&mut cx, window, &[selected]);
    action(&mut cx, window, command::Copy);
    let item = cx.update(|cx| cx.read_from_clipboard().unwrap());
    assert_eq!(
        item.text().as_deref(),
        Some("1.  Pay The library\n\nItem Cost\nPaper £4\n")
    );

    let (mut cx, window) = clipboard_editor("", false);
    cx.update(|cx| cx.write_to_clipboard(item));
    action(&mut cx, window, command::Paste);
    clipboard_assert_edit(
        &mut cx,
        window,
        "",
        &[Selection::caret(0)],
        &source[at..],
        &[Selection::caret(source.len() - at)],
    );
}

#[test]
fn owner_probe_a_whole_template_document_pastes_into_a_new_one_unchanged() {
    let source = include_str!("../../../../templates/Share Purchase Agreement/schedule-1.fdoc");
    for (from_rich, to_rich) in [(true, true), (false, true), (true, false), (false, false)] {
        let (mut cx, window) = clipboard_editor(source, from_rich);
        action(&mut cx, window, command::SelectAll);
        action(&mut cx, window, command::Copy);
        let item = cx.update(|cx| cx.read_from_clipboard().unwrap());
        let (mut cx, window) = clipboard_editor("", to_rich);
        cx.update(|cx| cx.write_to_clipboard(item));
        action(&mut cx, window, command::Paste);
        clipboard_assert_edit(
            &mut cx,
            window,
            "",
            &[Selection::caret(0)],
            source,
            &[Selection::caret(source.len())],
        );
    }
}

mod rich_tables;
mod text_drag;

#[test]
fn paragraph_selection_stops_at_each_physical_line_in_both_views() {
    for rich in [false, true] {
        let source = "First clause\r\nNext clause\n\nLast";
        let (mut cx, window) = clipboard_editor(source, rich);
        let at = 6;
        clipboard_select(&mut cx, window, &[Selection::caret(at)]);
        for end in [12, 24, 25, 30] {
            key(&mut cx, window, "alt-shift-down");
            check(
                &mut cx,
                window,
                source,
                Selection {
                    anchor: at,
                    head: end,
                },
            );
        }
        for start in [26, 25, 13, 0] {
            key(&mut cx, window, "alt-shift-up");
            check(
                &mut cx,
                window,
                source,
                Selection {
                    anchor: at,
                    head: start,
                },
            );
        }
        key(&mut cx, window, "cmd-z");
        check(
            &mut cx,
            window,
            source,
            Selection {
                anchor: at,
                head: 0,
            },
        );
    }
}

#[test]
fn words_are_separate_undo_groups_in_both_views() {
    for rich in [false, true] {
        let (mut cx, window) = clipboard_editor("", rich);
        for (binding, text) in [
            ("o", "o"),
            ("n", "on"),
            ("e", "one"),
            ("space", "one "),
            ("t", "one t"),
            ("w", "one tw"),
            ("o", "one two"),
        ] {
            key(&mut cx, window, binding);
            check(&mut cx, window, text, Selection::caret(text.len()));
        }
        for (binding, text) in [
            ("cmd-z", "one "),
            ("cmd-z", ""),
            ("cmd-shift-z", "one "),
            ("cmd-shift-z", "one two"),
        ] {
            key(&mut cx, window, binding);
            check(&mut cx, window, text, Selection::caret(text.len()));
        }
    }
}

#[test]
fn return_and_backspace_end_empty_rich_list_items_without_merging_lines() {
    for marker in ["#. ", "- ", "- #. "] {
        let source = format!("{marker}Terms\r\n{marker}\r\nLast");
        let before = Selection::caret(marker.len() + "Terms\n".len() + marker.len());
        let after = format!("{marker}Terms\r\n\r\nLast");
        let caret = Selection::caret(before.head - marker.len());
        for command in ["enter", "backspace"] {
            let (mut cx, window) = clipboard_editor(&source, true);
            clipboard_select(&mut cx, window, &[before]);
            key(&mut cx, window, command);
            clipboard_assert_edit(&mut cx, window, &source, &[before], &after, &[caret]);
        }
    }
}

#[test]
fn stationary_selection_drag_keeps_scrolling_until_release_in_both_views() {
    for rich in [false, true] {
        let source = "Agreement and terms.\n".repeat(40);
        let (mut cx, window) = clipboard_editor(&source, rich);
        let (start, outside) = window
            .update(&mut cx, |editor, _, _| {
                let viewport = editor.viewport.as_ref().unwrap();
                let caret = viewport
                    .caret_bounds(layout::Caret {
                        offset: 0,
                        affinity: crate::Affinity::After,
                    })
                    .unwrap();
                let start = point(caret.left(), caret.center().y);
                (
                    start,
                    point(start.x, editor.visible_bounds.bottom() + px(36.)),
                )
            })
            .unwrap();
        drag_mouse_down(&mut cx, window, start);
        check(&mut cx, window, &source, Selection::caret(0));
        drag_mouse_move(&mut cx, window, outside);
        let selection = |cx: &mut HeadlessAppContext| {
            window
                .update(cx, |editor, _, _| editor.selections()[0])
                .unwrap()
        };
        let before = selection(&mut cx);
        for _ in 0..5 {
            cx.advance_clock(std::time::Duration::from_millis(16));
            draw(&mut cx, window);
        }
        let after = selection(&mut cx);
        assert_eq!(after.anchor, 0);
        assert!(after.head > before.head);
        drag_mouse_up(&mut cx, window, outside);
        cx.advance_clock(std::time::Duration::from_millis(32));
        check(&mut cx, window, &source, after);
        key(&mut cx, window, "cmd-z");
        check(&mut cx, window, &source, after);
    }
}

#[test]
fn native_html_paste_keeps_styles_and_physical_lines_only_in_rich_text() {
    const HTML: &str = "<html><head><style>p {font-family: serif}</style></head><body>        <p class='MsoNormal'><b>Sale</b> <span style='font-style: italic'>terms</span>        <br>Read <u>carefully</u>.</p><p>Price &amp; tax</p></body></html>";
    let source = "Draft\r\nRecord\n";
    let before = Selection { anchor: 5, head: 0 };
    for (rich, match_style, result) in [
        (
            true,
            false,
            "**Sale** *terms*\r\nRead __carefully__.\r\nPrice & tax",
        ),
        (true, true, "Sale terms\r\nRead carefully.\r\nPrice & tax"),
        (false, false, "Sale terms\r\nRead carefully.\r\nPrice & tax"),
    ] {
        let (mut cx, window) = clipboard_editor(source, rich);
        cx.update(|cx| {
            cx.set_global(crate::ClipboardRichText(|| {
                Some(crate::RichText::html(HTML))
            }));
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "Sale terms\nRead carefully.\nPrice & tax".into(),
            ));
        });
        clipboard_select(&mut cx, window, &[before]);
        key(
            &mut cx,
            window,
            if match_style {
                "cmd-alt-shift-v"
            } else {
                "cmd-v"
            },
        );
        let caret = Selection::caret(result.replace("\r\n", "\n").len());
        clipboard_assert_edit(
            &mut cx,
            window,
            source,
            &[before],
            &format!("{result}\r\nRecord\n"),
            &[caret],
        );
    }
}

#[test]
fn clause_return_tab_and_shift_tab_keep_one_transaction_per_command() {
    let source = "#. Deposit\r\nLast";
    let at = "#. Deposit".len();
    let (mut cx, window) = clipboard_editor(source, true);
    clipboard_select(&mut cx, window, &[Selection::caret(at)]);
    let continued = "#. Deposit\r\n#. \r\nLast";
    let nested = "#. Deposit\r\n   #. \r\nLast";
    let next = Selection::caret(at + "\n#. ".len());
    let child = Selection::caret(next.head + 3);
    for (binding, text, selection) in [
        ("enter", continued, next),
        ("tab", nested, child),
        ("shift-tab", continued, next),
        ("cmd-z", nested, child),
        ("cmd-z", continued, next),
        ("cmd-z", source, Selection::caret(at)),
        ("cmd-shift-z", continued, next),
        ("cmd-shift-z", nested, child),
        ("cmd-shift-z", continued, next),
    ] {
        key(&mut cx, window, binding);
        check(&mut cx, window, text, selection);
    }

    let (mut cx, window) = clipboard_editor(source, false);
    clipboard_select(&mut cx, window, &[Selection::caret(at)]);
    key(&mut cx, window, "enter");
    let plain = "#. Deposit\r\n\r\nLast";
    let caret = Selection::caret(at + 1);
    check(&mut cx, window, plain, caret);
    key(&mut cx, window, "tab");
    clipboard_assert_edit(
        &mut cx,
        window,
        plain,
        &[caret],
        "#. Deposit\r\n\t\r\nLast",
        &[Selection::caret(caret.head + 1)],
    );
}

#[test]
fn typing_a_field_in_both_views_keeps_the_token_in_one_undo_group() {
    for rich in [false, true] {
        let source = "Pay .\r\nTerms";
        let before = Selection::caret(4);
        let (mut cx, window) = clipboard_editor(source, rich);
        set_fields(&mut cx, window, r#"{"buyer": "Northwind"}"#);
        clipboard_select(&mut cx, window, &[before]);
        for (input, token) in [("{{", "{{"), ("buyer", "{{buyer"), ("}}", "{{buyer}}")] {
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.replace_text_in_range(None, input, window, cx);
                })
                .unwrap();
            check(
                &mut cx,
                window,
                &format!("Pay {token}.\r\nTerms"),
                Selection::caret(before.head + token.len()),
            );
        }
        let after = "Pay {{buyer}}.\r\nTerms";
        let caret = Selection::caret(before.head + "{{buyer}}".len());
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                assert_eq!(
                    editor.viewport.as_ref().unwrap().rows[0].shaped.text(),
                    if rich {
                        "Pay Northwind."
                    } else {
                        "Pay {{buyer}}."
                    },
                );
            })
            .unwrap();
        clipboard_assert_edit(&mut cx, window, source, &[before], after, &[caret]);
    }
}

#[test]
fn rich_paste_clipboard_fixtures_keep_source_and_selection_through_undo() {
    use crate::{ClipboardRichText, RichText};

    const ROOT: &str = "Draft\r\nRecord\n";
    const BEFORE: Selection = Selection { anchor: 5, head: 0 };
    for (name, payload, expected) in [
        (
            "Word for Mac",
            ClipboardRichText(|| {
                Some(RichText::html(include_str!(
                    "../../tests/fixtures/rich-paste/word-mac.html"
                )))
            }),
            "#. **Payment** {start=5}\n   #. The buyer pays at signing. {start=2}\n   #. The seller delivers the register.\n#. Completion",
        ),
        (
            "Cocoa HTML",
            ClipboardRichText(|| {
                Some(RichText::html(include_str!(
                    "../../tests/fixtures/rich-paste/pages-style.html"
                )))
            }),
            "**Café** *amounts* and __terms__.\nSee [__the agreement__](https://example.test/terms).",
        ),
        (
            "Browser",
            ClipboardRichText(|| {
                Some(RichText::html(include_str!(
                    "../../tests/fixtures/rich-paste/browser.html"
                )))
            }),
            "## Closing\n#. Notice {start=3}\n   - *Written* only\n#. Deliver {start=7}\n   Before noon\nSee [\\[the guidance\\]](https://example.test/guidance?x=1&y=2).",
        ),
        (
            "Outlook",
            ClipboardRichText(|| {
                Some(RichText::html(include_str!(
                    "../../tests/fixtures/rich-paste/outlook-style.html"
                )))
            }),
            "**Delivery schedule**\n|= Party |= Due |\n| A\\|B Ltd | *Friday* |\n| =Total | [Email operations](mailto:ops@example.test) |\nBring the register.\nConfirm receipt.",
        ),
        (
            "Cocoa RTF without plain text or HTML",
            ClipboardRichText(|| {
                Some(RichText::Rtf(
                    include_bytes!("../../tests/fixtures/rich-paste/cocoa.rtf").to_vec(),
                ))
            }),
            "**Café** *amounts* and __terms__.\nSee [__the agreement__](https://example.test/terms).",
        ),
        (
            "Cocoa RTF list",
            ClipboardRichText(|| {
                Some(RichText::Rtf(
                    include_bytes!("../../tests/fixtures/rich-paste/cocoa-list.rtf").to_vec(),
                ))
            }),
            "#. First {start=4}\n   - Bullet\n#. Next",
        ),
        (
            "Cocoa RTF table",
            ClipboardRichText(|| {
                Some(RichText::Rtf(
                    include_bytes!("../../tests/fixtures/rich-paste/cocoa-table.rtf").to_vec(),
                ))
            }),
            "| **Party** | **Due** |\n| A\\|B Ltd | Friday |",
        ),
        (
            "Cocoa RTF mixed body and table with explicit header",
            ClipboardRichText(|| {
                Some(RichText::Rtf(
                    include_bytes!("../../tests/fixtures/rich-paste/cocoa-mixed.rtf").to_vec(),
                ))
            }),
            "Before the schedule.\n|= **Party** |= **Due** |\n| A\\|B Ltd | Friday |\nAfter the schedule.",
        ),
    ] {
        let (mut cx, window) = clipboard_editor(ROOT, true);
        cx.update(|cx| cx.set_global(payload));
        clipboard_select(&mut cx, window, &[BEFORE]);
        key(&mut cx, window, "cmd-v");
        let source = format!("{}\r\nRecord\n", expected.replace('\n', "\r\n"));
        window
            .update(&mut cx, |editor, _, _| {
                assert_eq!(String::from_utf8(editor.bytes()).unwrap(), source, "{name}");
            })
            .unwrap();
        clipboard_assert_edit(
            &mut cx,
            window,
            ROOT,
            &[BEFORE],
            &source,
            &[Selection::caret(expected.len())],
        );
    }
}

#[test]
fn rich_paste_merged_tables_keep_columns_links_and_one_undo() {
    use crate::{ClipboardRichText, RichText};
    use folio_format::Kind;

    const SOURCE: &str = "Draft\r\nRecord\n";
    const BEFORE: Selection = Selection { anchor: 5, head: 0 };
    const HTML: &str = concat!(
        "| **Payment** |< | **Due** |\n",
        "| Café Seller \\ [__Terms__](https://example.test/terms) | Fees | Friday |\n",
        "|^ | Costs | Monday |",
    );
    // The RTF reader does not tell which cells are merged downwards.
    let rtf = HTML.replace("|^", "|");
    // textutil converted a merged HTML table to RTF and exported it as Cocoa HTML.
    for (payload, pasted) in [
        (
            ClipboardRichText(|| {
                Some(RichText::html(include_str!(
                    "../../tests/fixtures/rich-paste/cocoa-merged-table.html"
                )))
            }),
            HTML,
        ),
        (
            ClipboardRichText(|| {
                Some(RichText::Rtf(
                    include_bytes!("../../tests/fixtures/rich-paste/cocoa-merged-table.rtf")
                        .to_vec(),
                ))
            }),
            rtf.as_str(),
        ),
    ] {
        let expected = format!("{}\r\nRecord\n", pasted.replace('\n', "\r\n"));
        let caret = Selection::caret(pasted.len());
        let (mut cx, window) = clipboard_editor(SOURCE, true);
        cx.update(|cx| cx.set_global(payload));
        clipboard_select(&mut cx, window, &[BEFORE]);
        action(&mut cx, window, command::Paste);
        clipboard_assert_edit(&mut cx, window, SOURCE, &[BEFORE], &expected, &[caret]);

        window
            .update(&mut cx, |editor, _, cx| {
                editor.set_formatted(None, cx);
            })
            .unwrap();
        draw(&mut cx, window);
        check(&mut cx, window, &expected, caret);
        window
            .update(&mut cx, |editor, _, cx| {
                let viewport = editor.viewport.as_ref().unwrap();
                assert!(
                    viewport
                        .rows
                        .iter()
                        .any(|row| row.shaped.text() == pasted.lines().last().unwrap())
                );
                let source = editor.bytes();
                let source = std::str::from_utf8(&source).unwrap();
                let document = folio_format::parse(source);
                let table = document.block(0).unwrap();
                assert_eq!(table.kind(), Kind::Table);
                let target = table
                    .descendants()
                    .find(|node| node.kind() == Kind::Target)
                    .unwrap();
                assert_eq!(target.text(), "https://example.test/terms");
                editor.set_formatted(Some(formatted_options(false)), cx);
            })
            .unwrap();
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let projection = editor.projection.as_ref().unwrap().borrow();
                let rows = projection
                    .blocks(0, false)
                    .into_iter()
                    .map(|block| {
                        block
                            .table
                            .unwrap()
                            .cells
                            .into_iter()
                            .map(|cell| cell.block.text)
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    rows,
                    [
                        vec!["Payment", "Due"],
                        vec!["Café Seller\nTerms", "Fees", "Friday"],
                        vec!["", "Costs", "Monday"],
                    ]
                );
            })
            .unwrap();
        check(&mut cx, window, &expected, caret);
    }
}

#[test]
fn rich_paste_in_a_table_or_at_multiple_carets_uses_the_plain_payload() {
    use crate::{ClipboardRichText, RichText};

    for (source, selections, result, after) in [
        (
            "| old | next |",
            vec![Selection { anchor: 2, head: 5 }],
            "| new | next |",
            vec![Selection::caret(5)],
        ),
        (
            "one\ntwo",
            vec![Selection::caret(3), Selection::caret(7)],
            "onenew\ntwonew",
            vec![Selection::caret(6), Selection::caret(13)],
        ),
    ] {
        let (mut cx, window) = clipboard_editor(source, true);
        cx.update(|cx| {
            cx.set_global(ClipboardRichText(|| Some(RichText::html("<b>new</b>"))));
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("new".into()));
        });
        clipboard_select(&mut cx, window, &selections);
        key(&mut cx, window, "cmd-v");
        clipboard_assert_edit(&mut cx, window, source, &selections, result, &after);
    }
}

#[test]
fn rich_paste_match_style_can_read_rtf_without_a_plain_flavor() {
    use crate::{ClipboardRichText, RichText};

    let source = "Draft\r\nRecord\n";
    let before = Selection { anchor: 5, head: 0 };
    let plain = "Café amounts and terms.\nSee the agreement.";
    for (rich, binding) in [(true, "cmd-alt-shift-v"), (false, "cmd-v")] {
        let (mut cx, window) = clipboard_editor(source, rich);
        cx.update(|cx| {
            cx.set_global(ClipboardRichText(|| {
                Some(RichText::Rtf(
                    include_bytes!("../../tests/fixtures/rich-paste/cocoa.rtf").to_vec(),
                ))
            }))
        });
        clipboard_select(&mut cx, window, &[before]);
        key(&mut cx, window, binding);
        clipboard_assert_edit(
            &mut cx,
            window,
            source,
            &[before],
            &format!("{}\r\nRecord\n", plain.replace('\n', "\r\n")),
            &[Selection::caret(plain.len())],
        );
    }
}

#[test]
fn rich_paste_keeps_literal_delimiters_and_unmapped_text_between_blocks() {
    use crate::{ClipboardRichText, RichText};

    let source = "Draft\r\nRecord\n";
    let before = Selection { anchor: 5, head: 0 };
    let (mut cx, window) = clipboard_editor(source, true);
    cx.update(|cx| {
        cx.set_global(ClipboardRichText(|| {
        Some(RichText::html(concat!(
            "<p><b>x**y</b> [from the source]</p><blockquote><p>First line</p>",
            "<p><br></p><p>Third line</p></blockquote><p><a href='relative#target'>Terms</a></p>",
        )))
    }))
    });
    clipboard_select(&mut cx, window, &[before]);
    key(&mut cx, window, "cmd-v");
    let expected =
        "**x\\*\\*y** [from the source]\nFirst line\n\nThird line\nTerms (relative#target)";
    clipboard_assert_edit(
        &mut cx,
        window,
        source,
        &[before],
        &format!("{}\r\nRecord\n", expected.replace('\n', "\r\n")),
        &[Selection::caret(expected.len())],
    );
}

/// A page break, line or contents list has no text. No edit in Rich Text may
/// join text to it, which would print its spelling.
#[test]
fn typing_and_deleting_beside_a_divider_keeps_it_whole_or_removes_it() {
    for divider in ["[page break]", "[line]", "[contents]"] {
        let source = format!("One\n{divider}\nTwo\n");
        let (line, next) = (4, 4 + divider.len() + 1);
        let typed = |cx: &mut HeadlessAppContext, window: WindowHandle<Editor>| {
            window
                .update(cx, |editor, window, cx| {
                    editor.replace_text_in_range(None, "x", window, cx)
                })
                .unwrap()
        };
        let backspace = |cx: &mut HeadlessAppContext, window: WindowHandle<Editor>| {
            action(cx, window, command::Backspace)
        };
        let delete = |cx: &mut HeadlessAppContext, window: WindowHandle<Editor>| {
            action(cx, window, command::Delete)
        };
        type Edit<'a> = &'a dyn Fn(&mut HeadlessAppContext, WindowHandle<Editor>);
        let cases: [(Selection, Edit, String, usize); 8] = [
            // Typing on the divider starts a line after it.
            (
                Selection::caret(line),
                &typed,
                format!("One\n{divider}\nx\nTwo\n"),
                next + 1,
            ),
            // Typing over the line above leaves the divider on its line.
            (
                Selection {
                    anchor: 0,
                    head: line,
                },
                &typed,
                format!("x\n{divider}\nTwo\n"),
                1,
            ),
            // From any side, deleting into the divider deletes it.
            (Selection::caret(line), &backspace, "One\nTwo\n".into(), 3),
            (Selection::caret(line), &delete, "One\nTwo\n".into(), line),
            (
                Selection::caret(next),
                &backspace,
                "One\nTwo\n".into(),
                line,
            ),
            (Selection::caret(3), &delete, "One\nTwo\n".into(), 3),
            // A selection across it takes it along.
            (
                Selection {
                    anchor: 1,
                    head: next + 1,
                },
                &delete,
                "Owo\n".into(),
                1,
            ),
            (
                Selection {
                    anchor: 0,
                    head: source.len(),
                },
                &delete,
                String::new(),
                0,
            ),
        ];
        for (before, edit, result, caret) in cases {
            let (mut cx, window) = open_formatted(&source);
            clipboard_select(&mut cx, window, &[before]);
            edit(&mut cx, window);
            clipboard_assert_edit(
                &mut cx,
                window,
                &source,
                &[before],
                &result,
                &[Selection::caret(caret)],
            );
        }
        for (pasted, inserted) in [("x", "x"), ("x\n", "x"), ("- **a**\n- b\n", "- **a**\n- b")] {
            let (mut cx, window) = open_formatted(&source);
            let before = [Selection::caret(line)];
            clipboard_select(&mut cx, window, &before);
            cx.update(|cx| {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(pasted.into()))
            });
            action(&mut cx, window, command::Paste);
            clipboard_assert_edit(
                &mut cx,
                window,
                &source,
                &before,
                &format!("One\n{divider}\n{inserted}\nTwo\n"),
                &[Selection::caret(next + inserted.len())],
            );
        }
    }
    // Composed text starts its own line too, and undoes in one step.
    let source = "One\n[line]\nTwo\n";
    for cancel in [false, true] {
        let (mut cx, window) = open_formatted(source);
        let before = [Selection::caret(4)];
        clipboard_select(&mut cx, window, &before);
        window
            .update(&mut cx, |editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, "に", Some(1..1), window, cx);
                editor.replace_and_mark_text_in_range(None, "にほ", Some(2..2), window, cx);
                assert_eq!(editor.marked_text_range(window, cx), Some(11..13));
                assert_eq!(editor.snapshot().text(), source);
                if cancel {
                    editor.replace_and_mark_text_in_range(None, "", None, window, cx);
                } else {
                    editor.replace_text_in_range(None, "日本", window, cx);
                }
            })
            .unwrap();
        if cancel {
            check(&mut cx, window, source, before[0]);
        } else {
            clipboard_assert_edit(
                &mut cx,
                window,
                source,
                &before,
                "One\n[line]\n日本\nTwo\n",
                &[Selection::caret(17)],
            );
        }
    }
    // An empty line above a divider stays when the divider goes.
    let source = "One\n\n[line]\nTwo\n";
    let (mut cx, window) = open_formatted(source);
    clipboard_select(&mut cx, window, &[Selection::caret(5)]);
    action(&mut cx, window, command::Backspace);
    clipboard_assert_edit(
        &mut cx,
        window,
        source,
        &[Selection::caret(5)],
        "One\n\nTwo\n",
        &[Selection::caret(4)],
    );
}

#[test]
fn a_line_keeps_its_marker_and_attributes_when_it_is_split_or_joined() {
    type Keys = &'static str;
    let range = |anchor, head| Selection { anchor, head };
    let cases: &[(Keys, &str, Selection, &str, usize)] = &[
        // Enter after a title leaves its label there.
        (
            "enter",
            "# Title {#a}\nNext\n",
            Selection::caret(7),
            "# Title {#a}\n\nNext\n",
            13,
        ),
        (
            "enter",
            "# **Title** {#a}",
            Selection::caret(9),
            "# **Title** {#a}\n",
            17,
        ),
        (
            "enter",
            "#. Pay {#a}\n",
            Selection::caret(6),
            "#. Pay {#a}\n#. \n",
            15,
        ),
        (
            "enter",
            "Text {#a}\n",
            Selection::caret(4),
            "Text {#a}\n\n",
            10,
        ),
        // In the middle, the label stays with the title and both halves keep
        // the alignment.
        (
            "enter",
            "# Sale terms {#a align=center}\n",
            Selection::caret(6),
            "# Sale {#a align=center}\n terms {align=center}\n",
            25,
        ),
        (
            "enter",
            "Boxed text {fill=#fff4d6  border=\"1 orange\" #a}\n",
            Selection::caret(5),
            "Boxed {fill=#fff4d6  border=\"1 orange\" #a}\n text {fill=#fff4d6 border=\"1 orange\"}\n",
            43,
        ),
        // In front of it, the title moves down whole.
        (
            "enter",
            "# Title {#a}\n",
            Selection::caret(2),
            "\n# Title {#a}\n",
            3,
        ),
        // A link becomes two.
        (
            "enter",
            "See [our site](https://a.test)\n",
            Selection::caret(8),
            "See [our](https://a.test)\n[ site](https://a.test)\n",
            27,
        ),
        // Over several lines, each end stays the line it was.
        (
            "enter",
            "# One two {#a}\nGone\n- Three four\n",
            range(5, 27),
            "# One {#a}\n-  four\n",
            13,
        ),
        (
            "enter",
            "Text {align=center}\nNext\n",
            range(0, 4),
            "\n\nNext\n",
            1,
        ),
        // A joined line keeps the first one's attributes and loses the second
        // one's marker.
        (
            "delete",
            "# One {#a}\n# Two {#b}\n",
            Selection::caret(5),
            "# OneTwo {#a}\n",
            5,
        ),
        (
            "backspace",
            "# One {#a}\n# Two {#b}\n",
            Selection::caret(13),
            "# OneTwo {#a}\n",
            5,
        ),
        (
            "delete",
            "One {align=center}\nTwo {#b}\n",
            Selection::caret(3),
            "OneTwo {align=center #b}\n",
            3,
        ),
        (
            "delete",
            "- One {color=#c00000}\nTwo {#b}\n",
            Selection::caret(5),
            "- OneTwo {color=#c00000 #b}\n",
            5,
        ),
        (
            "delete",
            "One\n#. Two {#b}\n",
            Selection::caret(3),
            "OneTwo {#b}\n",
            3,
        ),
        (
            "delete",
            "> One\n> Two\n",
            Selection::caret(5),
            "> OneTwo\n",
            5,
        ),
        // An empty line goes, and the next one stays what it is.
        (
            "delete",
            "\n# Two {#b}\n",
            Selection::caret(0),
            "# Two {#b}\n",
            2,
        ),
        // Attributes without text would be text.
        (
            "backspace",
            "P {#a}\nNext\n",
            Selection::caret(1),
            "\nNext\n",
            0,
        ),
        // Text does not join what needs a line of its own.
        (
            "delete",
            "One\n| a | b |\n",
            Selection::caret(3),
            "One\n| a | b |\n",
            3,
        ),
    ];
    for &(keys, source, before, result, caret) in cases {
        let (mut cx, window) = clipboard_editor(source, true);
        clipboard_select(&mut cx, window, &[before]);
        key(&mut cx, window, keys);
        let after = [Selection::caret(caret)];
        if source == result {
            check(&mut cx, window, source, after[0]);
        } else {
            clipboard_assert_edit(&mut cx, window, source, &[before], result, &after);
        }
    }
}

#[test]
fn lines_pasted_into_formatted_text_stand_between_its_styles() {
    let range = |anchor, head| Selection { anchor, head };
    for (source, before, result, caret) in [
        ("**Bold** end\n", range(4, 5), "**Bo**Y\nZ**d** end\n", 9),
        (
            "# Sale {#a}\n",
            Selection::caret(4),
            "# SaY {#a}\nZle\n",
            12,
        ),
        (
            "See [site](https://a.test)\nNext\n",
            range(7, 29),
            "See [si](https://a.test)Y\nZxt\n",
            27,
        ),
        ("# One\n# Two\n", range(0, 12), "Y\nZ", 3),
        ("| a | b |\nNext\n", range(2, 12), "|  |  |\nY\nZxt\n", 11),
    ] {
        let (mut cx, window) = clipboard_editor(source, true);
        cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("Y\nZ".into())));
        clipboard_select(&mut cx, window, &[before]);
        action(&mut cx, window, command::Paste);
        let after = [Selection::caret(caret)];
        clipboard_assert_edit(&mut cx, window, source, &[before], result, &after);
    }
}

/// Every key at every place beside every kind of line: no syntax may turn into
/// text, and no label may get lost when a line is split. Code is left out: Rich
/// Text shows the lines around it, where they are text.
#[test]
fn no_key_shows_the_syntax_around_the_text() {
    let kinds = [
        "# Title {#one}",
        "## Ti**tle** {#one align=center}",
        "**Bold** {#one}",
        "P {#one}",
        "Para",
        "#. Cl {#one start=4}",
        "- It",
        "- #. It {#one}",
        "> Quo",
        "Cen {align=center}",
        "",
        "# ",
        "#. ",
        "See [site](https://a.test)",
        "|= A |= B |\n| c | d |",
        "[page break]",
    ];
    let visible = |text: &str| -> String {
        let projection = crate::projection::Projection::new(text);
        (0..=projection.syntax.blocks().len())
            .flat_map(|root| projection.text_blocks(root))
            .flat_map(|block| {
                let text = block
                    .inline_blocks()
                    .map(|block| block.text[block.prefix_end..].to_owned());
                text.collect::<Vec<_>>()
            })
            .flat_map(|text| {
                text.chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let labels = |text: &str| {
        folio_format::parse(text)
            .blocks()
            .flat_map(|block| block.descendants())
            .filter(|node| node.kind() == folio_format::Kind::Label)
            .count()
    };
    for first in kinds {
        for second in ["# Next {#two}", "- Item", "Text {#two}", "| x | y |"] {
            let source = format!("{first}\n{second}\nEnd\n");
            let (mut cx, window) = open_formatted(&source);
            let places = window
                .update(&mut cx, |editor, _, _| {
                    std::iter::successors(Some(0), |&at| {
                        editor
                            .formatted_step(at, true, false)
                            .filter(|&next| next > at)
                    })
                    .collect::<Vec<_>>()
                })
                .unwrap();
            let shown = visible(&source);
            for at in places {
                for name in ["enter", "backspace", "delete"] {
                    clipboard_select(&mut cx, window, &[Selection::caret(at)]);
                    key(&mut cx, window, name);
                    let bytes = |cx: &mut HeadlessAppContext| {
                        let bytes = window.update(cx, |editor, _, _| editor.bytes()).unwrap();
                        String::from_utf8(bytes).unwrap()
                    };
                    let after = bytes(&mut cx);
                    if after == source {
                        continue;
                    }
                    let context = format!("{name} at {at}: {source:?} -> {after:?}");
                    let left = visible(&after);
                    if name == "enter" {
                        assert_eq!(left, shown, "{context}");
                        assert_eq!(labels(&after), labels(&source), "{context}");
                    } else {
                        let mut rest = shown.chars();
                        assert!(
                            left.chars().all(|ch| rest.any(|other| other == ch)),
                            "{context}"
                        );
                        assert!(
                            left.chars().count() + 1 >= shown.chars().count(),
                            "{context}"
                        );
                    }
                    action(&mut cx, window, command::Undo);
                    assert_eq!(bytes(&mut cx), source, "{context}");
                }
            }
        }
    }
}

#[test]
fn enter_on_an_empty_quoted_line_ends_the_quote() {
    for (source, caret, result) in [
        ("> One\n> \nNext\n", 8, "> One\n\nNext\n"),
        ("> ", 2, ""),
        ("- Item\n  > One\n  > \n", 19, "- Item\n  > One\n\n"),
    ] {
        let (mut cx, window) = clipboard_editor(source, true);
        let before = [Selection::caret(caret)];
        clipboard_select(&mut cx, window, &before);
        key(&mut cx, window, "enter");
        let line = source[..caret].rfind('\n').map_or(0, |at| at + 1);
        let after = [Selection::caret(line)];
        clipboard_assert_edit(&mut cx, window, source, &before, result, &after);
    }
    // Two presses after the last quoted line leave the quote.
    let (mut cx, window) = clipboard_editor("> One\n", true);
    clipboard_select(&mut cx, window, &[Selection::caret(5)]);
    key(&mut cx, window, "enter");
    check(&mut cx, window, "> One\n> \n", Selection::caret(8));
    key(&mut cx, window, "enter");
    check(&mut cx, window, "> One\n\n", Selection::caret(6));
}

#[test]
fn enter_on_an_empty_item_goes_up_a_level_before_it_ends_the_list() {
    for (source, up, ended) in [
        (
            "- One\n   - Two\n   - \n",
            "- One\n   - Two\n- \n",
            "- One\n   - Two\n\n",
        ),
        (
            "#. One\n   #. Two\n   #. \n",
            "#. One\n   #. Two\n#. \n",
            "#. One\n   #. Two\n\n",
        ),
    ] {
        let (mut cx, window) = clipboard_editor(source, true);
        let before = [Selection::caret(source.len() - 1)];
        clipboard_select(&mut cx, window, &before);
        key(&mut cx, window, "enter");
        let after = [Selection::caret(up.len() - 1)];
        clipboard_assert_edit(&mut cx, window, source, &before, up, &after);
        key(&mut cx, window, "enter");
        check(&mut cx, window, ended, Selection::caret(ended.len() - 1));
    }
}

/// The backslash that keeps a typed number plain text never shows.
#[test]
fn editing_a_typed_number_never_shows_its_backslash() {
    let range = |anchor, head| Selection { anchor, head };
    for (keys, source, before, result, caret) in [
        (
            "backspace",
            "\\1. Text\n",
            Selection::caret(4),
            "1.Text\n",
            2,
        ),
        (
            "backspace",
            "\\1. Text\n",
            Selection::caret(3),
            "1 Text\n",
            1,
        ),
        (
            "delete",
            "- A\n  \\1. Text\n",
            Selection::caret(9),
            "- A\n  1.Text\n",
            8,
        ),
        (
            "enter",
            "\\1. Text\n",
            Selection::caret(2),
            "1\n. Text\n",
            2,
        ),
        ("x", "\\1. Text\n", Selection::caret(2), "1x. Text\n", 2),
        ("x", "\\1. Text\n", range(1, 3), "x Text\n", 1),
        // It stays where the number does.
        ("x", "\\1. Text\n", Selection::caret(4), "\\1. xText\n", 5),
        ("2", "\\1. Text\n", Selection::caret(2), "\\12. Text\n", 3),
        (
            "enter",
            "\\1. Text\n",
            Selection::caret(8),
            "\\1. Text\n\n",
            9,
        ),
    ] {
        let (mut cx, window) = clipboard_editor(source, true);
        clipboard_select(&mut cx, window, &[before]);
        if keys.len() == 1 {
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.insert(keys, window, cx)
                })
                .unwrap();
        } else {
            key(&mut cx, window, keys);
        }
        let after = [Selection::caret(caret)];
        clipboard_assert_edit(&mut cx, window, source, &[before], result, &after);
    }
}

/// A line that Review shows only as deleted text is still a line: the caret
/// stops on it, and a caret after it is drawn where it is.
#[test]
fn review_keeps_the_caret_on_its_own_line() {
    use folio_format::compare::ChangeKind;

    let source = "1. One\n\n2. Three\n3. Four";
    let empty = 7;
    let below = source.find("3. Four").unwrap();
    for formatted in [false, true] {
        let (mut cx, window) = open(source.as_bytes(), 400., 300., false);
        window
            .update(&mut cx, |editor, _, cx| {
                if formatted {
                    editor.set_formatted(Some(formatted_options(false)), cx);
                }
                let mark = crate::ReviewMark {
                    range: empty..empty,
                    kind: ChangeKind::Delete,
                    deleted: Some("2. Two".into()),
                    proposed: None,
                    remove_live: false,
                    agent_proposal: None,
                };
                editor.set_review_marks(vec![mark], cx);
            })
            .unwrap();
        draw(&mut cx, window);
        let (caret, text) = window
            .update(&mut cx, |editor, _, _| {
                let viewport = editor.viewport.as_ref().unwrap();
                let caret = viewport
                    .caret_bounds(layout::Caret {
                        offset: below,
                        affinity: crate::Affinity::After,
                    })
                    .unwrap();
                let index = viewport
                    .rows
                    .iter()
                    .position(|row| row.shaped.text().contains("Four"))
                    .unwrap();
                let text = viewport.highlights(index, below..source.len(), false);
                (caret, text[0])
            })
            .unwrap();
        assert!(
            text.top() <= caret.center().y && caret.center().y <= text.bottom(),
            "formatted: {formatted}: caret {caret:?}, text {text:?}"
        );

        let start = if formatted { 3 } else { 0 };
        window
            .update(&mut cx, |editor, window, cx| {
                editor.select(
                    vec![Selection::caret(start)],
                    crate::Affinity::After,
                    false,
                    window,
                    cx,
                )
            })
            .unwrap();
        action(&mut cx, window, command::MoveDown);
        check(&mut cx, window, source, Selection::caret(empty));
        action(&mut cx, window, command::MoveUp);
        action(&mut cx, window, command::SelectDown);
        let selected = Selection {
            anchor: start,
            head: empty,
        };
        check(&mut cx, window, source, selected);
    }
}

#[test]
fn a_rich_text_copy_goes_with_its_formatting_and_a_plain_one_does_not() {
    use std::cell::RefCell;
    thread_local! {
        static WRITTEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    let source = "**Sale**\nPrice\n";
    for rich in [true, false] {
        let (mut cx, window) = clipboard_editor(source, rich);
        cx.update(|cx| {
            cx.set_global(crate::ClipboardHtml(|html| {
                WRITTEN.with_borrow_mut(|written| written.push(html.to_owned()));
            }));
        });
        clipboard_select(&mut cx, window, &[Selection { anchor: 0, head: 9 }]);
        key(&mut cx, window, "cmd-x");
        // The first paste of a cut writes the clipboard again.
        key(&mut cx, window, "cmd-v");
        let written = WRITTEN.take();
        if rich {
            assert_eq!(written.len(), 2);
            assert_eq!(written[0], written[1]);
            assert!(written[0].contains("<b>Sale</b></p><!--EndFragment-->"));
        } else {
            assert!(written.is_empty());
        }
        check(&mut cx, window, source, Selection::caret(9));
    }
}

/// The letters that Rich Text shows, each with its place and the marks around it.
fn styled_letters(source: &str) -> Vec<(usize, char, Vec<folio_format::Kind>)> {
    use folio_format::Kind;
    let projection = crate::projection::Projection::new(source);
    let mut letters = Vec::new();
    for root in 0..projection.syntax.blocks().len() {
        for block in projection.text_blocks(root) {
            for segment in &block.segments {
                for (i, ch) in block.text[segment.display.clone()].char_indices() {
                    if ch.is_whitespace() {
                        continue;
                    }
                    let at = segment.source.start + i;
                    let around = projection.syntax.block(root).unwrap().descendants();
                    let mut kinds: Vec<_> = around
                        .filter(|node| node.span().contains(&at))
                        .map(|node| node.kind())
                        .filter(|kind| {
                            matches!(
                                kind,
                                Kind::Bold | Kind::Italic | Kind::Highlight | Kind::Link
                            )
                        })
                        .collect();
                    kinds.sort_unstable_by_key(|kind| format!("{kind:?}"));
                    letters.push((at, ch, kinds));
                }
            }
        }
    }
    letters
}

#[test]
fn words_cut_through_marks_leave_no_marks_and_bring_their_own() {
    let source = "The quick **brown fox** jumps\n";
    let (mut cx, window) = clipboard_editor(source, true);
    let selected = Selection {
        anchor: 4,
        head: 21,
    };
    clipboard_select(&mut cx, window, &[selected]);
    action(&mut cx, window, command::Cut);
    let after = [Selection::caret(4)];
    clipboard_assert_edit(&mut cx, window, source, &[selected], "The  jumps\n", &after);
    action(&mut cx, window, command::Paste);
    check(&mut cx, window, source, Selection::caret(23));

    // From every place to every other, and onto a line of its own.
    for source in [
        "one **two three** four",
        "a **b *c d* e** ==f== g",
        "see [the *big* site](https://a.test) now",
        "**one** two\n*three* four",
    ] {
        let letters = styled_letters(source);
        let (mut cx, window) = clipboard_editor(&format!("{source}\n\n"), true);
        let places: Vec<_> = (0..=source.len()).collect();
        for &start in &places {
            for &end in places.iter().filter(|&&end| end > start) {
                let selected = Selection {
                    anchor: start,
                    head: end,
                };
                clipboard_select(&mut cx, window, &[selected]);
                action(&mut cx, window, command::Cut);
                let bytes = |cx: &mut HeadlessAppContext| {
                    let bytes = window.update(cx, |editor, _, _| editor.bytes()).unwrap();
                    String::from_utf8(bytes).unwrap()
                };
                let left = bytes(&mut cx);
                let look = |letters: Vec<(usize, char, Vec<_>)>| -> Vec<_> {
                    letters
                        .into_iter()
                        .map(|(_, ch, kinds)| (ch, kinds))
                        .collect()
                };
                let mut stayed = letters.clone();
                stayed.retain(|(at, ..)| !(start..end).contains(at));
                assert_eq!(
                    look(styled_letters(&left)),
                    look(stayed),
                    "{source:?} {start}..{end}: {left:?}"
                );
                action(&mut cx, window, command::Paste);
                let back = bytes(&mut cx);
                let shown = |source: &str| -> String {
                    let letters = styled_letters(source).into_iter();
                    letters.map(|(_, ch, _)| ch).collect()
                };
                assert_eq!(
                    shown(&back),
                    shown(source),
                    "{start}..{end}: {left:?} -> {back:?}"
                );
                action(&mut cx, window, command::Undo);
                clipboard_select(&mut cx, window, &[Selection::caret(left.len())]);
                action(&mut cx, window, command::Paste);
                let result = bytes(&mut cx);
                let context = format!("{source:?} {start}..{end}: {left:?} -> {result:?}");
                let sorted = |text: String| {
                    let mut letters: Vec<_> = text.chars().collect();
                    letters.sort_unstable();
                    letters
                };
                assert_eq!(sorted(shown(&result)), sorted(shown(source)), "{context}");
                action(&mut cx, window, command::Undo);
                action(&mut cx, window, command::Undo);
                assert_eq!(bytes(&mut cx), format!("{source}\n\n"), "{context}");
            }
        }
    }
}

#[test]
fn a_pasted_list_has_a_start_value_only_after_other_clauses() {
    use crate::{ClipboardRichText, RichText};
    for (source, pasted) in [
        ("Top\n", "Top\n#. One\n#. Two"),
        ("#. Top\n", "#. Top\n#. One {start=1}\n#. Two"),
    ] {
        let (mut cx, window) = clipboard_editor(source, true);
        cx.update(|cx| {
            cx.set_global(ClipboardRichText(|| {
                Some(RichText::html("<ol><li>One</li><li>Two</li></ol>"))
            }));
        });
        let before = Selection::caret(source.len());
        clipboard_select(&mut cx, window, &[before]);
        key(&mut cx, window, "cmd-v");
        let caret = Selection::caret(pasted.len());
        clipboard_assert_edit(&mut cx, window, source, &[before], pasted, &[caret]);
    }
}

#[test]
fn a_whole_text_is_as_tall_as_its_lines_and_never_scrolls() {
    let (mut cx, window) = open(b"one\ntwo\nthree\nfour\nfive\nsix", 300., 60., false);
    let heights = window
        .update(&mut cx, |editor, window, _| {
            editor.set_whole();
            let wide = editor.height_in(px(300.), window);
            let narrow = editor.height_in(px(60.), window);
            (wide, narrow)
        })
        .unwrap();
    assert!(heights.0 > px(6. * 12.) && heights.1 >= heights.0);
    draw(&mut cx, window);
    key(&mut cx, window, "cmd-down");
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            assert_eq!(editor.scroll.inset, px(0.));
            assert!(editor.take_caret_moved());
            assert!(!editor.take_caret_moved());
        })
        .unwrap();
}

#[test]
fn a_line_split_at_the_top_stays_on_the_screen() {
    let (mut cx, window) = open_formatted("Welcome\nSecond");
    for text in ["Then", "\n", "x"] {
        window
            .update(&mut cx, |editor, window, cx| {
                editor.replace_text_in_range(None, text, window, cx);
            })
            .unwrap();
        draw(&mut cx, window);
    }
    window
        .update(&mut cx, |editor, _, _| {
            let buffer = &editor.document.buffer;
            assert_eq!(buffer.text(), "Then\nxWelcome\nSecond");
            assert_eq!(editor.scroll.anchor.to_offset(buffer), 0);
        })
        .unwrap();
}

#[test]
fn a_box_holds_its_lines_and_goes_with_either_of_its_ends() {
    // The lines of backticks of code are its edges as well.
    let code = "One\n```\nIn\nMore\n```\nEnd\n";
    let source = "One\n::: box {fill=#eeeeee padding=12}\nIn\n- Item\n:::\nEnd\n";
    for source in [code, source] {
        let (mut cx, window) = open_formatted(source);
        draw(&mut cx, window);
        window
            .update(&mut cx, |editor, _, _| {
                let view = editor.viewport.clone().unwrap();
                let [frame] = view.frames().try_into().ok().unwrap();
                let middle = |row: usize| view.rows[row].text_y() + view.rows[row].height / 2.;
                assert_eq!(frame.bounds.top(), middle(1));
                assert_eq!(frame.bounds.bottom(), middle(4));
            })
            .unwrap();
    }
    let (mut cx, window) = open_formatted(source);
    draw(&mut cx, window);
    window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.clone().unwrap();
            let [frame] = view.frames().try_into().ok().unwrap();
            let top = |at: usize| {
                view.rows
                    .iter()
                    .find(|row| row.range().start == at)
                    .unwrap()
            };
            let (first, end) = (top(source.find("In").unwrap()), top(source.len() - 4));
            assert!(frame.bounds.top() < first.text_y() && first.left > frame.bounds.left());
            assert!(frame.bounds.bottom() <= end.text_y());
            assert!(first.left > top(0).left);
        })
        .unwrap();

    // What is typed on its last line comes after the box.
    let edge = source.rfind(":::").unwrap();
    let type_at = |cx: &mut HeadlessAppContext, at: usize, text: &str| {
        window
            .update(cx, |editor, window, cx| {
                editor.set_selections(vec![Selection::caret(at)], window, cx);
                editor.replace_text_in_range(None, text, window, cx);
            })
            .unwrap();
        draw(cx, window);
    };
    type_at(&mut cx, edge, "x");
    let typed = source.replace(":::\nEnd", ":::\nx\nEnd");
    check(&mut cx, window, &typed, Selection::caret(edge + 5));
    action(&mut cx, window, command::Undo);

    // Without one of its ends there is no box, so both go and the lines stay.
    for at in [source.find("In").unwrap(), source.find("End").unwrap()] {
        window
            .update(&mut cx, |editor, window, cx| {
                editor.set_selections(vec![Selection::caret(at)], window, cx);
            })
            .unwrap();
        key(&mut cx, window, "backspace");
        window
            .update(&mut cx, |editor, _, _| {
                assert_eq!(editor.bytes(), b"One\nIn\n- Item\nEnd\n");
            })
            .unwrap();
        action(&mut cx, window, command::Undo);
        check(&mut cx, window, source, Selection::caret(at));
    }
}

#[test]
fn a_box_can_be_typed() {
    let (mut cx, window) = open_formatted("One\n\n- Item\n");
    let shown = |cx: &mut HeadlessAppContext| {
        draw(cx, window);
        window
            .update(cx, |editor, _, _| {
                let view = editor.viewport.clone().unwrap();
                let lines = view.rows.iter().filter_map(|row| row.shown());
                let lines = lines.map(|(text, label)| (text.to_owned(), label.is_some()));
                (lines.collect::<Vec<_>>(), view.frames().len())
            })
            .unwrap()
    };
    let mut typed = String::from("One\n");
    window
        .update(&mut cx, |editor, window, cx| {
            editor.set_selections(vec![Selection::caret(4)], window, cx);
        })
        .unwrap();
    for line in ["::: box {fill=cloud}", "In", ":::"] {
        for one in line.chars() {
            window
                .update(&mut cx, |editor, window, cx| {
                    editor.replace_text_in_range(None, &one.to_string(), window, cx);
                })
                .unwrap();
            typed.push(one);
            let source = format!("{typed}\n- Item\n");
            check(&mut cx, window, &source, Selection::caret(typed.len()));
            // What starts or ends nothing yet is there as it is written.
            let (lines, frames) = shown(&mut cx);
            assert!(lines.iter().all(|(_, has_label)| !has_label), "{lines:?}");
            let is_box = typed.ends_with("In\n:::");
            assert_eq!(frames, usize::from(is_box));
            let first = typed.lines().nth(1).unwrap();
            assert_eq!(lines[1].0 == first, !is_box, "{lines:?}");
        }
        if line != ":::" {
            key(&mut cx, window, "enter");
            typed.push('\n');
        }
    }
}

fn open_tall(source: &str) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let (mut cx, window) = open(source.as_bytes(), 500., 2000., false);
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_formatted(Some(formatted_options(false)), cx)
        })
        .unwrap();
    draw(&mut cx, window);
    (cx, window)
}

/// What Rich Text shows is what it shows of the same text when somebody opens it, and there is a
/// box around lines exactly where the text has one.
fn check_boxes(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, said: &str) -> String {
    draw(cx, window);
    window
        .update(cx, |editor, _, _| {
            let source = String::from_utf8(editor.bytes()).unwrap();
            let view = editor.viewport.clone().unwrap();
            let shown = view.rows.iter().filter_map(|row| row.shown());
            let mut shown: Vec<_> = shown.map(|(text, _)| text.to_owned()).collect();
            shown.dedup();
            let fresh = crate::projection::Projection::new(&source);
            let blocks = fresh.syntax.blocks().len();
            let mut anew: Vec<_> = (0..blocks.max(1))
                .flat_map(|root| fresh.blocks(root, false))
                .map(|block| block.text)
                .collect();
            // The empty line after the last line ending is not in the text.
            if source.ends_with('\n') {
                anew.push(String::new());
            }
            anew.dedup();
            assert_eq!(shown, anew, "{said}: {source:?}");
            let boxes = fresh.syntax.boxes();
            let edges = boxes.iter().map(|one| [one.start.span(), one.end.span()]);
            let repeats = fresh.syntax.repeats();
            let repeats = repeats.iter().map(|one| [one.start.span(), one.end.span()]);
            let edges: Vec<_> = edges.chain(repeats).flatten().collect();
            // A line that starts no box can have a ground of its own.
            let mut braces = source.match_indices('{');
            if braces.all(|(at, _)| edges.iter().any(|edge| edge.contains(&at))) {
                assert_eq!(view.frames().len(), boxes.len(), "{said}: {source:?}");
            }
            // Nothing is hidden but the two lines of a box or a repeat.
            let mut end = 0;
            for line in source.split_inclusive('\n') {
                let at = end + line.len() - line.trim_start().len();
                end += line.len();
                let line = line.trim();
                if !line.starts_with(":::") {
                    continue;
                }
                // What is in braces is the look of a line that starts no box, and a value has its name.
                let line = line.split(['{', '}', '[', '*']).next().unwrap().trim_end();
                let is_edge = edges.iter().any(|edge| edge.contains(&at));
                let is_shown = shown.iter().any(|text| text.contains(line));
                assert!(is_edge || is_shown, "{said}: {line:?} in {source:?}");
            }
            for selection in editor.selections() {
                assert!(
                    source.is_char_boundary(selection.head),
                    "{said}: {source:?}"
                );
            }
            source
        })
        .unwrap()
}

#[test]
fn a_box_that_breaks_can_be_mended() {
    for source in [
        "One\n::: box\nIn\n:::\nEnd\n",
        "One\n::: box {fill=#fff4e3 padding=12}\nIn\n\n- Item\n:::\nEnd\n",
        "- One\n  ::: box\n  In\n  :::\n- End\n",
        "::: box\nIn\n:::",
    ] {
        let (mut cx, window) = open_tall(source);
        assert_eq!(check_boxes(&mut cx, window, "first"), source);
        let place = |cx: &mut HeadlessAppContext, at: usize| {
            window
                .update(cx, |editor, window, cx| {
                    editor.set_selections(vec![Selection::caret(at)], window, cx);
                })
                .unwrap();
        };
        let view = |cx: &mut HeadlessAppContext, rich: bool| {
            window
                .update(cx, |editor, _, cx| {
                    editor.set_formatted(rich.then(|| formatted_options(false)), cx)
                })
                .unwrap();
            draw(cx, window);
        };
        let type_text = |cx: &mut HeadlessAppContext, text: &str| {
            window
                .update(cx, |editor, window, cx| {
                    editor.replace_text_in_range(None, text, window, cx)
                })
                .unwrap();
        };
        let lines = source.match_indices(":::").flat_map(|(at, _)| {
            let len = source[at..].lines().next().unwrap().len();
            at..at + len
        });
        for at in lines {
            // One character goes in Plain Text, and comes back in Rich Text.
            view(&mut cx, false);
            place(&mut cx, at + 1);
            key(&mut cx, window, "backspace");
            let mut broken = source.to_owned();
            let gone = broken.remove(at);
            view(&mut cx, true);
            let said = format!("without {at}");
            assert_eq!(check_boxes(&mut cx, window, &said), broken);
            if folio_format::parse(&broken).boxes().is_empty() {
                place(&mut cx, at);
                type_text(&mut cx, &gone.to_string());
                assert_eq!(check_boxes(&mut cx, window, &said), source);
                action(&mut cx, window, command::Undo);
                assert_eq!(check_boxes(&mut cx, window, &said), broken);
            }
            action(&mut cx, window, command::Undo);
            assert_eq!(check_boxes(&mut cx, window, &said), source);

            // Whatever somebody does at one place, undo takes it back and redo does it again.
            for what in ["backspace", "delete", "enter", ":", " ", "x"] {
                place(&mut cx, at);
                let said = format!("{what} at {at}");
                match what {
                    ":" | " " | "x" => type_text(&mut cx, what),
                    _ => key(&mut cx, window, what),
                }
                let after = check_boxes(&mut cx, window, &said);
                if after != source {
                    action(&mut cx, window, command::Undo);
                    assert_eq!(check_boxes(&mut cx, window, &said), source, "{said}");
                    action(&mut cx, window, command::Redo);
                    assert_eq!(check_boxes(&mut cx, window, &said), after, "{said}");
                    action(&mut cx, window, command::Undo);
                }
            }
        }
    }
}

#[test]
fn editing_beside_a_box_in_an_item_leaves_the_rest() {
    let source = "- One\n  ::: box\n  In\n  :::\n  After\n- End\n";
    let head = source.find(":::").unwrap();
    let foot = source.rfind(":::").unwrap();
    let after = source.find("After").unwrap();
    let edited = |selection: Selection,
                  edit: &dyn Fn(&mut HeadlessAppContext, WindowHandle<Editor>)| {
        let (mut cx, window) = open_tall(source);
        clipboard_select(&mut cx, window, &[selection]);
        edit(&mut cx, window);
        check_boxes(&mut cx, window, "beside")
    };
    let backspace = |cx: &mut HeadlessAppContext, window| key(cx, window, "backspace");
    let word = Selection {
        anchor: after,
        head: after + 3,
    };
    assert_eq!(edited(word, &backspace), source.replace("After", "er"));
    // Without one of its lines there is no box, and nothing else goes.
    let open = "- One\n  In\n  After\n- End\n";
    assert_eq!(edited(Selection::caret(head), &backspace), open);
    assert_eq!(edited(Selection::caret(foot), &backspace), open);
    // What is written or pasted on an edge is a line of the item too.
    let write = |cx: &mut HeadlessAppContext, window: WindowHandle<Editor>| {
        let write = |editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            editor.replace_text_in_range(None, "x", window, cx)
        };
        window.update(cx, write).unwrap();
    };
    let written = source.replacen("box\n", "box\n  x\n", 1);
    assert_eq!(edited(Selection::caret(head), &write), written);
    let paste = |cx: &mut HeadlessAppContext, window| {
        cx.update(|cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("x\n*y*z".into()))
        });
        action(cx, window, command::Paste);
    };
    let pasted = source.replacen("box\n", "box\n  x\n  *y*z\n", 1);
    assert_eq!(
        edited(Selection::caret(head), &paste).replace('\\', ""),
        pasted
    );
}

#[test]
fn boxes_stay_right_whatever_is_edited() {
    use folio_format::commands::{self, BlockStyle, Direction, InlineStyle};
    use proptest::prelude::*;
    let sources = [
        "One\n::: box {fill=cloud}\nIn\n- Item\n:::\nEnd\n",
        "::: box\nIn\n:::\n::: box\nAlso\n:::",
        "- One\n  ::: box\n  In\n  :::\n  After\n  [page break]\n  Last\n- End\n",
        "::: for each s in Sellers\n::: box\n[[s.Name]]\n:::\n:::\nEnd\n",
    ];
    let step = (
        0..24usize,
        any::<prop::sample::Index>(),
        any::<prop::sample::Index>(),
    );
    let steps = (0..sources.len(), proptest::collection::vec(step, 1..14));
    let config = ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let mut runner = proptest::test_runner::TestRunner::new(config);
    let run = |(source, steps): (
        usize,
        Vec<(usize, prop::sample::Index, prop::sample::Index)>,
    )| {
        let (mut cx, window) = open_tall(sources[source]);
        let cx = &mut cx;
        let mut before = check_boxes(cx, window, "start");
        for (kind, from, to) in &steps {
            let touched = window
                .update(cx, |editor, window, cx| {
                    let places: Vec<_> = (0..=before.len())
                        .filter(|at| before.is_char_boundary(*at))
                        .collect();
                    let (anchor, head) = (*from.get(&places), *to.get(&places));
                    // Mostly a caret, and at times some text.
                    let head = if kind % 3 == 0 { head } else { anchor };
                    editor.set_selections(vec![Selection { anchor, head }], window, cx);
                    editor.selections()[0].range()
                })
                .unwrap();
            let said = format!("{steps:?}");
            let words = [":", ":::", "::: box", " ", "x", "{", "box", "}"];
            match kind {
                0 | 1 => key(cx, window, "backspace"),
                2 | 3 => key(cx, window, "delete"),
                4 | 5 => key(cx, window, "enter"),
                14 => action(cx, window, command::Cut),
                15 => action(cx, window, command::Copy),
                16 | 17 => action(cx, window, command::Paste),
                18.. => window
                    .update(cx, |editor, window, cx| {
                        let on = editor.formatting_selections();
                        let change = {
                            let projection = editor.projection.as_ref().unwrap().borrow();
                            let doc = &projection.syntax;
                            match kind {
                                18 | 19 => commands::toggle_box(doc, on[0]),
                                20 => commands::toggle_inline(doc, &on, InlineStyle::Bold),
                                21 => commands::move_block(doc, &on, Direction::Up),
                                22 => commands::move_block(doc, &on, Direction::Down),
                                _ => commands::toggle_list(doc, &on, BlockStyle::Bullet),
                            }
                        };
                        editor.apply_format_change(change, window, cx);
                    })
                    .unwrap(),
                kind => window
                    .update(cx, |editor, window, cx| {
                        editor.replace_text_in_range(None, words[kind - 6], window, cx)
                    })
                    .unwrap(),
            }
            let after = check_boxes(cx, window, &said);
            if *kind < 14 {
                // What is not beside the selection stays, but for the other line of a box.
                let row = |at: usize| before[..at].matches('\n').count();
                let written = |line: &&str| !line.contains(":::");
                let above = before.lines().take(row(touched.start).saturating_sub(1));
                let below = before.lines().skip(row(touched.end) + 2);
                let above: Vec<_> = above.filter(written).collect();
                let below: Vec<_> = below.filter(written).collect();
                let lines: Vec<_> = after.lines().filter(written).collect();
                assert!(
                    lines.starts_with(&above) && lines.ends_with(&below),
                    "{said}: {touched:?} {before:?} {after:?}"
                );
            }
            if after != before {
                action(cx, window, command::Undo);
                assert_eq!(check_boxes(cx, window, &said), before, "{said}");
                action(cx, window, command::Redo);
                assert_eq!(check_boxes(cx, window, &said), after, "{said}");
            }
            before = after;
        }
        Ok(())
    };
    runner.run(&steps, run).unwrap();
}

#[test]
fn a_repeat_shows_what_it_makes_below_its_lines() {
    let source = "One\n::: for each s in Sellers\nBy [[s.Name]]\n\n:::\nEnd\n";
    let (mut cx, window) = open_formatted(source);
    let lists = |names: &[&str]| {
        let records = folio_format::Records {
            names: vec!["Name".to_owned()],
            rows: names.iter().map(|name| vec![name.to_string()]).collect(),
        };
        Arc::new([("Sellers".to_owned(), records)].into_iter().collect())
    };
    let show = |cx: &mut HeadlessAppContext, names: &[&str]| {
        let lists = lists(names);
        window
            .update(cx, |editor, _, cx| {
                let numbered = folio_format::NumberedLines::of(&folio_format::parse(source));
                editor.number_lines(numbered, cx);
                editor.set_records(lists, cx);
            })
            .unwrap();
        draw(cx, window);
    };
    let labels = |cx: &mut HeadlessAppContext| {
        window
            .update(cx, |editor, window, _| {
                let view = editor.viewport.clone().unwrap();
                let all = view.results(window);
                let labels = all
                    .iter()
                    .flat_map(|results| results.labels(&editor.numbered));
                labels.collect::<Vec<_>>()
            })
            .unwrap()
    };
    show(&mut cx, &["Ada", "Bo"]);
    assert_eq!(labels(&mut cx), ["2-1", "2-2", "2-3", "2-4"]);

    // The name of the second seller is where the name of the column is written.
    window
        .update(&mut cx, |editor, window, cx| {
            let view = editor.viewport.clone().unwrap();
            let at = view.results(window)[0].place_of("By Bo", 4).unwrap();
            let event = MouseDownEvent {
                position: at,
                click_count: 1,
                ..Default::default()
            };
            editor.mouse_down(&event, window, cx);
            let written = source.find("[[s.Name]]").unwrap();
            assert_eq!(editor.selections(), [Selection::caret(written)]);
        })
        .unwrap();

    // What somebody hides stays hidden while the text around it changes.
    let start = source.find(":::").unwrap();
    window
        .update(&mut cx, |editor, window, cx| {
            editor.toggle_results(start, cx);
            editor.replace_ranges(&[0..3], "Before", crate::EditKind::Command, window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    assert!(labels(&mut cx).is_empty());
    window
        .update(&mut cx, |editor, _, cx| {
            editor.toggle_results(start + 3, cx)
        })
        .unwrap();
    draw(&mut cx, window);
    assert_eq!(labels(&mut cx).len(), 4);
    show(&mut cx, &[]);
    assert!(labels(&mut cx).is_empty());
}

/// Arabic and Hebrew: each row starts on the right and breaks between words, a row keeps the
/// direction of its line, and an arrow goes where it points.
#[test]
fn lines_read_from_right_to_left_stand_on_the_right() {
    let source = "هذا العقد مبرم بين الطرف الأول شركة Synergy Inc والطرف الثاني أحمد.\nThe word for a contract, which all of us here know well, is عقد in Arabic.\n- הסעיף הראשון ארוך מספיק כדי להגיע לשורה השנייה\nعقد {align=left}\n";
    let (mut cx, window) = open(source.as_bytes(), 330., 600., false);
    window
        .update(&mut cx, |editor, _, cx| {
            editor.set_formatted(Some(formatted_options(false)), cx)
        })
        .unwrap();
    draw(&mut cx, window);
    let second = window
        .update(&mut cx, |editor, _, _| {
            let view = editor.viewport.as_ref().unwrap();
            let left = view.layout.text_left;
            let right = left + view.layout.figure_column();
            let mut wrapped = 0;
            for row in &view.rows {
                let range = row.range();
                let ends = |at: usize| {
                    at == 0 || source[..at].ends_with([' ', '\n']) || source[at..].starts_with('\n')
                };
                assert!(ends(range.start) && ends(range.end), "{range:?}");
                let text = row.shaped.text();
                let end = row.left + row.shaped.width();
                assert!(row.left >= left - px(1.) && end <= right + px(1.), "{text}");
                wrapped += usize::from(!row.is_first());
                match row.source_row() {
                    0 => assert!((end - right).abs() < px(1.), "{text}"),
                    1 | 3 => assert_eq!(row.left, left, "{text}"),
                    2 if row.is_first() => assert!((end - right).abs() < px(1.), "{text}"),
                    // Under the words of the item, not under its bullet.
                    2 => assert!(end < right - px(5.), "{text}"),
                    _ => {}
                }
            }
            assert!(wrapped >= 3);
            // The end of the English line is on the right, also if a row starts in Arabic.
            let last = view.rows.iter().rposition(|row| row.source_row() == 1);
            let end = point(right, view.y(last.unwrap()) + px(8.));
            assert!(source[view.hit(end).offset..].starts_with('\n'));
            source.char_indices().nth(1).unwrap().0
        })
        .unwrap();
    key(&mut cx, window, "left");
    check(&mut cx, window, source, Selection::caret(second));
    key(&mut cx, window, "right");
    check(&mut cx, window, source, Selection::caret(0));
}
