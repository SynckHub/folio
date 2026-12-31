use gpui_kit::{
    AnyWindowHandle, App, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PinchEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent,
    base::ScrollbarHandle, point, px, size,
};

use super::{keyboard_paths::editor_focused, *};
use crate::{document_view::DocumentView, metrics, output::Place};
use folio_format::Cover;

/// Draw, lay out and draw again until the pages show the text as it is.
fn settle(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..5 {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }
}

struct Beside {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    path: PathBuf,
    directory: tempfile::TempDir,
}

/// Numbered lines, each long enough to be found on its own.
fn lines(count: usize) -> String {
    (1..=count)
        .map(|line| format!("Line {line:03} of the agreement.\n"))
        .collect()
}

impl Beside {
    fn open(cx: &mut TestAppContext, source: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
        Self::open_path(cx, directory, path)
    }

    fn open_path(cx: &mut TestAppContext, directory: tempfile::TempDir, path: PathBuf) -> Self {
        let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
        open_document(cx, window, &workspace, &path);
        cx.dispatch_action(window, commands::ToggleOutput);
        settle(cx, window);
        Self {
            window,
            workspace,
            path,
            directory,
        }
    }

    fn view<R>(&self, cx: &TestAppContext, read: impl FnOnce(&DocumentView, &App) -> R) -> R {
        cx.read(|cx| read(self.workspace.read(cx).tabs.active().unwrap().read(cx), cx))
    }

    fn place(&self, cx: &TestAppContext) -> Option<Place> {
        self.view(cx, |view, cx| view.output_place(cx))
    }

    fn caret(&self, cx: &TestAppContext) -> usize {
        self.view(cx, |view, cx| view.editor.read(cx).selections()[0].head)
    }

    fn set_caret(&self, cx: &mut TestAppContext, offset: usize) {
        let editor = self.view(cx, |view, _| view.editor.clone());
        cx.update_window(self.window, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![Selection::caret(offset)], window, cx)
            });
        })
        .unwrap();
        settle(cx, self.window);
    }

    fn printed(&self, cx: &TestAppContext) -> String {
        self.view(cx, |view, _| {
            let layout = &view.output.shown.as_ref().unwrap().layout;
            (0..layout.page_count())
                .flat_map(|page| layout.lines(page))
                .map(|line| line.text.clone() + "\n")
                .collect()
        })
    }

    fn bounds(&self, cx: &mut TestAppContext, id: &'static str) -> Bounds<Pixels> {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds()
        })
        .unwrap()
    }

    /// Where some printed text is in the window, a quarter into a character.
    fn find(&self, cx: &mut TestAppContext, text: &str, character: usize) -> Option<Point<Pixels>> {
        let (page, x, y, width) = self.view(cx, |view, _| {
            let layout = view.output.shown.as_ref().unwrap().layout.clone();
            (0..layout.page_count())
                .flat_map(|page| layout.lines(page).iter().map(move |line| (page, line)))
                .find_map(|(page, line)| {
                    let at = line.text.find(text)?;
                    let at = line.text[..at].chars().count() + character;
                    let cluster = &line.clusters[at];
                    Some((
                        page,
                        cluster.left + (cluster.right - cluster.left) / 4.,
                        line.bounds.top + line.bounds.height / 2.,
                        layout.page_size(page).0,
                    ))
                })
                .expect("printed text")
        });
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let page = window.try_find(("print-page", page))?.bounds();
            let scale = f32::from(page.size.width) / width;
            Some(page.origin + point(px(x * scale), px(y * scale)))
        })
        .unwrap()
    }

    /// How far down the output some printed text is, where it can be seen.
    fn seen(&self, cx: &mut TestAppContext, text: &str) -> Option<f32> {
        let pane = self.bounds(cx, "output-pane");
        let at = self.find(cx, text, 0)?;
        let down = (at.y - pane.top()) / pane.size.height;
        (0. ..=1.).contains(&down).then_some(down)
    }

    fn send(&self, cx: &mut TestAppContext, event: PlatformInput) {
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_event(event, cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn wheel(&self, cx: &mut TestAppContext, position: Point<Pixels>, dy: f32) {
        self.send(
            cx,
            PlatformInput::Scroll(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            }),
        );
        settle(cx, self.window);
    }

    fn double_click(&self, cx: &mut TestAppContext, position: Point<Pixels>) {
        for click_count in [1, 2] {
            self.send(
                cx,
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count,
                    first_mouse: false,
                }),
            );
            self.send(
                cx,
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count,
                }),
            );
        }
        settle(cx, self.window);
    }
}

