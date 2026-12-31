use gpui_kit::{
    AnyWindowHandle, AppContext as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, TestAppContext, point, px, test::TestWindowExt,
};
use shell::panels::SidebarSide::{self, Left, Right};

use super::{click, fixture, flush_settings, open_document, open_workspace};
use crate::{
    commands,
    preferences::Settings,
    workspace::Panel::{self, *},
};

/// Moves the mouse as a hand does, looking at each frame on the way.
fn drag(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    from: Point<Pixels>,
    to: Point<Pixels>,
    release: bool,
) {
    let mut send = |event: PlatformInput| {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(event, cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    send(PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: from,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    }));
    for step in 1..=12 {
        send(PlatformInput::MouseMove(MouseMoveEvent {
            position: from + (to - from) * (step as f32 / 12.),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }));
    }
    if release {
        send(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::none(),
            click_count: 1,
        }));
    }
}

fn place(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> Point<Pixels> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds().center()
    })
    .unwrap()
}

fn panels(cx: &TestAppContext, side: SidebarSide) -> Vec<Panel> {
    cx.read(|cx| cx.global::<Settings>().panels.panels(side).to_vec())
}

fn seen(cx: &TestAppContext) -> [Option<Panel>; 2] {
    cx.read(|cx| {
        let panels = &cx.global::<Settings>().panels;
        [Left, Right].map(|side| panels.shown(side).filter(|_| panels.open(side)))
    })
}

#[gpui_kit::test]
fn panel_icons_drag_up_and_down_and_to_either_side(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let path = fixture(directory.path(), "Draft.folio", b"# Heading");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowOutline);
    assert_eq!(seen(cx), [Some(Explorer), Some(Outline)]);
    let first = [
        Outline, Review, History, Comments, Terms, Answers, Checks, Format, Report, Names,
        Animations,
    ];
    assert_eq!(panels(cx, Right), first);

    // Below History, by its lower half; the panel in view does not change.
    let review = place(cx, window, "panel-review");
    let history = place(cx, window, "panel-history");
    drag(cx, window, review, history + point(px(0.), px(8.)), true);
    assert_eq!(
        panels(cx, Right),
        [
            Outline, History, Review, Comments, Terms, Answers, Checks, Format, Report, Names,
            Animations
        ]
    );
    assert_eq!(seen(cx), [Some(Explorer), Some(Outline)]);
    // Back above it, by its upper half.
    let review = place(cx, window, "panel-review");
    let history = place(cx, window, "panel-history");
    drag(cx, window, review, history - point(px(0.), px(8.)), true);
    assert_eq!(panels(cx, Right), first);

    // The outline in view crosses to the left, between the first two icons there.
    let outline = place(cx, window, "panel-outline");
    let search = place(cx, window, "panel-search");
    drag(cx, window, outline, search - point(px(0.), px(8.)), true);
    assert_eq!(panels(cx, Left), [Explorer, Outline, Search]);
    assert_eq!(seen(cx), [Some(Outline), Some(Review)]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("left-sidebar").bounds().left()
                < window.find("right-sidebar").bounds().left()
        );
        assert_eq!(window.find("panel-outline").checked(), Some(true));
    })
    .unwrap();

    // Onto the panel itself, past the icons.
    let explorer = place(cx, window, "panel-explorer");
    let sidebar = place(cx, window, "right-sidebar");
    drag(cx, window, explorer, sidebar, true);
    assert_eq!(panels(cx, Left), [Outline, Search]);
    assert_eq!(panels(cx, Right).last(), Some(&Explorer));

    // Letting go over the text, or pressing Escape, changes nothing.
    let before = (panels(cx, Left), panels(cx, Right));
    let search = place(cx, window, "panel-search");
    let document = place(cx, window, "document-column");
    drag(cx, window, search, document, true);
    assert_eq!((panels(cx, Left), panels(cx, Right)), before);
    drag(cx, window, search, sidebar, false);
    cx.simulate_keystrokes(window, "escape");
    cx.update_window(window, |_, window, cx| {
        assert!(!cx.has_active_drag());
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: sidebar,
                modifiers: Modifiers::none(),
                click_count: 1,
            }),
            cx,
        );
    })
    .unwrap();
    assert_eq!((panels(cx, Left), panels(cx, Right)), before);

    // A new window has the same places.
    flush_settings(cx);
    open_workspace(cx, &data);
    assert_eq!((panels(cx, Left), panels(cx, Right)), before);
}

