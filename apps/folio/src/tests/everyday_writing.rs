use gpui_kit::{
    AnyWindowHandle, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Point,
};

use super::*;

/// Press and release at a point, as the pointer does.
pub(super) fn click(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    position: Point<gpui_kit::Pixels>,
    click_count: usize,
) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
}

fn toolbar(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("selection-toolbar").is_some()
    })
    .unwrap()
}

#[gpui_kit::test]
fn formatting_stands_beside_a_pointer_selection_and_keeps_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Payment is due\n");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let word = update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let word = Selection { anchor: 0, head: 7 };
            editor.set_selections(vec![word], window, cx)
        });
        editor
    });
    // Selecting with the keyboard, or all of the text, covers nothing.
    assert!(!toolbar(cx, window));
    let anchor = cx.read(|cx| word.read(cx).selection_anchor()).unwrap();
    cx.dispatch_action(window, folio_editor::command::SelectAll);
    assert!(!toolbar(cx, window));

    click(cx, window, anchor.center(), 1);
    assert!(!toolbar(cx, window));
    click(cx, window, anchor.center(), 2);
    assert_document(
        cx,
        &workspace,
        b"Payment is due\n",
        Selection { anchor: 0, head: 7 },
        false,
    );
    assert!(toolbar(cx, window));
    let bold = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("selection-toolbar")
                .find(gpui_kit::SharedString::from(gpui_kit::Action::name(
                    &commands::Bold,
                )))
                .bounds()
                .center()
        })
        .unwrap();
    click(cx, window, bold, 1);
    assert_document(
        cx,
        &workspace,
        b"**Payment** is due\n",
        Selection { anchor: 2, head: 9 },
        true,
    );
    // More formatting can follow without selecting again.
    assert!(toolbar(cx, window));
    cx.simulate_input(window, "x");
    assert!(!toolbar(cx, window));
}

const NUMBERED: &str = "\
## #. Scope {#scope}
#. First
#. **Second** point
   #. Inner
#. Third, see [@#scope]
Plain
";

fn number_bounds(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    before: &str,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.read(|cx| {
        let editor = workspace
            .read(cx)
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .read(cx);
        let at = editor
            .snapshot()
            .text()
            .find(&format!("#. {before}"))
            .unwrap();
        editor.feedback_bounds(at..at + 2).unwrap()
    })
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, command: &'static str) {
    let button = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("selection-toolbar")
                .find(gpui_kit::SharedString::from(command))
                .bounds()
                .center()
        })
        .unwrap();
    click(cx, window, button, 1);
}

fn text_start(source: &str, text: &str) -> Selection {
    Selection::caret(source.find(text).unwrap())
}

#[gpui_kit::test]
fn a_click_on_a_number_offers_only_numbering(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Terms.folio", NUMBERED.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);

    // The first caret of bold text stands inside its delimiter.
    for (before, text) in [
        ("Scope", "Scope"),
        ("First", "First"),
        ("**Second**", "Second"),
        ("Inner", "Inner"),
        ("Third", "Third"),
    ] {
        let number = number_bounds(cx, window, &workspace, before);
        for x in [1., f32::from(number.size.width) / 2.] {
            let at = number.origin + gpui_kit::point(gpui_kit::px(x), number.size.height / 2.);
            click(cx, window, at, 1);
            assert_document(
                cx,
                &workspace,
                NUMBERED.as_bytes(),
                text_start(NUMBERED, text),
                false,
            );
            assert!(toolbar(cx, window), "{before} at {x}");
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let bar = window.within("selection-toolbar");
                assert!(bar.try_find("folio::StartNumberingAt").is_some());
                assert!(bar.try_find("folio::Bold").is_none());
                let heading = before == "Scope";
                assert_eq!(bar.try_find("folio::PromoteClause").is_none(), heading);
                assert_eq!(bar.try_find("folio::DemoteClause").is_some(), !heading);
            })
            .unwrap();
        }
    }
    // The text beside it is still text.
    let number = number_bounds(cx, window, &workspace, "Third");
    let text = gpui_kit::point(number.right() + gpui_kit::px(4.), number.center().y);
    click(cx, window, text, 1);
    assert!(!toolbar(cx, window));

    // Escape and the arrow keys put it away, and typing leaves the number alone.
    click(cx, window, number.center(), 1);
    cx.simulate_keystrokes(window, "escape");
    assert!(!toolbar(cx, window));
    click(cx, window, number.center(), 1);
    cx.simulate_keystrokes(window, "right");
    assert!(!toolbar(cx, window));
    click(cx, window, number.center(), 1);
    cx.simulate_input(window, "A ");
    assert!(!toolbar(cx, window));
    let typed = NUMBERED.replace("Third", "A Third");
    assert_document(
        cx,
        &workspace,
        typed.as_bytes(),
        text_start(&typed, "Third"),
        true,
    );
}