#[gpui_kit::test]
fn one_button_shows_the_output_beside_either_text_view(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, "# Heading\n**Bold** text.\n");
    let window = beside.window;
    assert_eq!(beside.place(cx), Some(Place::Beside));
    assert!(beside.printed(cx).contains("Bold text."));

    cx.dispatch_action(window, commands::ShowPlainText);
    settle(cx, window);
    assert_eq!(beside.place(cx), Some(Place::Beside));
    // One pair of buttons says how the text is written, the other where its
    // pages show. The pages alone give way to the text they came from.
    for (button, place, mode) in [
        ("folio::ExpandOutput", Place::Window, Mode::Output),
        ("folio::ExpandOutput", Place::Beside, Mode::PlainText),
    ] {
        click(cx, window, button);
        settle(cx, window);
        assert_eq!(beside.place(cx), Some(place));
        assert!(beside.view(cx, |view, _| view.mode == mode));
        assert!(beside.printed(cx).contains("Bold text."));
    }
    // A way to write brings back the text from behind the output.
    for (command, mode) in [
        (commands::Command::ShowRichText, Mode::RichText),
        (commands::Command::ShowPlainText, Mode::PlainText),
    ] {
        click(cx, window, "folio::ExpandOutput");
        settle(cx, window);
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(command.action(), cx)
        })
        .unwrap();
        settle(cx, window);
        assert_eq!(beside.place(cx), Some(Place::Beside));
        assert!(beside.view(cx, |view, _| view.mode == mode));
    }

    // It is there for the next document and the next session.
    let other = fixture(beside.directory.path(), "Other.folio", b"Elsewhere.");
    open_document(cx, window, &beside.workspace, &other);
    settle(cx, window);
    assert!(beside.printed(cx).contains("Elsewhere."));
    let notes = fixture(beside.directory.path(), "Notes.txt", b"Not a folio.");
    open_document(cx, window, &beside.workspace, &notes);
    settle(cx, window);
    assert_eq!(beside.place(cx), None);
    flush_settings(cx);
    let data = beside.directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &beside.path);
    settle(cx, window);
    let beside_text = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("output-pane").is_some()
        })
        .unwrap()
    };
    assert!(beside_text(cx));

    // The same button closes it, and its pages leave memory.
    click(cx, window, "folio::ToggleOutput");
    assert!(!beside_text(cx));
    cx.dispatch_action(window, commands::ExpandOutput);
    settle(cx, window);
    click(cx, window, "folio::ToggleOutput");
    assert!(!beside_text(cx));
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.output.shown.is_none() && view.mode == Mode::RichText);
    });
}

#[gpui_kit::test]
fn typing_shows_in_the_output_and_brings_its_line_into_view(cx: &mut TestAppContext) {
    let source = lines(200);
    let beside = Beside::open(cx, &source);
    let window = beside.window;
    let at = source.find("Line 100").unwrap();
    beside.set_caret(cx, at);
    assert!(beside.seen(cx, "Line 100").is_some());

    // The reader looks at another page; the caret stays where it is.
    let pane = beside.bounds(cx, "output-pane");
    for _ in 0..12 {
        beside.wheel(cx, pane.center(), 400.);
    }
    assert!(beside.seen(cx, "Line 001").is_some());
    assert!(beside.seen(cx, "Line 100").is_none());
    assert_eq!(beside.caret(cx), at);

    // The next key brings back the line it changes, and the last good pages
    // stay until the new ones are made.
    for key in ["N", "e", "w", " "] {
        cx.simulate_input(window, key);
        assert!(beside.printed(cx).contains("Line 100"));
    }
    settle(cx, window);
    assert!(beside.printed(cx).contains("New Line 100"));
    assert!(beside.seen(cx, "New Line 100").is_some());
    cx.dispatch_action(window, commands::Undo);
    settle(cx, window);
    assert!(!beside.printed(cx).contains("New Line 100"));
}