#[gpui_kit::test]
fn a_panel_dropped_at_the_edge_opens_a_closed_side(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"# Heading");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    assert_eq!(seen(cx), [Some(Explorer), None]);
    for id in ["panel-search", "panel-explorer"] {
        let from = place(cx, window, id);
        let edge = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let body = window.find("document-column").bounds();
                point(window.viewport_size().width - px(12.), body.center().y)
            })
            .unwrap();
        drag(cx, window, from, edge, true);
    }
    // The left has no panels now: it closes, and cannot open again.
    assert_eq!(panels(cx, Left), []);
    assert_eq!(seen(cx), [None, Some(Explorer)]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Its icons go with it, and the agent is still at hand.
        assert!(window.try_find("rail").is_none());
        window.within("ribbon").find("ribbon-agent");
    })
    .unwrap();
    cx.dispatch_action(window, commands::ShowFiles);
    assert_eq!(seen(cx), [None, Some(Explorer)]);

    // Its commands still find a panel on its new side, and close it there.
    cx.dispatch_action(window, commands::SearchWorkspace);
    assert_eq!(seen(cx), [None, Some(Search)]);
    cx.simulate_input(window, "Heading");
    click(cx, window, "panel-search");
    assert_eq!(seen(cx), [None, None]);

    // And back to the empty left.
    cx.dispatch_action(window, commands::ShowExplorer);
    let from = place(cx, window, "panel-explorer");
    drag(cx, window, from, point(px(20.), from.y), true);
    assert_eq!(panels(cx, Left), [Explorer]);
    assert_eq!(seen(cx)[0], Some(Explorer));
}

#[gpui_kit::test]
fn a_panel_icon_offers_its_moves_without_dragging(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, directory.path());
    let mut choose = |id: &'static str, label: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.right_click(id, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let mut menu = window.within("popup-menu");
            let item = menu.find_by_label(label).path().last().unwrap().clone();
            menu.click(item, cx);
        })
        .unwrap();
        panels(cx, Left)
    };
    assert_eq!(choose("panel-explorer", "Move Up"), [Explorer, Search]);
    assert_eq!(choose("panel-explorer", "Move Down"), [Search, Explorer]);
    assert_eq!(choose("panel-search", "Move to Right Side"), [Explorer]);
    assert_eq!(
        choose("panel-search", "Reset All Panel Positions"),
        [Explorer, Search]
    );
}

