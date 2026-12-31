use gpui_kit::{ClipboardItem, ModifiersChangedEvent};
use proptest::prelude::*;

use super::*;
use crate::{Drag, text_drag};

struct Gesture {
    cx: HeadlessAppContext,
    window: WindowHandle<Editor>,
}

impl Gesture {
    fn open(source: &str, rich: bool, capture: bool) -> Self {
        let height = if capture { 247. } else { 300. };
        let (mut cx, window) = open(source.as_bytes(), 620., height, capture);
        window
            .update(&mut cx, |editor, _, cx| {
                editor.set_formatted(rich.then(|| formatted_options(false)), cx);
                editor.set_appearance(
                    crate::EditorAppearance {
                        line_numbers: true,
                        page: Some(crate::PageStyle {
                            trailing: false,
                            margin: px(20.),
                            desk: px(0.),
                            text_inset: crate::layout::PAGE_TEXT_INSET,
                            radius: px(8.),
                            background: gpui_kit::white(),
                        }),
                        ..Default::default()
                    },
                    cx,
                );
            })
            .unwrap();
        draw(&mut cx, window);
        Self { cx, window }
    }

    fn inspect<R>(&mut self, f: impl FnOnce(&Editor) -> R) -> R {
        self.window
            .update(&mut self.cx, |editor, _, _| f(editor))
            .unwrap()
    }

    fn select(&mut self, selections: &[Selection]) {
        clipboard_select(&mut self.cx, self.window, selections);
        draw(&mut self.cx, self.window);
    }

    fn check(&mut self, source: &str, selections: &[Selection]) {
        self.inspect(|editor| {
            assert_eq!(String::from_utf8(editor.bytes()).unwrap(), source);
            assert_eq!(editor.selections(), selections);
        });
    }

    fn history(&mut self, before: (&str, &[Selection]), after: (&str, &[Selection])) {
        clipboard_assert_edit(
            &mut self.cx,
            self.window,
            before.0,
            before.1,
            after.0,
            after.1,
        );
    }

    fn selection_point(&mut self, selection: Selection) -> Point<Pixels> {
        self.inspect(|editor| {
            let view = editor.viewport.as_ref().unwrap();
            (0..view.rows.len())
                .find_map(|i| {
                    view.highlights(i, selection.range(), true)
                        .first()
                        .map(Bounds::center)
                })
                .expect("visible selection")
        })
    }

    fn caret_point(&mut self, offset: usize) -> Point<Pixels> {
        self.inspect(|editor| {
            let view = editor.viewport.as_ref().unwrap();
            let rect = view
                .caret_bounds(layout::Caret {
                    offset,
                    affinity: crate::Affinity::After,
                })
                .expect("visible caret");
            let position = point(rect.left(), rect.center().y);
            assert_eq!(view.hit(position).offset, offset);
            position
        })
    }

    fn cross_threshold(&mut self, start: Point<Pixels>) -> Point<Pixels> {
        drag_mouse_down(&mut self.cx, self.window, start);
        for distance in [0., 3., 6.] {
            if distance > 0. {
                drag_mouse_move(
                    &mut self.cx,
                    self.window,
                    start + point(px(distance), px(0.)),
                );
            }
            draw(&mut self.cx, self.window);
            self.inspect(|editor| {
                assert!(matches!(&editor.drag, Some(Drag::Text(_))));
                assert_eq!(editor.active_text_drag().is_some(), distance > 4.);
            });
        }
        start + point(px(6.), px(0.))
    }

    fn move_to(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let delta = to - from;
        let distance = f32::from(delta.x).hypot(f32::from(delta.y));
        if distance == 0. {
            return;
        }
        for step in
            (1..=(distance / 3.).ceil() as u32).map(|step| (step as f32 * 3. / distance).min(1.))
        {
            let position = from + point(delta.x * step, delta.y * step);
            drag_mouse_move(&mut self.cx, self.window, position);
            draw(&mut self.cx, self.window);
        }
    }

    fn drag_to(&mut self, selection: Selection, at: Point<Pixels>) {
        let start = self.selection_point(selection);
        let crossed = self.cross_threshold(start);
        self.move_to(crossed, at);
    }

    fn expect_drop(&mut self, point: Point<Pixels>, offset: Option<usize>, copy: bool) {
        self.inspect(|editor| {
            let drag = editor.active_text_drag().expect("active text drag");
            let view = editor.viewport.as_ref().unwrap();
            let target = editor.text_drop_target(drag, view, point, copy);
            assert_eq!(target.map(|(caret, _)| caret.offset), offset);
        });
    }