#[gpui_kit::test]
fn the_number_toolbar_changes_the_number_and_stays(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Terms.folio", NUMBERED.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let original = text_start(NUMBERED, "Third");
    let pick = |cx: &mut TestAppContext, before: &str| {
        let number = number_bounds(cx, window, &workspace, before);
        click(cx, window, number.center(), 1);
    };

    // One level down, then up again, without another click on the number.
    let lower = NUMBERED.replace("#. Third", "   #. Third");
    pick(cx, "Third");
    press(cx, window, "folio::DemoteClause");
    assert_document(
        cx,
        &workspace,
        lower.as_bytes(),
        text_start(&lower, "Third"),
        true,
    );
    assert!(toolbar(cx, window));
    press(cx, window, "folio::PromoteClause");
    assert_document(cx, &workspace, NUMBERED.as_bytes(), original, false);
    assert!(toolbar(cx, window));
    // It is at the top level, so there is nowhere to raise it to.
    press(cx, window, "folio::PromoteClause");
    assert_document(cx, &workspace, NUMBERED.as_bytes(), original, false);

    // Backspace, Delete and the pressed button all take the number away.
    let plain = NUMBERED.replace("#. Third", "Third");
    for remove in ["backspace", "delete", "button"] {
        pick(cx, "Third");
        if remove == "button" {
            press(cx, window, "remove-number");
        } else {
            cx.simulate_keystrokes(window, remove);
        }
        assert_document(
            cx,
            &workspace,
            plain.as_bytes(),
            text_start(&plain, "Third"),
            true,
        );
        assert!(!toolbar(cx, window), "{remove}");
        cx.dispatch_action(window, commands::Undo);
        assert_document(cx, &workspace, NUMBERED.as_bytes(), original, false);
        cx.dispatch_action(window, commands::Redo);
        assert_document(
            cx,
            &workspace,
            plain.as_bytes(),
            text_start(&plain, "Third"),
            true,
        );
        cx.dispatch_action(window, commands::Undo);
    }
    let heading = NUMBERED.replace("## #. Scope", "## Scope");
    pick(cx, "Scope");
    cx.simulate_keystrokes(window, "backspace");
    assert_document(
        cx,
        &workspace,
        heading.as_bytes(),
        text_start(&heading, "Scope"),
        true,
    );
    cx.dispatch_action(window, commands::Undo);

    // Only the number that was clicked goes, not the one it is under.
    let inner = NUMBERED.replace("#. Inner", "Inner");
    pick(cx, "Inner");
    press(cx, window, "remove-number");
    assert_document(
        cx,
        &workspace,
        inner.as_bytes(),
        text_start(&inner, "Inner"),
        true,
    );
    cx.dispatch_action(window, commands::Undo);
    assert_document(
        cx,
        &workspace,
        NUMBERED.as_bytes(),
        text_start(NUMBERED, "Inner"),
        false,
    );

    // Enter starts a line and leaves the number of the text.
    pick(cx, "Third");
    cx.simulate_keystrokes(window, "enter");
    assert!(!toolbar(cx, window));
    cx.dispatch_action(window, commands::Undo);

    // A double click asks for the number to start at.
    let number = number_bounds(cx, window, &workspace, "Third");
    click(cx, window, number.center(), 1);
    click(cx, window, number.center(), 2);
    let started = NUMBERED.replace("Third, see [@#scope]", "Third, see [@#scope] {start=7}");
    update(cx, window, &workspace, |workspace, window, cx| {
        let Some(Overlay::NumberStart { input, .. }) = &workspace.overlay else {
            panic!("a double click should ask for the number");
        };
        input
            .clone()
            .update(cx, |input, cx| input.set_value("7", window, cx));
        workspace.confirm_number_start(window, cx);
    });
    assert_document(cx, &workspace, started.as_bytes(), original, true);
}

#[gpui_kit::test]
fn a_press_on_a_number_can_still_start_a_selection(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Terms.folio", NUMBERED.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let editor = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap();
        tab.read(cx).editor.clone()
    });
    let number = number_bounds(cx, window, &workspace, "First").center();
    let start = NUMBERED.find("First").unwrap();
    let release = |cx: &mut TestAppContext, position, steps: &[f32]| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: number,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            let mut at: Point<gpui_kit::Pixels> = number;
            for step in steps {
                at.x = number.x + gpui_kit::px(*step);
                window.dispatch_event(
                    PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                        position: at,
                        pressed_button: Some(MouseButton::Left),
                        ..Default::default()
                    }),
                    cx,
                );
                window.render_frame(cx);
            }
            assert_eq!(at, position);
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    };
    let along = |x: f32| number + gpui_kit::point(gpui_kit::px(x), gpui_kit::px(0.));

    // A hand that shakes a little still clicks.
    release(cx, along(0.), &[1., 2., 1., 0.]);
    assert!(cx.read(|cx| editor.read(cx).picked_number()).is_some());
    assert_eq!(
        cx.read(|cx| editor.read(cx).selections()),
        [Selection::caret(start)]
    );

    // A drag over the text selects it, and offers the text's formatting.
    release(cx, along(300.), &[5., 20., 60., 300.]);
    let line = Selection {
        anchor: start,
        head: start + "First".len(),
    };
    assert!(cx.read(|cx| editor.read(cx).picked_number()).is_none());
    assert_eq!(cx.read(|cx| editor.read(cx).selections()), [line]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .within("selection-toolbar")
                .try_find("folio::Bold")
                .is_some()
        );
    })
    .unwrap();

    // With everything selected, a click still picks the number.
    cx.dispatch_action(window, folio_editor::command::SelectAll);
    release(cx, along(0.), &[]);
    assert!(cx.read(|cx| editor.read(cx).picked_number()).is_some());
}