#[gpui_kit::test]
fn every_panel_works_on_the_other_side(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    fixture(
        &data,
        "settings.json",
        br#"{"panels":{"left":{"panels":["outline","review","history","comments","terms"]},"right":{"panels":["explorer","search"]}}}"#,
    );
    let path = fixture(directory.path(), "Draft.folio", b"# Heading\n\nText");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    for (id, panel, side) in [
        ("panel-review", Review, Left),
        ("panel-history", History, Left),
        ("panel-comments", Comments, Left),
        ("panel-terms", Terms, Left),
        ("panel-outline", Outline, Left),
        ("panel-explorer", Explorer, Right),
        ("panel-search", Search, Right),
    ] {
        if side == Right && seen(cx)[1].is_none() {
            cx.dispatch_action(window, commands::ToggleSidebar);
        }
        if seen(cx)[side as usize] != Some(panel) {
            click(cx, window, id);
        }
        assert_eq!(seen(cx)[side as usize], Some(panel));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(id).checked(), Some(true));
            let id = match side {
                Left => "left-sidebar",
                Right => "right-sidebar",
            };
            let focused = window.focused(cx).expect("something has the focus");
            workspace.update(cx, |workspace, cx| {
                assert!(
                    workspace.panel_focus(panel, cx).contains(&focused, window)
                        || panel == Outline
                        || panel == Explorer
                );
            });
            assert!(window.find(id).visible());
        })
        .unwrap();
    }
    // Escape leaves a panel for the text, on either side.
    click(cx, window, "panel-review");
    cx.simulate_keystrokes(window, "escape");
    cx.update_window(window, |_, window, cx| {
        let editor = workspace
            .read(cx)
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .clone();
        assert!(gpui_kit::Focusable::focus_handle(&editor, cx).is_focused(window));
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_agent_opens_beside_the_other_panels(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let path = fixture(directory.path(), "Draft.folio", b"# Heading");
    let (window, workspace) = open_workspace(cx, &data);
    cx.simulate_window_resize(window, gpui_kit::size(px(1400.), px(800.)));
    open_document(cx, window, &workspace, &path);
    let visible = |cx: &TestAppContext| {
        cx.read(|cx| [Agent, Explorer].map(|panel| workspace.read(cx).panel_visible(panel, cx)))
    };
    assert_eq!(visible(cx), [false, true]);
    click(cx, window, "panel-agent");
    assert_eq!(visible(cx), [true, true]);
    let width = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let apart = window.find("apart-sidebar").bounds();
            let left = window.find("left-sidebar").bounds();
            let rail = window.find("rail").bounds();
            assert_eq!(rail.left(), px(0.));
            assert_eq!((rail.right(), apart.right()), (apart.left(), left.left()));
            // Its icon is first, as it is, and marked as the other one.
            let icons = ["panel-agent", "panel-explorer"].map(|id| window.find(id));
            assert!(icons.iter().all(|icon| icon.checked() == Some(true)));
            assert!(icons[0].bounds().bottom() <= icons[1].bounds().top());
            assert!(left.right() <= window.find("document-column").bounds().left());
            apart.size.width
        })
        .unwrap()
    };
    let before = width(cx);
    let to = place(cx, window, "resize-apart-sidebar") + point(px(60.), px(0.));
    drag(cx, window, to - point(px(60.), px(0.)), to, true);
    // The edge of the panel goes as far as the mouse.
    let after = width(cx);
    assert!(after > before && (crate::metrics::RAIL + after - to.x).abs() <= px(1.));

    // Each opens and closes on its own.
    click(cx, window, "panel-explorer");
    assert_eq!(visible(cx), [true, false]);
    click(cx, window, "panel-explorer");
    click(cx, window, "panel-agent");
    assert_eq!(visible(cx), [false, true]);
    click(cx, window, "panel-agent");
    assert_eq!(visible(cx), [true, true]);

    // A narrow window shows the one that was asked for last.
    cx.simulate_window_resize(window, gpui_kit::size(px(640.), px(800.)));
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert_eq!(visible(cx), [true, false]);
    cx.dispatch_action(window, commands::ShowExplorer);
    assert_eq!(visible(cx), [false, true]);
    cx.simulate_window_resize(window, gpui_kit::size(px(1400.), px(800.)));
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert_eq!(visible(cx), [true, true]);

    // One button closes both with their icons, and opens them again. The agent stays in the
    // ribbon, and a new window keeps what is open.
    for open in [false, true, false] {
        cx.dispatch_action(window, commands::ShowFiles);
        assert_eq!(visible(cx), [open, open]);
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("rail").is_none());
        assert_eq!(window.find("document-column").bounds().left(), px(0.));
    })
    .unwrap();
    click(cx, window, "ribbon-agent");
    assert_eq!(visible(cx), [true, false]);
    flush_settings(cx);
    let (_, workspace) = open_workspace(cx, &data);
    cx.read(|cx| assert!(workspace.read(cx).panel_visible(Agent, cx)));
}