#[gpui_kit::test]
fn the_output_scrolls_with_the_text_from_top_to_bottom(cx: &mut TestAppContext) {
    // Nothing prints for a line break at the end, so the text has none.
    let source = lines(200).trim_end().to_owned();
    let beside = Beside::open(cx, &source);
    for command in [
        commands::Command::ShowRichText,
        commands::Command::ShowPlainText,
    ] {
        beside.set_caret(cx, 0);
        update(
            cx,
            beside.window,
            &beside.workspace,
            |workspace, window, cx| workspace.run(command, window, cx),
        );
        settle(cx, beside.window);
        let pane = beside.bounds(cx, "output-pane");
        let text = point(pane.left() - px(80.), pane.center().y);
        assert!(beside.seen(cx, "Line 001").is_some());
        let mut last = beside.view(cx, |view, _| view.output.scroll().offset().y);
        for step in 0..200 {
            beside.wheel(cx, text, -120.);
            let (place, top) = beside.view(cx, |view, cx| {
                (
                    view.editor.read(cx).reading_place().unwrap(),
                    view.output.scroll().offset().y,
                )
            });
            // Never back up, and the text being read is there.
            assert!(top <= last + px(1.), "step {step}: {top:?} after {last:?}");
            assert!(last - top < px(400.), "step {step}: {top:?} after {last:?}");
            last = top;
            let at = place.row.start.min(source.len() - 2);
            let start = source[..at].rfind('\n').map_or(0, |at| at + 1);
            let line = &source[start..][..8];
            assert!(beside.seen(cx, line).is_some(), "step {step}: {line}");
            if place.down == 1. {
                break;
            }
        }
        let end = beside.view(cx, |view, cx| {
            view.editor.read(cx).reading_place().unwrap().down
        });
        assert_eq!(end, 1.);
        assert!(beside.seen(cx, "Line 200").is_some());
    }
}

#[gpui_kit::test]
fn the_text_scrolls_with_the_output_unless_each_scrolls_alone(cx: &mut TestAppContext) {
    let source = lines(200).trim_end().to_owned();
    let beside = Beside::open(cx, &source);
    let place = |cx: &TestAppContext| {
        beside.view(cx, |view, cx| view.editor.read(cx).reading_place().unwrap())
    };
    let top = |cx: &TestAppContext| beside.view(cx, |view, _| view.output.scroll().offset().y);
    for command in [
        commands::Command::ShowRichText,
        commands::Command::ShowPlainText,
    ] {
        beside.set_caret(cx, 0);
        update(
            cx,
            beside.window,
            &beside.workspace,
            |workspace, window, cx| workspace.run(command, window, cx),
        );
        settle(cx, beside.window);
        let pane = beside.bounds(cx, "output-pane");
        for step in 0..60 {
            beside.wheel(cx, pane.center(), 4000.);
            if top(cx) == px(0.) {
                break;
            }
            assert!(step < 59);
        }
        let mut last = place(cx);
        assert_eq!(last.down, 0.);
        for step in 0..200 {
            let before = top(cx);
            beside.wheel(cx, pane.center(), -60.);
            // The output goes exactly where the wheel takes it, and the text
            // follows without going back.
            let after = top(cx);
            assert!(before - after <= px(60.01), "step {step}");
            let now = place(cx);
            // `down` is a share of an estimated height, so the place is the row.
            assert!(
                (now.row.start, now.within) >= (last.row.start, last.within),
                "step {step}: {now:?} after {last:?}"
            );
            let start = source[..now.row.start].rfind('\n').map_or(0, |at| at + 1);
            let line = &source[start..][..8];
            assert!(beside.seen(cx, line).is_some(), "step {step}: {line}");
            last = now;
            if before == after {
                break;
            }
            assert!(step < 199);
        }
        assert_eq!(last.down, 1.);
        assert_eq!(beside.caret(cx), 0);
    }

    // Apart, neither moves the other.
    click(cx, beside.window, "folio::ScrollTogether");
    settle(cx, beside.window);
    let pane = beside.bounds(cx, "output-pane");
    let (text, pages) = (place(cx), top(cx));
    beside.wheel(cx, pane.center(), 900.);
    assert!(place(cx).same_scroll(&text) && top(cx) - pages == px(900.));
    let pages = top(cx);
    beside.wheel(cx, point(pane.left() - px(80.), pane.center().y), 4000.);
    assert!(place(cx).down < 0.5 && top(cx) == pages);

    // Together again, the output comes to the text.
    let text = place(cx);
    click(cx, beside.window, "folio::ScrollTogether");
    settle(cx, beside.window);
    assert!(place(cx).same_scroll(&text) && top(cx) != pages);
}