    fn release(&mut self, at: Point<Pixels>, modifiers: Modifiers) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position: at,
                        button: MouseButton::Left,
                        click_count: 1,
                        modifiers,
                    }),
                    cx,
                );
            })
            .unwrap();
        draw(&mut self.cx, self.window);
        self.inspect(|editor| assert!(editor.drag.is_none()));
    }
}

fn selection(start: usize, end: usize) -> Selection {
    Selection {
        anchor: start,
        head: end,
    }
}

fn find(source: &str, value: &str) -> Selection {
    let start = source.find(value).unwrap();
    selection(start, start + value.len())
}

#[test]
fn stepped_text_drag_moves_words_within_and_across_lines() {
    for rich in [false, true] {
        for (source, fragment, destination, result) in [
            ("north café east", "café", "north", "cafénorth  east"),
            (
                "take this word\nLeave it here",
                "this ",
                "it here",
                "take word\nLeave this it here",
            ),
        ] {
            let range = find(source, fragment).range();
            let before = selection(range.end, range.start);
            let target = source.find(destination).unwrap();
            let mut gesture = Gesture::open(source, rich, false);
            gesture.select(&[before]);
            let at = gesture.caret_point(target);
            gesture.drag_to(before, at);
            gesture.expect_drop(at, Some(target), false);
            gesture.check(source, &[before]);
            gesture.release(at, Modifiers::default());
            gesture.history((source, &[before]), (result, &[find(result, fragment)]));
        }
    }
}

#[test]
fn stepped_text_drag_takes_whole_marks_and_leaves_none() {
    let source = "The quick **brown fox** jumps **over it** now";
    for (words, to, result, moved) in [
        (
            "quick **brown fox",
            "now",
            "The  jumps **over it** quick **brown fox**now",
            "quick **brown fox**",
        ),
        (
            "quick **brown",
            "it",
            "The  **fox** jumps **over quick brownit** now",
            "quick brown",
        ),
    ] {
        let range = find(source, words).range();
        let before = selection(range.end, range.start);
        let target = source.find(to).unwrap();
        let mut gesture = Gesture::open(source, true, false);
        gesture.select(&[before]);
        let at = gesture.caret_point(target);
        gesture.drag_to(before, at);
        gesture.release(at, Modifiers::default());
        gesture.history((source, &[before]), (result, &[find(result, moved)]));
    }
}

#[test]
fn stepped_text_drag_moves_rich_structure_and_uses_the_destination_line_ending() {
    let fragment = "## Delivery\nThe parties agree to deliver the **records**.\n";
    let title = "## Agreement\n";
    let prefix = "The agreement starts here.\n";
    let suffix = "## Signatures\nThe parties sign below.\n";
    let normalized = format!("{title}{prefix}{fragment}{suffix}");
    let moved = format!("{title}{fragment}{prefix}{suffix}");
    let before = find(&normalized, fragment);
    let after = find(&moved, fragment);
    let capture = std::env::var_os("FOLIO_TEXT_DRAG_CAPTURE");
    for (rich, mode) in [
        (true, "crlf"),
        (false, "crlf"),
        (true, "mixed"),
        (false, "mixed"),
    ] {
        let (source, result) = if mode == "crlf" {
            (
                format!("\u{feff}{}", normalized.replace('\n', "\r\n")),
                format!("\u{feff}{}", moved.replace('\n', "\r\n")),
            )
        } else {
            let suffix = suffix.replace('\n', "\r\n");
            (
                format!("{title}{prefix}{}{suffix}", fragment.replace('\n', "\r\n")),
                format!("{title}{fragment}{prefix}{suffix}"),
            )
        };
        let capture = capture.as_ref().filter(|_| rich && mode == "crlf");
        let mut gesture = Gesture::open(&source, rich, capture.is_some());
        gesture.select(&[before]);
        let at = gesture.caret_point(title.len());
        gesture.drag_to(before, at);
        gesture.expect_drop(at, Some(title.len()), false);
        gesture.check(&source, &[before]);
        if let Some(path) = capture {
            let image = gesture
                .cx
                .capture_screenshot(gesture.window.into())
                .unwrap();
            image.save(std::path::Path::new(path)).unwrap();
        }
        gesture.release(at, Modifiers::default());
        gesture.history((&source, &[before]), (&result, &[after]));
    }
}