#[gpui_kit::test]
#[ignore = "a measurement"]
fn picking_a_number_in_a_long_document_is_quick(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = NUMBERED.repeat(2_000);
    let path = fixture(directory.path(), "Long.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let mut frame = || {
        let start = std::time::Instant::now();
        for _ in 0..20 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        start.elapsed() / 20
    };
    let before = frame();
    let number = number_bounds(cx, window, &workspace, "First").center();
    click(cx, window, number, 1);
    let start = std::time::Instant::now();
    for _ in 0..20 {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    eprintln!("FRAME before {before:?} picked {:?}", start.elapsed() / 20);
}

#[gpui_kit::test]
fn a_style_keeps_the_number_that_was_clicked(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Terms.folio", NUMBERED.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let number = number_bounds(cx, window, &workspace, "Scope");
    click(cx, window, number.center(), 1);

    let normal = NUMBERED.replace("## #. Scope", "#. Scope");
    let larger = NUMBERED.replace("## #. Scope", "# #. Scope");
    for (style, expected) in [
        (Command::Normal, &normal),
        (Command::Heading1, &larger),
        (Command::Normal, &normal),
    ] {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(style.action(), cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert_document(
            cx,
            &workspace,
            expected.as_bytes(),
            text_start(expected, "Scope"),
            true,
        );
        // The number stays selected, with the styles beside it.
        assert!(toolbar(cx, window), "{}", style.label());
    }
    for _ in 0..3 {
        cx.dispatch_action(window, commands::Undo);
    }
    assert_document(
        cx,
        &workspace,
        NUMBERED.as_bytes(),
        text_start(NUMBERED, "Scope"),
        false,
    );
}

#[gpui_kit::test]
fn cleaning_up_shows_the_result_before_it_stays(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = "# Terms\nPay {font=Georgia size=11}\nNow {font=Georgia size=11}\n[Late]{color=red} {font=Georgia size=11}\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let state = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let editor = workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .editor
                .clone();
            let editor = editor.read(cx);
            let font = editor
                .package_fields()
                .and_then(|fields| fields.value("font").map(str::to_owned));
            let is_asked = window.try_find("clean-up-bar").is_some();
            (editor.snapshot().text(), font, is_asked)
        })
        .unwrap()
    };
    let press = |cx: &mut TestAppContext, name: &'static str| {
        let at = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(name).unwrap().bounds().center()
            })
            .unwrap();
        click(cx, window, at, 1);
    };
    let old = (source.to_owned(), None, false);
    let clean = "# Terms\nPay\nNow\n[Late]{color=red}\n".to_owned();
    let run = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(Command::CleanUpFormatting, window, cx)
        });
    };
    run(cx);
    assert_eq!(state(cx), (clean.clone(), Some("Georgia".into()), true));
    assert!(cx.read(|cx| workspace.read(cx).tabs.active().unwrap().read(cx).dirty));
    run(cx);
    press(cx, "clean-up-folio-look");
    assert_eq!(state(cx), (clean.clone(), None, true));
    press(cx, "clean-up-cancel");
    assert_eq!(state(cx), old);
    run(cx);
    press(cx, "clean-up-keep");
    assert_eq!(state(cx), (clean, Some("Georgia".into()), false));
    // The text and the page setup are one step.
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| editor.undo_or_redo(false, window, cx));
    });
    assert_eq!(state(cx), old);
}

#[gpui_kit::test]
fn cleaning_up_leaves_the_page_setup_that_others_share(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = "Pay {font=Georgia size=11}\nNow {font=Georgia size=11}\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let mut folio = folio_package::Folio::open(&path).unwrap();
    folio.add_document("Annex", b"Annex\n").unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let editor = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().clone();
        tab.read(cx).editor.clone()
    });
    let fields = cx.read(|cx| editor.read(cx).package_fields().cloned());
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.run(Command::CleanUpFormatting, window, cx)
    });
    assert_eq!(
        cx.read(|cx| editor.read(cx).snapshot().text()),
        "Pay\nNow\n"
    );
    assert_eq!(
        cx.read(|cx| editor.read(cx).package_fields().cloned()),
        fields
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("clean-up-keep").is_some());
        assert!(window.try_find("clean-up-folio-look").is_none());
    })
    .unwrap();
}