#[gpui_kit::test]
fn a_double_click_in_the_output_puts_the_caret_there_and_leaves_it_still(cx: &mut TestAppContext) {
    let source = lines(200);
    let beside = Beside::open(cx, &source);
    cx.dispatch_action(beside.window, commands::ShowPlainText);
    settle(cx, beside.window);
    let pane = beside.bounds(cx, "output-pane");
    for _ in 0..4 {
        beside.wheel(cx, pane.center(), -400.);
    }
    let line = (1..=200)
        .map(|line| format!("Line {line:03}"))
        .find(|line| beside.seen(cx, line).is_some_and(|down| down > 0.6))
        .unwrap();
    let position = beside.find(cx, &line, 5).unwrap();
    beside.double_click(cx, position);
    assert_eq!(beside.caret(cx), source.find(&line).unwrap() + 5);
    assert_eq!(beside.find(cx, &line, 5), Some(position));
    assert!(beside.view(cx, |view, _| view.mode == Mode::PlainText));
    editor_focused(cx, beside.window, &beside.workspace);

    // From the whole window with none beside it, the next output that opens
    // is at the text again.
    cx.dispatch_action(beside.window, commands::ToggleOutput);
    cx.dispatch_action(beside.window, commands::ExpandOutput);
    settle(cx, beside.window);
    let window = beside.bounds(cx, "output");
    let position = (1..=200)
        .filter_map(|line| beside.find(cx, &format!("Line {line:03}"), 5))
        .find(|position| window.contains(position))
        .unwrap();
    beside.double_click(cx, position);
    assert_eq!(beside.place(cx), None);
    beside.set_caret(cx, source.find("Line 150").unwrap());
    cx.dispatch_action(beside.window, commands::ToggleOutput);
    settle(cx, beside.window);
    let place = beside.view(cx, |view, cx| {
        view.editor.read(cx).reading_place().unwrap().row.start
    });
    let line = &source[source[..place].rfind('\n').map_or(0, |at| at + 1)..][..8];
    assert!(beside.seen(cx, line).is_some(), "{line}");
}

#[gpui_kit::test]
fn the_pages_stay_when_a_click_opens_another_document_of_the_folio(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"First words.\n");
    list_document(&path, "annex.fdoc", b"Annex words.\n");
    let beside = Beside::open_path(cx, directory, path);
    let pane = beside.bounds(cx, "output-pane");
    beside.wheel(cx, pane.center(), -400.);
    assert!(beside.seen(cx, "Annex").is_some());
    let position = beside.find(cx, "Annex", 2).unwrap();
    for click_count in [1, 2] {
        beside.send(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count,
                first_mouse: false,
            }),
        );
        // At no moment is the output empty.
        assert!(beside.printed(cx).contains("Annex words."));
    }
    settle(cx, beside.window);
    let file = beside.view(cx, |view, _| view.document_file());
    assert_eq!(file.as_deref(), Some("annex.fdoc"));
    assert_eq!(beside.caret(cx), 2);
    assert_eq!(beside.find(cx, "Annex", 2), Some(position));

    // Unsaved changes to either document print.
    cx.simulate_input(beside.window, "XX");
    settle(cx, beside.window);
    let printed = beside.printed(cx);
    assert!(printed.contains("First words.") && printed.contains("AnXXnex words."));
    cx.dispatch_action(beside.window, commands::PreviousTab);
    settle(cx, beside.window);
    let file = beside.view(cx, |view, _| view.document_file());
    assert_ne!(file.as_deref(), Some("annex.fdoc"));
    assert!(beside.printed(cx).contains("AnXXnex words."));
}

#[gpui_kit::test]
fn dragging_the_edge_resizes_the_preview_step_by_step(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, "Some words.\n");
    let share = |cx: &TestAppContext| cx.read(|cx| cx.global::<Settings>().output.percent);
    assert_eq!(share(cx), 50);
    let before = beside.bounds(cx, "output-pane");
    let start = point(before.left() + px(2.), before.center().y);
    let moved = |position, pressed_button| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button,
            modifiers: Modifiers::default(),
        })
    };
    beside.send(cx, moved(start, None));
    beside.send(
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: start,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
    );
    let mut position = start;
    for step in 1..=12 {
        position.x -= px(10.);
        beside.send(cx, moved(position, Some(MouseButton::Left)));
        beside.send(cx, moved(position, Some(MouseButton::Left)));
        let left = beside.bounds(cx, "output-pane").left();
        // Within a hundredth of the room, the smallest step.
        let off = f32::from(left - position.x).abs();
        assert!(off <= 8., "step {step}: {off} px from the pointer");
        assert_eq!(share(cx), 50);
    }
    beside.send(
        cx,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    );
    settle(cx, beside.window);
    let after = beside.bounds(cx, "output-pane");
    assert!(after.size.width > before.size.width + px(100.));
    assert!(share(cx) > 50);
    // The page fills the room it has, up to its size at this zoom.
    let page = cx
        .update_window(beside.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("print-page", 0_usize)).bounds()
        })
        .unwrap();
    assert!(page.left() >= after.left() && page.right() <= after.right());
    beside.send(cx, moved(start, None));
    assert_eq!(beside.bounds(cx, "output-pane"), after);
}

#[gpui_kit::test]
fn the_text_and_its_pages_stand_next_to_each_other(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, "Some words.\n");
    cx.simulate_window_resize(beside.window, gpui_kit::size(px(2400.), px(1000.)));
    settle(cx, beside.window);
    settle(cx, beside.window);
    let pane = beside.bounds(cx, "output-pane");
    let page = cx
        .update_window(beside.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("print-page", 0_usize)).bounds()
        })
        .unwrap();
    // There is room to spare, and all of it is on the outer sides.
    assert!(pane.right() - page.right() > px(100.));
    assert!(page.left() - pane.left() <= px(13.));
}