#[test]
fn stepped_text_drag_moves_anchors_and_copies_with_rewritten_references() {
    let fragment = "## Terms {#terms}\nSee [](#terms).\n";
    let suffix = "## Reserved {#terms-2}\nOutside [](#terms).\n";
    let source = format!("Destination\n{fragment}{suffix}");
    let before = find(&source, fragment);
    for rich in [false, true] {
        for copy in [false, true] {
            let mut gesture = Gesture::open(&source, rich, false);
            let marker = "Folio clipboard sentinel";
            gesture
                .cx
                .update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(marker.into())));
            gesture.select(&[before]);
            let at = gesture.caret_point(0);
            gesture.drag_to(before, at);
            gesture.expect_drop(at, Some(0), false);
            let modifiers = if copy {
                // The platform's copy modifier: Option on the Mac, Ctrl on Windows.
                Modifiers {
                    alt: !cfg!(target_os = "windows"),
                    control: cfg!(target_os = "windows"),
                    ..Default::default()
                }
            } else {
                Modifiers::default()
            };
            if copy {
                gesture
                    .cx
                    .update_window(gesture.window.into(), |_, window, cx| {
                        window.dispatch_event(
                            PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                                modifiers,
                                ..Default::default()
                            }),
                            cx,
                        );
                        assert!(text_drag::copy_modifier(window.modifiers()));
                    })
                    .unwrap();
                draw(&mut gesture.cx, gesture.window);
                gesture.expect_drop(at, Some(0), true);
                assert_eq!(
                    text_drag::cursor(true, true),
                    gpui_kit::CursorStyle::DragCopy
                );
            }
            gesture.check(&source, &[before]);
            gesture.release(at, modifiers);
            let (result, insertion) = if copy {
                let insertion = fragment.replace("#terms", "#terms-3");
                (format!("{insertion}{source}"), insertion)
            } else {
                (
                    format!("{fragment}Destination\n{suffix}"),
                    fragment.to_owned(),
                )
            };
            gesture.history(
                (&source, &[before]),
                (&result, &[selection(0, insertion.len())]),
            );
            gesture.cx.update(|cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().as_deref(),
                    Some(marker)
                );
            });
        }
    }
}

#[test]
fn stepped_text_drag_carries_every_fragment_in_selection_priority_order() {
    let source = "alpha beta gamma\nDelta";
    let before = [find(source, "gamma"), find(source, "alpha")];
    let result = " beta \nDeltagamma\nalpha";
    let after = [find(result, "gamma\nalpha")];
    for rich in [false, true] {
        let mut gesture = Gesture::open(source, rich, false);
        gesture.select(&before);
        let at = gesture.caret_point(source.len());
        gesture.drag_to(before[1], at);
        gesture.expect_drop(at, Some(source.len()), false);
        gesture.check(source, &before);
        gesture.release(at, Modifiers::default());
        gesture.history((source, &before), (result, &after));
    }
}

#[test]
fn stepped_text_drag_snaps_a_whole_line_fragment_to_the_start_of_the_destination_line() {
    let source = "alpha nice\nBeta stays\nLast";
    let before = [find(source, "alpha"), Selection::caret(7)];
    let result = "Beta stays\nalpha nice\nLast";
    let after = [find(result, "alpha nice\n")];
    for rich in [false, true] {
        let mut gesture = Gesture::open(source, rich, false);
        gesture.select(&before);
        let last = source.find("Last").unwrap();
        let at = gesture.caret_point(last + 2);
        gesture.drag_to(before[0], at);
        gesture.expect_drop(at, Some(last), false);
        gesture.check(source, &before);
        gesture.release(at, Modifiers::default());
        gesture.history((source, &before), (result, &after));
    }
}

#[test]
fn stepped_text_drag_into_a_rich_cell_uses_folio_paste_rules() {
    let source = "Move \\| here\n\n|= Item |= Notes |\n| Box | Ready |\n";
    let result = "Move  here\n\n|= Item |= Notes |\n| Box | Re\\|ady |\n";
    for fragment in ["Move \\| here\n", "\\|"] {
        let before = [find(source, fragment)];
        let drop = source.find("Ready").unwrap() + 2;
        let mut gesture = Gesture::open(source, true, false);
        gesture.select(&before);
        let at = gesture.caret_point(drop);
        gesture.drag_to(before[0], at);
        gesture.check(source, &before);
        gesture.release(at, Modifiers::default());
        if fragment.ends_with('\n') {
            // A whole line becomes text of the cell, not a new line in it.
            let result = "\n|= Item |= Notes |\n| Box | ReMove \\| heready |\n";
            let moved = [find(result, "Move \\| here")];
            gesture.history((source, &before), (result, &moved));
        } else {
            gesture.history((source, &before), (result, &[find(result, "\\|")]));
        }
    }
}