#[gpui_kit::test]
fn the_last_good_pages_stay_when_the_folio_cannot_be_laid_out(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, "Some words.\n");
    let moved = beside.path.with_extension("moved");
    fs::rename(&beside.path, &moved).unwrap();
    cx.simulate_input(beside.window, "New ");
    settle(cx, beside.window);
    let status = |cx: &mut TestAppContext| {
        cx.update_window(beside.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("output-error").is_some()
        })
        .unwrap()
    };
    assert!(status(cx));
    assert!(beside.printed(cx).starts_with("Some words."));
    fs::rename(&moved, &beside.path).unwrap();
    cx.simulate_input(beside.window, "and ");
    settle(cx, beside.window);
    assert!(!status(cx));
    assert!(beside.printed(cx).starts_with("New and Some words."));
}

#[gpui_kit::test]
fn the_text_and_its_pages_each_have_their_own_zoom(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, &lines(80));
    let sizes = |cx: &TestAppContext| {
        beside.view(cx, |view, cx| {
            (cx.global::<Settings>().text_zoom, view.output.percent())
        })
    };
    let press = |cx: &mut TestAppContext, control: &'static str, button: &'static str| {
        cx.update_window(beside.window, |_, window, cx| {
            window.render_frame(cx);
            window.within(control).click(button, cx);
        })
        .unwrap();
        settle(cx, beside.window);
    };
    let page = |cx: &mut TestAppContext| {
        cx.update_window(beside.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("print-page", 0_usize)).bounds()
        })
        .unwrap()
    };

    // At first the page is as wide as its room.
    let pane = beside.bounds(cx, "output-pane");
    let fitted = page(cx);
    assert!((pane.size.width - fitted.size.width - px(24.)).abs() < px(1.));
    let (_, fit) = sizes(cx);
    assert!(fit < 100, "{fit}");

    // Its control changes the pages, to the next ten percent, and only them.
    press(cx, "pages-zoom", "folio::ZoomIn");
    let next = (fit / 10 + 1) * 10;
    assert_eq!(sizes(cx), (100, next));
    let larger = page(cx).size.width / fitted.size.width;
    assert!((larger - f32::from(next) / f32::from(fit)).abs() < 0.02);

    // The control of the text changes it alone.
    press(cx, "text-zoom", "folio::ZoomOut");
    assert_eq!(sizes(cx), (90, next));

    // A shortcut changes the side in use.
    let focus = beside.view(cx, |view, _| view.output_focus.clone());
    cx.update_window(beside.window, |_, window, cx| window.focus(&focus, cx))
        .unwrap();
    cx.dispatch_action(beside.window, commands::ActualSize);
    settle(cx, beside.window);
    assert_eq!(sizes(cx), (90, 100));
    let focus = beside.view(cx, |view, cx| view.editor.read(cx).focus_handle(cx));
    cx.update_window(beside.window, |_, window, cx| window.focus(&focus, cx))
        .unwrap();
    cx.dispatch_action(beside.window, commands::ActualSize);
    assert_eq!(sizes(cx), (100, 100));

    // A page wider than its room moves sideways.
    let before = page(cx);
    assert!(before.size.width > pane.size.width);
    beside.send(
        cx,
        PlatformInput::Scroll(ScrollEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(-60.), px(0.))),
            ..Default::default()
        }),
    );
    settle(cx, beside.window);
    assert!((before.left() - page(cx).left() - px(60.)).abs() < px(1.));

    // The size stays while the output is closed.
    cx.dispatch_action(beside.window, commands::ToggleOutput);
    settle(cx, beside.window);
    cx.dispatch_action(beside.window, commands::ToggleOutput);
    settle(cx, beside.window);
    assert_eq!(sizes(cx), (100, 100));

    // Back to the width of the room, from its left edge.
    press(cx, "pages-zoom", "reset-zoom");
    assert_eq!(sizes(cx), (100, fit));
    assert_eq!(page(cx).left(), fitted.left());
    assert_eq!(page(cx).size, fitted.size);

    // Alone, the pages are what a shortcut is about.
    press(cx, "pages-zoom", "folio::ZoomIn");
    cx.dispatch_action(beside.window, commands::ExpandOutput);
    settle(cx, beside.window);
    press(cx, "pages-zoom", "folio::ZoomIn");
    assert_eq!(sizes(cx), (100, next + 10));
}

#[gpui_kit::test]
fn two_fingers_zoom_the_side_they_are_on_around_their_place(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, &lines(300));
    let sizes = |cx: &TestAppContext| {
        beside.view(cx, |view, cx| {
            (cx.global::<Settings>().text_zoom, view.output.percent())
        })
    };
    let pinch = |cx: &mut TestAppContext, position: Point<Pixels>, delta: f32, times: usize| {
        for _ in 0..times {
            beside.send(
                cx,
                PlatformInput::Pinch(PinchEvent {
                    position,
                    delta,
                    ..Default::default()
                }),
            );
            settle(cx, beside.window);
        }
    };
    let wheel = |cx: &mut TestAppContext, position: Point<Pixels>, by: f32, modifiers| {
        beside.send(
            cx,
            PlatformInput::Scroll(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(by))),
                modifiers,
                ..Default::default()
            }),
        );
        settle(cx, beside.window);
    };
    let pane = beside.bounds(cx, "output-pane");
    let text = point(pane.left() - px(200.), pane.center().y);
    let line = |cx: &mut TestAppContext| {
        beside.view(cx, |view, cx| {
            let editor = view.editor.read(cx);
            let text = editor.snapshot().text();
            let starts = text.match_indices("Line ").map(|(at, _)| at);
            let mut seen = starts.filter_map(|at| Some((at, editor.feedback_bounds(at..at + 4)?)));
            let near = |bounds: &Bounds<Pixels>| (bounds.center().y - pane.center().y).abs();
            let first = seen.next().unwrap();
            seen.fold(first, |best, next| match near(&next.1) < near(&best.1) {
                true => next,
                false => best,
            })
            .0
        })
    };
    wheel(cx, text, -1500., Modifiers::default());
    let (before, (_, fit)) = (line(cx), sizes(cx));
    assert!(before > 0);
    // Moves of less than a percent add up.
    pinch(cx, text, 0.004, 30);
    let (zoomed, pages) = sizes(cx);
    assert!((111..=114).contains(&zoomed), "{zoomed}");
    assert_eq!(pages, fit);
    assert!(line(cx).abs_diff(before) <= 28);

    // The pages, and the wheel with the key of the zoom.
    pinch(cx, pane.center(), 0.05, 4);
    let (_, pages) = sizes(cx);
    assert!(
        pages > fit + fit / 6 && sizes(cx).0 == zoomed,
        "{fit} {pages}"
    );
    let key = cx.update(|cx| Modifiers::secondary_key(cx));
    wheel(cx, text, -40., key);
    assert!(sizes(cx).0 < zoomed && sizes(cx).1 == pages);
}

#[gpui_kit::test]
fn the_two_sides_match(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, "Some words.\n");
    let bounds = |cx: &mut TestAppContext| {
        ["ribbon", "output-header", "document-column", "output-pane"]
            .map(|id| beside.bounds(cx, id))
    };
    let check = |cx: &mut TestAppContext| {
        let [ribbon, header, column, pane] = bounds(cx);
        let middle = pane.left();
        assert_eq!(pane.right(), column.right());
        assert_eq!(ribbon.top(), header.top());
        assert_eq!(ribbon.size.height, header.size.height);
        assert_eq!(middle - ribbon.right(), header.left() - middle);
        let page = cx
            .update_window(beside.window, |_, window, cx| {
                window.render_frame(cx);
                window.find(("print-page", 0_usize)).bounds()
            })
            .unwrap();
        // The desk above the page of the text and beside it.
        assert_eq!(page.top() - pane.top(), metrics::S8);
        assert_eq!(page.left() - middle, folio_editor::PAGE_INSET);
        (ribbon, pane)
    };
    let (ribbon, pane) = check(cx);

    // A notice about the document pushes both down.
    cx.dispatch_action(beside.window, commands::TrackChanges);
    settle(cx, beside.window);
    let (tracked, lower) = check(cx);
    assert_eq!(tracked, ribbon);
    assert!(lower.top() > pane.top());

    // The size of each stands under it, in the bar at the bottom.
    let under = |cx: &mut TestAppContext| {
        let [text, pages] = ["text-zoom", "pages-zoom"].map(|id| beside.bounds(cx, id));
        let pane = beside.bounds(cx, "output-pane");
        assert!(text.top() >= pane.bottom() && text.top() == pages.top());
        assert!(text.right() <= pane.left() && pane.left() - text.right() < px(24.));
        assert!(pages.left() > pane.left());
        pane.right() - pages.right()
    };
    let corner = under(cx);
    cx.dispatch_action(beside.window, commands::ShowComments);
    settle(cx, beside.window);
    assert_eq!(under(cx), corner);
    cx.dispatch_action(beside.window, commands::ShowComments);
    settle(cx, beside.window);

    // One button folds the tools of both away.
    cx.dispatch_action(beside.window, commands::ToggleRibbon);
    settle(cx, beside.window);
    let (folded, _) = check(cx);
    assert!(folded.size.height < ribbon.size.height);
}