#[test]
fn stepped_text_drag_cancels_on_selection_edges_escape_and_outside_release() {
    let source = "north south east\nAnother line";
    let before = [find(source, "south")];
    for rich in [false, true] {
        let mut gesture = Gesture::open(source, rich, false);
        gesture.select(&before);
        for target in [6, 8, 11] {
            let at = gesture.caret_point(target);
            gesture.drag_to(before[0], at);
            gesture.expect_drop(at, None, false);
            gesture.expect_drop(at, None, true);
            gesture.release(at, Modifiers::default());
            gesture.history((source, &before), (source, &before));
        }

        let at = gesture.caret_point(0);
        gesture.drag_to(before[0], at);
        gesture.expect_drop(at, Some(0), false);
        key(&mut gesture.cx, gesture.window, "escape");
        gesture.inspect(|editor| assert!(editor.drag.is_none()));
        gesture.release(at, Modifiers::default());
        gesture.history((source, &before), (source, &before));

        let outside = point(
            at.x,
            gesture.inspect(|editor| editor.visible_bounds.bottom()) + px(6.),
        );
        gesture.drag_to(before[0], outside);
        gesture.expect_drop(outside, None, false);
        gesture.release(outside, Modifiers::default());
        gesture.history((source, &before), (source, &before));
    }
}

#[test]
fn stepped_text_drag_distinguishes_a_click_and_an_ordinary_selection_drag() {
    let source = "north south east\nAnother line";
    let before = [find(source, "south")];
    for rich in [false, true] {
        let mut gesture = Gesture::open(source, rich, false);
        gesture.select(&before);
        let start = gesture.caret_point(8);
        drag_mouse_down(&mut gesture.cx, gesture.window, start);
        let jitter = start + point(px(3.), px(0.));
        drag_mouse_move(&mut gesture.cx, gesture.window, jitter);
        gesture.check(source, &before);
        gesture.inspect(|editor| assert!(editor.active_text_drag().is_none()));
        gesture.release(jitter, Modifiers::default());
        let caret = [Selection::caret(8)];
        gesture.history((source, &caret), (source, &caret));

        gesture.select(&before);
        let start = gesture.caret_point(0);
        let end = gesture.caret_point(5);
        drag_mouse_down(&mut gesture.cx, gesture.window, start);
        gesture.inspect(|editor| assert!(matches!(editor.drag, Some(Drag::Selection { .. }))));
        gesture.move_to(start, end);
        gesture.release(end, Modifiers::default());
        let extended = [selection(0, 5)];
        gesture.history((source, &extended), (source, &extended));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn stepped_text_drag_random_move_preserves_bytes_and_has_exact_undo(
        lines in proptest::collection::vec("[a-zéü ]{1,15}", 1..5),
        first in any::<usize>(),
        last in any::<usize>(),
        drop in any::<usize>(),
        crlf in any::<bool>(),
        bom in any::<bool>(),
    ) {
        let source = lines.join("\n");
        let boundaries: Vec<_> = source.char_indices().map(|(at, _)| at)
            .chain(std::iter::once(source.len())).collect();
        let at_boundary = |i| boundaries[i % boundaries.len()];
        let mut offsets = [at_boundary(first), at_boundary(last)];
        offsets.sort_unstable();
        let [start, end] = offsets;
        prop_assume!(start < end);
        let drop = at_boundary(drop);
        let before = [selection(start, end)];
        let serialize = |text: &str| {
            let body = if crlf { text.replace('\n', "\r\n") } else { text.to_owned() };
            if bom { format!("\u{feff}{body}") } else { body }
        };
        let raw_source = serialize(&source);
        let mut gesture = Gesture::open(&raw_source, false, false);
        gesture.select(&before);
        let at = gesture.caret_point(drop);
        gesture.drag_to(before[0], at);
        let valid = !(start..=end).contains(&drop);
        gesture.expect_drop(at, valid.then_some(drop), false);
        gesture.check(&raw_source, &before);
        gesture.release(at, Modifiers::default());
        let fragment = &source[start..end];
        let (expected, after) = if drop < start {
            let expected = [&source[..drop], fragment, &source[drop..start], &source[end..]].concat();
            (expected, [selection(drop, drop + fragment.len())])
        } else if drop > end {
            let expected = [&source[..start], &source[end..drop], fragment, &source[drop..]].concat();
            (expected, [selection(drop - fragment.len(), drop)])
        } else {
            (source.clone(), before)
        };
        let mut original = raw_source.as_bytes().to_vec();
        let mut actual = gesture.inspect(Editor::bytes);
        original.sort_unstable();
        actual.sort_unstable();
        prop_assert_eq!(actual, original);
        let expected = serialize(&expected);
        let parsed = folio_format::parse(&expected);
        prop_assert_eq!(
            parsed.blocks().map(|block| block.text()).collect::<String>(),
            expected.as_str()
        );
        gesture.history((&raw_source, &before), (&expected, &after));
    }
}