#[gpui_kit::test]
fn the_lines_of_the_output_are_numbered_as_the_reader_chooses(cx: &mut TestAppContext) {
    let beside = Beside::open(cx, "One\n\nTwo\n[page break]\nThree\n");
    // Wide enough to show every tool of the output.
    cx.simulate_window_resize(beside.window, size(px(1600.), px(900.)));
    let numbers = |cx: &TestAppContext| -> Vec<Vec<String>> {
        beside.view(cx, |view, _| {
            let layout = &view.output.shown.as_ref().unwrap().layout;
            (0..layout.page_count())
                .map(|page| {
                    layout
                        .line_numbers(page)
                        .map(|(text, _)| text.to_owned())
                        .collect()
                })
                .collect()
        })
    };
    assert_eq!(numbers(cx), [[""; 0], [""; 0]]);
    for (choice, expected) in [
        ("As written", [vec!["1", "2", "3"], vec!["5"]]),
        ("Each page from 1", [vec!["1", "2", "3"], vec!["1"]]),
        ("All pages in one count", [vec!["1", "2", "3"], vec!["4"]]),
        ("No numbers", [vec![], vec![]]),
    ] {
        super::ribbon::choose(cx, beside.window, "properties-line-numbers", &[choice]);
        settle(cx, beside.window);
        assert_eq!(numbers(cx), expected, "{choice}");
    }
}

#[gpui_kit::test]
fn one_document_of_a_folio_turns_sideways(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Sale.folio");
    let mut folio = folio_package::Folio::create(&path, "# Agreement\n").unwrap();
    let prices = folio.add_document("Prices", lines(80).as_bytes()).unwrap();
    let last = folio
        .add_document("Signatures", b"Signed by both.\n")
        .unwrap();
    let beside = Beside::open_path(cx, directory, path);
    // Room for the output's tools, and for a sideways page.
    cx.simulate_window_resize(beside.window, size(px(3200.), px(900.)));
    settle(cx, beside.window);
    let location = crate::documents::Location::FolioDocument {
        package: beside.path.clone(),
        file: prices.clone(),
    };
    update(
        cx,
        beside.window,
        &beside.workspace,
        |workspace, window, cx| workspace.open_document(location, window, cx),
    );
    settle(cx, beside.window);
    let sizes = |cx: &TestAppContext| -> Vec<_> {
        beside.view(cx, |view, _| {
            let layout = &view.output.shown.as_ref().unwrap().layout;
            (0..layout.page_count())
                .map(|page| {
                    let (width, height) = layout.page_size(page);
                    width > height
                })
                .collect()
        })
    };
    let width = |cx: &TestAppContext| {
        beside.view(cx, |view, cx| {
            view.editor.read(cx).page_width().get().unwrap()
        })
    };
    assert_eq!(sizes(cx), [false, false, false, false]);
    let upright = width(cx);

    // Text that is not saved yet stays as it is.
    beside.set_caret(cx, 0);
    cx.simulate_input(beside.window, "New. ");
    ribbon::choose(
        cx,
        beside.window,
        "output-page",
        &["Orientation", "Landscape"],
    );
    settle(cx, beside.window);
    assert_eq!(sizes(cx), [false, true, true, true, false]);
    assert!(width(cx) > upright * 1.3);
    assert!(beside.printed(cx).contains("New. Line 001"));
    beside.view(cx, |view, _| {
        assert!(view.dirty);
        assert!(view.own_pages.landscape);
    });
    let stored = folio_package::Folio::open(&beside.path).unwrap();
    let turned: Vec<_> = stored
        .documents()
        .iter()
        .map(|entry| entry.pages().landscape)
        .collect();
    assert_eq!(turned, [false, true, false]);

    // Every page is as tall as its own direction asks, one after the other.
    let mut top = None;
    for page in 0..5 {
        cx.update_window(beside.window, |_, window, cx| {
            let tab = beside.workspace.read(cx).tabs.active().unwrap().clone();
            tab.update(cx, |view, cx| {
                view.output.select_page(page);
                cx.notify();
            });
            window.render_frame(cx);
            let sheet = window.find(("print-page", page)).bounds();
            assert_eq!(sheet.size.width > sheet.size.height, (1..4).contains(&page));
            if page > 0
                && let Some(above) = window.try_find(("print-page", page - 1))
            {
                assert_eq!(sheet.top() - above.bounds().bottom(), metrics::S8);
            }
            top = Some(sheet.top());
        })
        .unwrap();
        settle(cx, beside.window);
        if page < 4 {
            assert_eq!(
                beside.view(cx, |view, _| view.output.current_page()),
                Some(page)
            );
        }
    }
    let pane = beside.bounds(cx, "output-pane");
    assert!((top.unwrap() - pane.top() - metrics::S8).abs() < px(1.));
    assert!(beside.seen(cx, "Signed by both").is_some());

    ribbon::choose(
        cx,
        beside.window,
        "output-page",
        &["Orientation", "Portrait"],
    );
    settle(cx, beside.window);
    assert_eq!(sizes(cx), [false; 4]);
    assert_eq!(width(cx), upright);
    assert_eq!(stored.documents()[2].file(), last);

    // A paper of its own: the others keep that of the folio, which a choice changes otherwise.
    let paper = |cx: &TestAppContext| {
        let folio = folio_package::Folio::open(&beside.path).unwrap();
        let own = folio.documents()[1].pages().paper;
        let all = beside.view(cx, |view, cx| {
            view.field_values(cx).value("paper").map(str::to_owned)
        });
        (own.map(|own| own.to_string()), all)
    };
    let choose = |cx: &mut TestAppContext, choice: &str| {
        ribbon::choose(cx, beside.window, "output-page", &["Paper", choice]);
        settle(cx, beside.window);
    };
    choose(cx, "Only in This Document");
    choose(cx, "A3");
    assert_eq!(paper(cx), (Some("a3".into()), None));
    assert!(width(cx) > upright);
    choose(cx, "Only in This Document");
    choose(cx, "Letter");
    assert_eq!(paper(cx), (None, Some("letter".into())));
}

#[gpui_kit::test]
fn a_cover_and_a_contents_page_are_documents_at_the_front(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Sale_of [A].folio", b"# Price\nTen.\n");
    let beside = Beside::open_path(cx, directory, path);
    cx.simulate_window_resize(beside.window, size(px(3200.), px(900.)));
    settle(cx, beside.window);
    // Text that is not saved yet stays as it is.
    beside.set_caret(cx, 0);
    cx.simulate_input(beside.window, "New. ");

    let source = |cx: &TestAppContext| {
        beside.view(cx, |view, cx| {
            String::from_utf8(view.editor.read(cx).bytes()).unwrap()
        })
    };
    let stored = || {
        let folio = folio_package::Folio::open(&beside.path).unwrap();
        folio
            .documents()
            .iter()
            .map(|entry| (entry.name().to_owned(), entry.cover()))
            .collect::<Vec<_>>()
    };
    cx.dispatch_action(beside.window, commands::InsertContentsPage);
    settle(cx, beside.window);
    assert_eq!(source(cx), "# Contents\n\n[contents]\n");
    cx.dispatch_action(beside.window, commands::InsertCoverPage);
    settle(cx, beside.window);
    assert_eq!(source(cx), "# Sale\\_of \\[A\\] {align=center size=28}\n");
    let expected = [
        ("Cover Page".to_owned(), Some(Cover::Middle)),
        ("Contents".to_owned(), None),
        ("Document 1".to_owned(), None),
    ];
    assert_eq!(stored(), expected);

    // The title is selected, so that another is written over it.
    beside.view(cx, |view, cx| {
        assert!(view.editor.read(cx).selections()[0].range().len() > 2);
    });
    cx.simulate_input(beside.window, "Agreement");
    settle(cx, beside.window);
    assert_eq!(source(cx), "# Agreement {align=center size=28}\n");
    let printed = beside.printed(cx);
    assert!(printed.contains("Agreement"), "{printed}");
    assert!(printed.contains("New. "), "{printed}");
    beside.view(cx, |view, _| {
        let layout = &view.output.shown.as_ref().unwrap().layout;
        assert_eq!(layout.page_count(), 3);
        assert_eq!(view.cover, Some(Cover::Middle));
    });

    // Both are there already: they are shown, not made again.
    for (contents, text) in [(true, "# Contents"), (false, "# Agreement")] {
        if contents {
            cx.dispatch_action(beside.window, commands::InsertContentsPage);
        } else {
            cx.dispatch_action(beside.window, commands::InsertCoverPage);
        }
        settle(cx, beside.window);
        assert!(source(cx).starts_with(text));
        assert_eq!(stored(), expected);
    }
    ribbon::choose(
        cx,
        beside.window,
        "output-page",
        &["Cover page", "Text at the top"],
    );
    settle(cx, beside.window);
    assert_eq!(stored()[0].1, Some(Cover::Top));
    ribbon::choose(cx, beside.window, "output-page", &["Cover page", "No"]);
    settle(cx, beside.window);
    assert_eq!(stored()[0].1, None);
    assert_eq!(source(cx), "# Agreement {align=center size=28}\n");
}
