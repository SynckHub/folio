//! Slides in the window: each thing done to them is one edit of their text, and one step to undo.
use folio_package::{Folio, PartKind};
use gpui_kit::{Pixels, ScrollDelta, ScrollEvent, VisualTestContext, point};

use super::*;

const DECK: &str = "\
::: slide
# What is left to do
[row]
  [text] {title=\"Sellers\"}
    - Sign the letter
  [text] {title=\"Buyer\"}
    - Pay the price
|= Buyer |= Offer |
| Alder | 4.2 |
:::
";

/// A folio without pictures.
struct Empty;

impl folio_format::Resources for Empty {
    fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::NotFound.into())
    }
}

fn open(cx: &mut TestAppContext) -> (tempfile::TempDir, AnyWindowHandle, Entity<Workspace>) {
    open_text(cx, DECK)
}

pub(super) fn open_text(
    cx: &mut TestAppContext,
    text: &str,
) -> (tempfile::TempDir, AnyWindowHandle, Entity<Workspace>) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let path = fixture(directory.path(), "Deal.fslides", text.as_bytes());
    open_document(cx, window, &workspace, &path);
    draw(cx, window);
    (directory, window, workspace)
}

/// Draws twice: the first frame finds how much room there is.
pub(super) fn draw(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

pub(super) fn text(cx: &TestAppContext, workspace: &Entity<Workspace>) -> String {
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        view.editor.read(cx).snapshot().text()
    })
}

/// Where a point of the first slide is in the window.
pub(super) fn at(
    cx: &TestAppContext,
    workspace: &Entity<Workspace>,
    x: f32,
    y: f32,
) -> Point<Pixels> {
    on_slide(cx, workspace, 0, (x, y))
}

fn on_slide(
    cx: &TestAppContext,
    workspace: &Entity<Workspace>,
    slide: usize,
    (x, y): (f32, f32),
) -> Point<Pixels> {
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        view.on_window(slide, x, y)
    })
}

fn mouse(cx: &TestAppContext, window: AnyWindowHandle) -> VisualTestContext {
    VisualTestContext::from_window(window, cx)
}

pub(super) fn drag(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    (from, to): (Point<Pixels>, Point<Pixels>),
    modifiers: Modifiers,
) {
    mouse(cx, window).simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    for part in [0.2, 0.6, 1.] {
        let to = from + (to - from) * part;
        mouse(cx, window).simulate_mouse_move(to, Some(MouseButton::Left), modifiers);
        draw(cx, window);
    }
    mouse(cx, window).simulate_mouse_up(to, MouseButton::Left, modifiers);
    draw(cx, window);
}

#[gpui_kit::test]
fn what_was_written_comes_back_after_its_text_was_undone(cx: &mut TestAppContext) {
    let (_directory, window, workspace) = open(cx);
    let first = text(cx, &workspace);
    cx.dispatch_action(window, crate::commands::InsertText);
    draw(cx, window);
    let empty = text(cx, &workspace);
    cx.simulate_input(window, "Words");
    draw(cx, window);
    let written = text(cx, &workspace);
    assert!(written.contains("Words"));

    // The words go, and then the text that they were in.
    cx.dispatch_action(window, crate::commands::Undo);
    draw(cx, window);
    assert_eq!(text(cx, &workspace), empty);
    cx.dispatch_action(window, crate::commands::Undo);
    draw(cx, window);
    assert_eq!(text(cx, &workspace), first);
    cx.dispatch_action(window, crate::commands::Redo);
    draw(cx, window);
    assert_eq!(text(cx, &workspace), written);
}

#[gpui_kit::test]
fn a_drag_and_what_is_written_are_one_edit_and_one_step_each(cx: &mut TestAppContext) {
    let (_directory, window, workspace) = open(cx);
    let sellers = at(cx, &workspace, 200., 100.);
    let below = at(cx, &workspace, 500., 440.);

    let held = Modifiers {
        platform: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    // It stays where it is let go of, and nothing else changes.
    drag(cx, window, (sellers, below), Modifiers::default());
    let placed = text(cx, &workspace);
    let line = placed.lines().nth(3).unwrap();
    assert!(
        line.starts_with("  [text] {title=\"Sellers\" at="),
        "{line}"
    );
    assert_eq!(placed.replace(line, DECK.lines().nth(3).unwrap()), DECK);
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), DECK);

    // With the key held it joins what it is beside.
    draw(cx, window);
    let edge = at(cx, &workspace, 910., 100.);
    drag(cx, window, (sellers, edge), held);
    let sellers_text = "  [text] {title=\"Sellers\"}\n    - Sign the letter\n";
    let buyer_text = "  [text] {title=\"Buyer\"}\n    - Pay the price\n";
    let joined = DECK.replace(
        &format!("{sellers_text}{buyer_text}"),
        &format!("{buyer_text}{sellers_text}"),
    );
    assert_eq!(text(cx, &workspace), joined);
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), DECK);

    // One click chooses, and the next one writes.
    draw(cx, window);
    for _ in 0..2 {
        mouse(cx, window).simulate_mouse_down(sellers, MouseButton::Left, Modifiers::default());
        mouse(cx, window).simulate_mouse_up(sellers, MouseButton::Left, Modifiers::default());
        draw(cx, window);
    }
    cx.simulate_keystrokes(window, "secondary-a");
    cx.simulate_input(window, "Wait");
    draw(cx, window);
    let written = DECK.replace("Sign the letter", "Wait");
    assert_eq!(text(cx, &workspace), written);
    cx.simulate_keystrokes(window, "escape");
    assert_eq!(text(cx, &workspace), written);
    while text(cx, &workspace) != DECK {
        let was = text(cx, &workspace);
        cx.simulate_keystrokes(window, "secondary-z");
        assert_ne!(text(cx, &workspace), was);
    }
}

#[gpui_kit::test]
fn several_things_are_chosen_and_moved_as_one(cx: &mut TestAppContext) {
    let (_directory, window, workspace) = open(cx);
    let none = Modifiers::default();
    // From the empty place below, over the table and up to the two texts, which are a row.
    let from = at(cx, &workspace, 930., 500.);
    let to = at(cx, &workspace, 100., 100.);
    drag(cx, window, (from, to), none);
    assert_eq!(text(cx, &workspace), DECK);
    let sellers = at(cx, &workspace, 200., 100.);
    let below = at(cx, &workspace, 200., 300.);
    drag(cx, window, (sellers, below), none);
    let moved = text(cx, &workspace);
    let lines: Vec<_> = moved.lines().collect();
    assert!(lines[2].starts_with("[row] {at="), "{moved}");
    assert!(lines[7].starts_with("[table] {at="), "{moved}");
    assert_eq!(lines[3..7], DECK.lines().collect::<Vec<_>>()[3..7]);
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), DECK);

    // All of it is copied and deleted, each in one step.
    draw(cx, window);
    cx.simulate_keystrokes(window, "secondary-a secondary-x");
    assert_eq!(text(cx, &workspace), "::: slide\n:::\n");
    cx.simulate_keystrokes(window, "secondary-v");
    let pasted = text(cx, &workspace);
    assert!(pasted.contains("Sign the letter"), "{pasted}");
    assert!(pasted.contains("| Alder | 4.2 |"), "{pasted}");
    cx.simulate_keystrokes(window, "secondary-z secondary-z");
    assert_eq!(text(cx, &workspace), DECK);
}

#[gpui_kit::test]
fn a_place_in_the_plain_text_is_shown_on_its_slide(cx: &mut TestAppContext) {
    let both = format!("{DECK}\n::: slide\n# Next\n[text] {{shape=rounded}}\n  Sign here\n:::\n");
    let (_directory, window, workspace) = open_text(cx, &both);
    for (words, slide, says) in [("rounded", 1, "Sign here"), ("Pay the", 0, "Pay the price")] {
        cx.dispatch_action(window, commands::ShowPlainText);
        draw(cx, window);
        let caret = Selection::caret(both.find(words).unwrap());
        let view = cx.read(|cx| workspace.read(cx).tabs.active().unwrap().clone());
        cx.update_window(window, |_, window, cx| {
            let editor = view.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![caret], window, cx)
            });
        })
        .unwrap();
        cx.dispatch_action(window, commands::RevealOnSlide);
        draw(cx, window);
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.shows_slides());
            assert_eq!(view.slide_at_caret(cx), slide);
            let thing = view.slides.as_ref().unwrap().chosen_thing().unwrap();
            assert!(thing.lines.concat().contains(says), "{:?}", thing.lines);
        });
    }
    assert_eq!(text(cx, &workspace), both);
}

#[gpui_kit::test]
fn a_thing_and_a_slide_move_among_the_slides_in_one_step_each(cx: &mut TestAppContext) {
    const NEXT: &str = "\n::: slide\n# Next\n:::\n";
    let both = format!("{DECK}{NEXT}");
    let (_directory, window, workspace) = open_text(cx, &both);
    // The zoom only makes them smaller: they stay one after another.
    for _ in 0..6 {
        cx.simulate_keystrokes(window, "secondary-minus");
        draw(cx, window);
    }
    let corner = |slide| on_slide(cx, &workspace, slide, (0., 0.));
    assert_eq!(corner(0).x, corner(1).x);
    let sellers = at(cx, &workspace, 200., 100.);
    let next = on_slide(cx, &workspace, 1, (400., 300.));
    drag(cx, window, (sellers, next), Modifiers::default());
    let moved = text(cx, &workspace);
    let (first, second) = moved.split_once("\n::: slide\n# Next\n").unwrap();
    assert!(!first.contains("Sellers"), "{moved}");
    assert!(first.contains("Buyer"), "{moved}");
    assert!(second.contains("title=\"Sellers\""), "{moved}");
    assert!(second.contains("- Sign the letter"), "{moved}");
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), both);

    // In the view of all slides, the slide itself is taken.
    draw(cx, window);
    cx.simulate_keystrokes(window, "escape");
    draw(cx, window);
    let first = at(cx, &workspace, 400., 300.);
    let after = on_slide(cx, &workspace, 1, (900., 300.));
    drag(cx, window, (first, after), Modifiers::default());
    assert_eq!(text(cx, &workspace), format!("{}\n{DECK}", &NEXT[1..]));
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), both);
}

#[gpui_kit::test]
fn a_shape_and_an_arrow_are_drawn_pulled_and_ordered(cx: &mut TestAppContext) {
    use crate::{document_view::DocumentView, slides::Drawn};
    let (_directory, window, workspace) = open(cx);
    let run =
        |cx: &mut TestAppContext,
         change: &dyn Fn(&mut DocumentView, &mut Window, &mut Context<DocumentView>)| {
            update(cx, window, &workspace, |workspace, window, cx| {
                let tab = workspace.tabs.active().unwrap();
                tab.update(cx, |view, cx| change(view, window, cx));
            });
            draw(cx, window);
        };
    let with = |more: &str| DECK.replace("\n:::\n", &format!("\n{more}:::\n"));
    // Without the mouse it goes in the middle.
    run(cx, &|view, window, cx| {
        view.take_pen(Drawn::Arrow, window, cx)
    });
    cx.simulate_keystrokes(window, "enter");
    draw(cx, window);
    let arrow = |to: &str| format!("[line] {{at=6,4.5 to={to} border=\"medium accent\" arrow}}\n");
    assert_eq!(text(cx, &workspace), with(&arrow("10,4.5")));
    // Its end is pulled, and stays exactly where the mouse lets go.
    let end = at(cx, &workspace, 600., 270.);
    let to = at(cx, &workspace, 720., 420.);
    drag(
        cx,
        window,
        (end, to),
        if cfg!(target_os = "macos") {
            Modifiers::command()
        } else {
            Modifiers::control()
        },
    );
    let pulled = text(cx, &workspace);
    assert!(pulled.contains("at=6,4.5 to=12,7 "), "{pulled}");
    cx.simulate_keystrokes(window, "secondary-z secondary-z");
    assert_eq!(text(cx, &workspace), DECK);

    let shape = slide_format::Shape::Oval;
    run(cx, &|view, window, cx| {
        view.take_pen(Drawn::Shape(shape), window, cx)
    });
    let corner = at(cx, &workspace, 405., 210.);
    let across = at(cx, &workspace, 555., 330.);
    drag(cx, window, (corner, across), Modifiers::default());
    let oval = |more: &str| {
        format!(
            "[text] {{shape=oval fill=accent align=center vertical=middle at=6.75,3.5 box=2.5x2{more}}}\n"
        )
    };
    assert_eq!(text(cx, &workspace), with(&oval("")));
    run(cx, &|view, window, cx| {
        view.run_for_slides(Command::SendToBack, window, cx)
    });
    assert_eq!(text(cx, &workspace), with(&oval(" layer=-1")));
    run(cx, &|view, window, cx| {
        view.run_for_slides(Command::LineUpLeft, window, cx)
    });
    let lined = oval(" layer=-1").replace("at=6.75,3.5", "at=0,3.5");
    assert_eq!(text(cx, &workspace), with(&lined));
    cx.simulate_keystrokes(window, "secondary-z secondary-z secondary-z");
    assert_eq!(text(cx, &workspace), DECK);
}

#[gpui_kit::test]
fn cells_are_chosen_and_look_and_columns_are_pulled(cx: &mut TestAppContext) {
    let table = "|= Buyer |= Offer |= Date |\n| Alder | 4.2 | May |\n| Birch | 4.6 | June |\n";
    let deck = format!("::: slide\n{table}:::\n");
    let (_directory, window, workspace) = open_text(cx, &deck);
    let cell = |cx: &TestAppContext, row: usize, column: usize| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let (x, y) = view.middle_of_cell(row, column);
            view.on_window(0, x, y)
        })
    };
    let run = |cx: &mut TestAppContext, command| {
        cx.update_window(window, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run(command, window, cx));
        })
        .unwrap();
        draw(cx, window);
    };
    let undo = |cx: &mut TestAppContext, was: &str| {
        cx.simulate_keystrokes(window, "secondary-z");
        draw(cx, window);
        assert_eq!(text(cx, &workspace), was);
    };
    let from = cell(cx, 1, 1);
    mouse(cx, window).simulate_click(from, Modifiers::default());
    draw(cx, window);
    // A drag from one cell to another chooses them, and nothing else.
    let to = cell(cx, 2, 2);
    drag(cx, window, (from, to), Modifiers::default());
    assert_eq!(text(cx, &workspace), deck);
    run(cx, Command::Bold);
    let bold = deck
        .replace("| 4.2 | May |", "| **4.2** | **May** |")
        .replace("| 4.6 | June |", "| **4.6** | **June** |");
    assert_eq!(text(cx, &workspace), bold);
    undo(cx, &deck);

    // A colour of the panel is for them alone.
    run(cx, Command::ShowFormat);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        let bounds = cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds()
        });
        let at = bounds.unwrap().center();
        mouse(cx, window).simulate_click(at, Modifiers::default());
        draw(cx, window);
    };
    click(cx, "format-fill-accent");
    let fill = "{fill=accent}";
    let filled = deck
        .replace("| 4.2 | May |", &format!("| 4.2 {fill} | May {fill} |"))
        .replace("| 4.6 | June |", &format!("| 4.6 {fill} | June {fill} |"));
    assert_eq!(text(cx, &workspace), filled);
    undo(cx, &deck);
    click(cx, "slides-edges-top");
    let lined = deck.replace("| 4.2 | May |", "| 4.2 {top=thin} | May {top=thin} |");
    assert_eq!(text(cx, &workspace), lined);
    undo(cx, &deck);

    // Copied cells go into the cells that are chosen, and what is not there is not lost.
    cx.simulate_keystrokes(window, "secondary-c");
    let first = cell(cx, 0, 0);
    drag(cx, window, (cell(cx, 1, 0), first), Modifiers::default());
    cx.simulate_keystrokes(window, "secondary-v");
    draw(cx, window);
    let pasted = "|= 4.2 |= May |= Date |\n| 4.6 | June | May |\n| Birch | 4.6 | June |\n";
    assert_eq!(text(cx, &workspace), deck.replace(table, pasted));
    undo(cx, &deck);

    // The line between two columns is pulled in one step. The key empties cells.
    run(cx, Command::TableEqualColumns);
    let equal = text(cx, &workspace);
    let (left, right) = (cell(cx, 1, 0), cell(cx, 1, 1));
    let edge = left + (right - left) / 2.;
    drag(cx, window, (edge, right), Modifiers::default());
    let pulled = text(cx, &workspace);
    assert!(pulled.contains("|= Buyer {width=50%} |= Offer {width=16%} |= Date {width=34%} |"));
    undo(cx, &equal);
    cx.simulate_keystrokes(window, "secondary-a delete");
    draw(cx, window);
    assert!(text(cx, &workspace).contains("|  |  |  |\n"));
    undo(cx, &equal);
}

/// Presses and lets go, for the `count`th time at this place.
pub(super) fn press(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    at: Point<Pixels>,
    count: usize,
) {
    let mut mouse = mouse(cx, window);
    mouse.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: count,
        first_mouse: false,
    });
    mouse.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: count,
    });
    draw(cx, window);
}

#[gpui_kit::test]
fn after_a_double_click_the_keys_are_for_the_words(cx: &mut TestAppContext) {
    let deck = "::: slide\n# Costs\n- Rent\n- Parking\n:::\n";
    let longer = deck.replace("- Parking\n", "- Parking\n- Water\n");
    // One that was not chosen, and one that was.
    for is_chosen in [false, true] {
        let (_directory, window, workspace) = open_text(cx, deck);
        let list = at(cx, &workspace, 75., 105.);
        if is_chosen {
            press(cx, window, list, 1);
        }
        press(cx, window, list, 1);
        press(cx, window, list, 2);
        cx.simulate_keystrokes(window, "end enter");
        cx.simulate_input(window, "Water");
        draw(cx, window);
        assert_eq!(text(cx, &workspace), longer, "chosen before: {is_chosen}");
    }
}

#[gpui_kit::test]
fn a_tap_shorter_than_a_frame_lets_go(cx: &mut TestAppContext) {
    let deck = "::: slide\n# Costs\n- Rent\n- Parking\n:::\n";
    let (_directory, window, workspace) = open_text(cx, deck);
    let position = at(cx, &workspace, 75., 105.);
    let button = MouseButton::Left;
    // Nothing is drawn between the two.
    cx.update_window(window, |_, window, cx| {
        let down = MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        let up = MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(PlatformInput::MouseUp(up), cx);
    })
    .unwrap();
    draw(cx, window);
    cx.simulate_keystrokes(window, "enter");
    draw(cx, window);
    cx.simulate_input(window, "Water");
    draw(cx, window);
    assert_eq!(
        text(cx, &workspace),
        deck.replace("- Rent\n- Parking", "- Water")
    );

    // Also a key that opens the text writes between its marks.
    cx.simulate_keystrokes(window, "escape");
    cx.simulate_input(window, "Light");
    draw(cx, window);
    assert_eq!(
        text(cx, &workspace),
        deck.replace("- Rent\n- Parking", "- Light")
    );
}

#[gpui_kit::test]
fn who_may_only_read_types_nothing_on_a_slide(cx: &mut TestAppContext) {
    let deck = "::: slide\n# Costs\n- Rent\n- Parking\n:::\n";
    let (_directory, window, workspace) = open_text(cx, deck);
    let view = workspace.read_with(cx, |workspace, _| workspace.tabs.active().unwrap().clone());
    view.update(cx, |view, _| view.role = Some(folio_room::Role::View));
    let list = at(cx, &workspace, 75., 105.);
    press(cx, window, list, 1);
    press(cx, window, list, 2);
    cx.simulate_input(window, "Water");
    draw(cx, window);
    let shown = view.read_with(cx, |view, cx| {
        let (_, editor) = view.slides_writing().unwrap();
        editor.read(cx).snapshot().text()
    });
    assert_eq!(shown, "- Rent\n- Parking");
    assert_eq!(text(cx, &workspace), deck);
}

#[gpui_kit::test]
fn a_double_click_beside_the_words_formats_a_shape(cx: &mut TestAppContext) {
    let shape = "[text] {shape=oval fill=accent at=6,5 box=4x3}\n  Words\n";
    let deck = DECK.replace("\n:::\n", &format!("\n{shape}:::\n"));
    let (_directory, window, workspace) = open_text(cx, &deck);
    let has_panel = |cx: &TestAppContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.panel_visible(crate::workspace::Panel::Format, cx)
        })
    };
    let beside = at(cx, &workspace, 520., 460.);
    let twice = |cx: &mut TestAppContext, at| {
        let mut mouse = mouse(cx, window);
        mouse.simulate_click(at, Modifiers::default());
        mouse.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        mouse.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 2,
        });
        draw(cx, window);
    };
    assert!(!has_panel(cx));
    twice(cx, beside);
    assert!(has_panel(cx));
    assert_eq!(text(cx, &workspace), deck);

    // A chosen colour, and then a number that is written with nothing else said, are a step each.
    let click = |cx: &mut TestAppContext, id: &'static str| {
        let bounds = cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds()
        });
        let mut at = bounds.unwrap().center();
        // What is below the edge of the panel is scrolled to.
        if at.y > px(650.) {
            mouse(cx, window).simulate_event(ScrollEvent {
                position: point(at.x, px(400.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
                ..Default::default()
            });
            draw(cx, window);
            let bounds = cx.update_window(window, |_, window, _| window.find(id).bounds());
            at = bounds.unwrap().center();
        }
        mouse(cx, window).simulate_click(at, Modifiers::default());
        draw(cx, window);
    };
    let filled = deck.replace("fill=accent ", "fill=#c62828 ");
    click(cx, "format-fill-#c62828");
    assert_eq!(text(cx, &workspace), filled);
    click(cx, "slides-thickness");
    cx.simulate_keystrokes(window, "secondary-a 3 enter");
    draw(cx, window);
    // It has a border then, or else nobody would see it.
    let thick = filled.replace("box=4x3}", "box=4x3 border=\"3 accent\"}");
    assert_eq!(text(cx, &workspace), thick);
    // Nothing is chosen, and then again: the fields have their numbers and units again.
    let empty = at(cx, &workspace, 850., 480.);
    mouse(cx, window).simulate_click(empty, Modifiers::default());
    draw(cx, window);
    let beside = at(cx, &workspace, 520., 460.);
    mouse(cx, window).simulate_click(beside, Modifiers::default());
    draw(cx, window);
    click(cx, "slides-thickness");
    cx.simulate_keystrokes(
        window,
        "end backspace backspace backspace backspace 4 enter",
    );
    let thicker = filled.replace("box=4x3}", "box=4x3 border=\"4 accent\"}");
    assert_eq!(text(cx, &workspace), thicker);
    // One step for each, back to the start.
    mouse(cx, window).simulate_click(empty, Modifiers::default());
    cx.simulate_keystrokes(window, "secondary-z secondary-z secondary-z");
    assert_eq!(text(cx, &workspace), deck);
}

#[gpui_kit::test]
fn a_picture_is_cropped_from_its_format_panel(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = dunce::canonicalize(directory.path())
        .unwrap()
        .join("Deal.folio");
    let deck = "::: slide\n![Site](assets/site.png) {at=2,2 box=8x4}\n:::\n";
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(160, 80, image::Rgba([40, 90, 160, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let slides = fixture(directory.path(), "Deal.fslides", deck.as_bytes());
    open_document(cx, window, &workspace, &slides);
    draw(cx, window);
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().read(cx);
        let root = tab.folio_path().unwrap();
        workspace.save_folio_as(&root, &path, window, cx).unwrap();
    });
    let mut folio = Folio::open(&path).unwrap();
    folio.add_asset("assets/site.png", png.get_ref()).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("again"));
    open_document(cx, window, &workspace, &path);
    draw(cx, window);

    let twice = |cx: &mut TestAppContext, at| {
        let mut mouse = mouse(cx, window);
        mouse.simulate_click(at, Modifiers::default());
        mouse.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        mouse.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 2,
        });
        draw(cx, window);
    };
    let is_cropping = |cx: &TestAppContext| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            view.slides_state().unwrap().is_cropping
        })
    };
    let crop = |cx: &mut TestAppContext| {
        let bounds = cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("format-crop").bounds()
        });
        let at = bounds.unwrap().center();
        mouse(cx, window).simulate_click(at, Modifiers::default());
        draw(cx, window);
    };
    let run = |cx: &mut TestAppContext, command| {
        cx.update_window(window, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run(command, window, cx));
        })
        .unwrap();
        draw(cx, window);
    };
    let middle = at(cx, &workspace, 360., 240.);
    mouse(cx, window).simulate_click(middle, Modifiers::default());
    draw(cx, window);
    // Two flips are none. Its own size is around the same middle.
    run(cx, Command::FlipAcross);
    let flipped = deck.replace("box=8x4", "box=8x4 flip=horizontal");
    assert_eq!(text(cx, &workspace), flipped);
    run(cx, Command::FlipAcross);
    assert_eq!(text(cx, &workspace), deck);
    run(cx, Command::ResetPictureSize);
    let own = deck.replace("at=2,2 box=8x4", "at=5,3.5 box=2x1");
    assert_eq!(text(cx, &workspace), own);
    cx.simulate_keystrokes(window, "secondary-z");
    draw(cx, window);
    assert_eq!(text(cx, &workspace), deck);
    run(cx, Command::EditPictureAlt);
    cx.simulate_keystrokes(window, "secondary-a");
    cx.simulate_input(window, "The [new] site");
    cx.simulate_keystrokes(window, "enter");
    draw(cx, window);
    let said = deck.replace("![Site]", "![The \\[new\\] site]");
    assert_eq!(text(cx, &workspace), said);
    run(cx, Command::Undo);
    assert_eq!(text(cx, &workspace), deck);
    // It is 480 points wide, from 120 to 600. A double click only opens the panel.
    let middle = at(cx, &workspace, 360., 240.);
    twice(cx, middle);
    assert!(!is_cropping(cx));
    crop(cx);
    assert!(is_cropping(cx));
    assert_eq!(text(cx, &workspace), deck);
    let (edge, to) = (
        at(cx, &workspace, 599., 240.),
        at(cx, &workspace, 479., 240.),
    );
    drag(cx, window, (edge, to), Modifiers::default());
    // What is left keeps its scale.
    let cropped = deck.replace("box=8x4", "box=6x4 crop=0,25,0,0");
    assert_eq!(text(cx, &workspace), cropped);
    // The frame goes over the picture, and it is still the same cropping.
    let to = at(cx, &workspace, 480., 240.);
    let held = at(cx, &workspace, 360., 240.);
    drag(cx, window, (held, to), Modifiers::default());
    let moved = deck.replace("at=2,2 box=8x4", "at=4,2 box=6x4 crop=0,0,0,25");
    assert_eq!(text(cx, &workspace), moved);
    assert!(is_cropping(cx));
    cx.simulate_keystrokes(window, "escape");
    draw(cx, window);
    assert!(!is_cropping(cx));
    // Once more: the cut is taken back, and the picture is as large as before.
    crop(cx);
    assert!(is_cropping(cx));
    let edge = at(cx, &workspace, 241., 240.);
    let to = at(cx, &workspace, 100., 240.);
    drag(cx, window, (edge, to), Modifiers::default());
    assert_eq!(text(cx, &workspace), deck);
    // A step for each, and what is undone is not cropped any more.
    for step in [&moved[..], &cropped[..], deck] {
        cx.simulate_keystrokes(window, "secondary-z");
        draw(cx, window);
        assert_eq!(text(cx, &workspace), step);
        assert!(!is_cropping(cx));
    }
}

#[gpui_kit::test]
fn what_is_added_moved_or_deleted_moves_nothing_else(cx: &mut TestAppContext) {
    let deck = "::: slide\n# Plan\n\nOne\n\nTwo\n\n[text] {fill=accent-20}\n  Three\n:::\n";
    let (_directory, window, workspace) = open_text(cx, deck);
    let place = |cx: &TestAppContext, words: &str| {
        let deck = slide_format::Deck::parse(&text(cx, &workspace));
        let out = folio_print::layout_slides(&deck, &Empty).unwrap();
        let slide = deck.slide(0).unwrap();
        let things = slide.root.all().into_iter();
        let mut things = things.filter(|thing| thing.lines.iter().any(|line| line == words));
        let rect = out.slides[0].get(things.next()?.id)?.rect;
        Some([rect.left, rect.top, rect.width].map(|side| side.round() as i32))
    };
    let (two, three) = (place(cx, "Two").unwrap(), place(cx, "Three").unwrap());
    let one = place(cx, "One").unwrap();

    // Pictures lie on one another, and nobody minds.
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap();
        tab.update(cx, |view, cx| {
            let picture = "![Site](assets/site.png)".to_owned();
            view.add_pictures(vec![picture.clone(), picture.clone(), picture], window, cx);
        });
    });
    draw(cx, window);
    let added = text(cx, &workspace);
    assert_eq!(added.matches("![Site](assets/site.png) {at=").count(), 3);
    let without: Vec<_> = added
        .lines()
        .filter(|line| !line.starts_with('!'))
        .collect();
    assert_eq!(without, deck.lines().collect::<Vec<_>>());
    let parsed = slide_format::Deck::parse(&added);
    let problems = folio_print::check_slides(&parsed, &Empty);
    let covers = problems
        .iter()
        .filter(|problem| problem.message.contains("covers"));
    assert_eq!(covers.count(), 0);
    cx.simulate_keystrokes(window, "secondary-z secondary-z secondary-z");
    assert_eq!(text(cx, &workspace), deck);

    // The text in the layout goes where it is let go of, and those below it stay.
    draw(cx, window);
    let from = at(cx, &workspace, one[0] as f32 + 8., one[1] as f32 + 8.);
    let to = at(cx, &workspace, 500., 400.);
    drag(cx, window, (from, to), Modifiers::default());
    assert_ne!(place(cx, "One").unwrap(), one);
    assert_eq!(place(cx, "Two").unwrap(), two);
    assert_eq!(place(cx, "Three").unwrap(), three);
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), deck);

    // So they do when it is deleted.
    draw(cx, window);
    mouse(cx, window).simulate_click(from, Modifiers::default());
    cx.simulate_keystrokes(window, "delete");
    draw(cx, window);
    assert_eq!(place(cx, "One"), None);
    assert_eq!(place(cx, "Two").unwrap(), two);
    assert_eq!(place(cx, "Three").unwrap(), three);
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), deck);
}

#[gpui_kit::test]
fn a_presentation_is_a_part_of_its_folio(cx: &mut TestAppContext) {
    let (directory, window, workspace) = open(cx);
    let path = dunce::canonicalize(directory.path())
        .unwrap()
        .join("Deal.folio");
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().read(cx);
        let root = tab.folio_path().unwrap();
        workspace.save_folio_as(&root, &path, window, cx).unwrap();
    });
    let folio = Folio::open(&path).unwrap();
    let parts = folio.parts();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].kind(), PartKind::Slides);
    let saved = folio.document_text(parts[0].file()).unwrap();
    assert_eq!(saved, DECK);

    // It is what opens when the folio has no document.
    let (window, workspace) = open_workspace(cx, &directory.path().join("again"));
    open_document(cx, window, &workspace, &path);
    draw(cx, window);
    assert_eq!(text(cx, &workspace), DECK);
}

#[gpui_kit::test]
fn a_powerpoint_file_opens_as_a_folio_and_goes_into_another(cx: &mut TestAppContext) {
    struct Files(Vec<u8>);
    impl folio_format::Resources for Files {
        fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
            Ok(self.0.clone())
        }
    }
    let mut picture = Vec::new();
    image::RgbImage::new(4, 2)
        .write_to(
            &mut std::io::Cursor::new(&mut picture),
            image::ImageFormat::Bmp,
        )
        .unwrap();
    let source = DECK.replace("|= Buyer", "![](assets/mine.bmp)\n|= Buyer");
    let deck = slide_format::Deck::parse(&source);
    let made = slide_powerpoint::export(&deck, &Files(picture), &[]).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let powerpoint = fixture(directory.path(), "Board deck.pptx", &made.bytes);
    open_document(cx, window, &workspace, &powerpoint);
    draw(cx, window);
    let first = text(cx, &workspace);
    assert!(first.contains("# What is left to do"), "{first}");

    // It is a folio that is not saved yet, beside a file that nobody touched.
    let path = dunce::canonicalize(directory.path())
        .unwrap()
        .join("Deal.folio");
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().read(cx);
        let root = tab.folio_path().unwrap();
        assert_ne!(root.parent(), powerpoint.parent());
        assert_eq!(root.file_name().unwrap(), "Board deck.folio");
        workspace.save_folio_as(&root, &path, window, cx).unwrap();
        workspace.add_powerpoint_file(&path, &powerpoint, window, cx);
    });
    draw(cx, window);
    assert_eq!(fs::read(&powerpoint).unwrap(), made.bytes);
    let folio = Folio::open(&path).unwrap();
    let [one, two] = folio.parts() else {
        panic!("{:?}", folio.parts());
    };
    assert_eq!((one.name(), two.name()), ("Board deck", "Board deck"));
    let [one, two] = [one, two].map(|part| folio.document_text(part.file()).unwrap());
    // Each has its own picture.
    let picture = |text: &str| {
        let from = text.find("assets/").unwrap();
        text[from..].split(')').next().unwrap().to_owned()
    };
    assert_ne!(picture(&one), picture(&two));
    assert_eq!(one, first);
    assert_eq!(two, one.replace(&picture(&one), &picture(&two)));
    assert_eq!(
        folio.asset_bytes(&picture(&one)).unwrap(),
        folio.asset_bytes(&picture(&two)).unwrap()
    );
    assert_eq!(text(cx, &workspace), two);

    let copy = directory.path().join("Copy.pptx");
    cx.dispatch_action(window, commands::ExportPowerPoint);
    let to = copy.clone();
    cx.simulate_new_path_selection(|_| Some(to));
    cx.run_until_parked();
    let copy = slide_powerpoint::import(&fs::read(copy).unwrap(), &|_| false).unwrap();
    assert_eq!(copy.source, first);
}

#[gpui_kit::test]
fn every_command_can_be_asked_of_a_slide(cx: &mut TestAppContext) {
    let (_directory, window, workspace) = open(cx);
    for command in Command::ALL {
        // These wait for a person, or leave.
        if *command == Command::Quit || command.label().ends_with('…') {
            continue;
        }
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.dismiss_overlay(window, cx);
            let is_slides =
                |tab: &Entity<crate::document_view::DocumentView>| tab.read(cx).is_slides();
            let tab = workspace.tabs.entries().iter().find(|tab| is_slides(tab));
            let Some(id) = tab.map(Entity::entity_id) else {
                return workspace.run(Command::NewPresentation, window, cx);
            };
            workspace.activate_tab(TabId::Document(id), window, cx);
            workspace.run(Command::ShowRichText, window, cx);
        });
        draw(cx, window);
        let on_slide = at(cx, &workspace, 200., 100.);
        mouse(cx, window).simulate_click(on_slide, Modifiers::default());
        draw(cx, window);
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(*command, window, cx);
        });
        draw(cx, window);
    }
}

#[gpui_kit::test]
fn what_lies_beside_a_slide_takes_no_room_until_somebody_wants_it(cx: &mut TestAppContext) {
    let deck = "::: slide\n# First\n:::\n\n::: slide\n[text] {shape=oval fill=accent at=6,3 box=3x2}\n\
                [text] {fill=accent at=1,-4 box=4x3}\n  Parked\n:::\n";
    let (_directory, window, workspace) = open_text(cx, deck);
    workspace.update(cx, |workspace, cx| {
        workspace.tabs.active().unwrap().update(cx, |view, cx| {
            view.set_slides_zoom(Some(20), cx);
        });
    });
    draw(cx, window);
    let on = |cx: &TestAppContext, x, y| on_slide(cx, &workspace, 1, (x, y));
    let between = |cx: &TestAppContext| on(cx, 0., 0.).y - at(cx, &workspace, 0., 540.).y;
    let near = between(cx);
    assert!(near < px(80.), "{near:?}");
    // Nobody takes what is not seen, not even with all that is chosen.
    let held = Modifiers {
        platform: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    mouse(cx, window).simulate_click(on(cx, 450., 240.), Modifiers::default());
    cx.simulate_keystrokes(window, "secondary-a");
    draw(cx, window);
    let down = (on(cx, 450., 240.), on(cx, 450., 300.));
    drag(cx, window, down, held);
    assert_eq!(text(cx, &workspace), deck.replace("at=6,3", "at=6,4"));

    // What somebody puts there stays in sight with the rest, and can be taken back.
    let out = (on(cx, 450., 300.), on(cx, 450., 660.));
    drag(cx, window, out, held);
    assert_eq!(text(cx, &workspace), deck.replace("at=6,3", "at=6,10"));
    draw(cx, window);
    assert!(between(cx) > near + px(20.), "{:?}", between(cx));
    let back = (on(cx, 450., 660.), on(cx, 450., 240.));
    drag(cx, window, back, held);
    assert_eq!(text(cx, &workspace), deck);
}

#[gpui_kit::test]
fn what_moves_is_written_ordered_and_undone_one_step_each(cx: &mut TestAppContext) {
    use slide_format::motion::{Act, Effect, MotionLook};
    let slide = |list: &str, shape: &str| {
        format!(
            "::: slide\n[text] {{at=1,1 box=6x3{list}}}\n  - One\n  - Two\n\
             [text] {{shape=oval at=9,1 box=3x3{shape}}}\n  Pay\n:::\n"
        )
    };
    let deck = slide("", "");
    let (_directory, window, workspace) = open_text(cx, &deck);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        let bounds = cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds()
        });
        let at = bounds.unwrap().center();
        mouse(cx, window).simulate_click(at, Modifiers::default());
        draw(cx, window);
    };
    let animate = |cx: &mut TestAppContext, act, effect| {
        cx.update_window(window, |_, window, cx| {
            let view = workspace.read(cx).tabs.active().unwrap().clone();
            let look = MotionLook::new(effect);
            view.update(cx, |view, cx| view.animate(act, look, window, cx));
        })
        .unwrap();
        draw(cx, window);
    };
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.run(Command::ShowAnimations, window, cx);
        });
    })
    .unwrap();
    draw(cx, window);
    let mut steps = vec![deck.clone()];
    let mut now = |cx: &mut TestAppContext, list: &str, shape: &str| {
        let text = text(cx, &workspace);
        assert_eq!(text, slide(list, shape));
        steps.push(text);
    };

    let list = at(cx, &workspace, 100., 75.);
    mouse(cx, window).simulate_click(list, Modifiers::default());
    draw(cx, window);
    animate(cx, Act::Enter, Effect::Fade);
    now(cx, " enter=\"1 fade\"", "");
    // The arrows choose in an open menu, and leave what is on the slide where it is.
    click(cx, "motion-panel-add");
    cx.simulate_keystrokes(window, "down right escape");
    assert_eq!(text(cx, &workspace), slide(" enter=\"1 fade\"", ""));
    // Each paragraph has a click of its own.
    click(cx, "motion-one-by-one");
    now(cx, " enter=\"1 fade one-by-one\"", "");

    // What comes next waits for all of them, however many they are.
    let shape = at(cx, &workspace, 630., 150.);
    mouse(cx, window).simulate_click(shape, Modifiers::default());
    draw(cx, window);
    animate(cx, Act::Emphasis, Effect::Pulse);
    now(cx, " enter=\"1 fade one-by-one\"", " emphasis=\"2 pulse\"");
    // Another way to come takes the place of the one that is there.
    animate(cx, Act::Enter, Effect::Zoom);
    animate(cx, Act::Enter, Effect::Wipe);
    cx.simulate_keystrokes(window, "secondary-z secondary-z");
    draw(cx, window);
    click(cx, "motion-remove");
    now(cx, " enter=\"1 fade one-by-one\"", "");

    for was in steps.iter().rev().skip(1) {
        cx.simulate_keystrokes(window, "secondary-z");
        draw(cx, window);
        assert_eq!(text(cx, &workspace), *was);
    }
}

/// What stands in the layout can be ordered, lined up, turned and grouped like all else, and
/// nothing else on the slide moves.
#[gpui_kit::test]
fn the_times_of_a_rehearsal_are_one_step(cx: &mut TestAppContext) {
    let deck =
        "::: slide {transition=\"fade 1s\"}\n# One\n:::\n\n::: slide {next=5s}\n# Two\n:::\n";
    let (_directory, window, workspace) = open_text(cx, deck);
    let view = cx.read(|cx| workspace.read(cx).tabs.active().unwrap().clone());
    let times = [(0, 8_200), (1, 300)];
    let times = times.map(|(slide, time)| (slide, std::time::Duration::from_millis(time)));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.keep_times(&times.into_iter().collect(), window, cx)
        });
    })
    .unwrap();
    // Coming in takes a second of it, and no slide is there for nothing.
    let kept = deck
        .replace("1s\"}", "1s\" next=7s}")
        .replace("next=5s", "next=1s");
    assert_eq!(text(cx, &workspace), kept);
    cx.dispatch_action(window, crate::commands::Undo);
    assert_eq!(text(cx, &workspace), deck);
}

#[gpui_kit::test]
fn things_of_the_layout_are_arranged_and_slides_are_chosen_together(cx: &mut TestAppContext) {
    let deck = "::: slide\n# One\n[text]\n  First\n[text]\n  Second\n:::\n\n\
                ::: slide\n# Two\n:::\n\n::: slide\n# Three\n:::\n";
    let (_directory, window, workspace) = open_text(cx, deck);
    let run = |cx: &mut TestAppContext, command| {
        cx.update_window(window, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run(command, window, cx));
        })
        .unwrap();
        draw(cx, window);
    };
    let choose = |cx: &mut TestAppContext, says: &[&str]| {
        update(cx, window, &workspace, |workspace, window, cx| {
            let tab = workspace.tabs.active().unwrap();
            tab.update(cx, |view, cx| view.choose_saying(says, window, cx));
        });
        draw(cx, window);
    };
    let head = |text: &str, says: &str| {
        let lines: Vec<_> = text.lines().collect();
        let at = lines.iter().position(|line| line.trim() == says).unwrap();
        lines[at - 1].to_owned()
    };
    // Each command is one step, and takes only what is chosen out of the layout.
    for (command, has) in [
        (Command::BringToFront, "at="),
        (Command::SendToBack, "layer=-1"),
        (Command::LineUpRight, "at="),
        (Command::RotateRight, "turn=90"),
        (Command::RotateLeft, "turn=-90"),
    ] {
        choose(cx, &["First"]);
        run(cx, command);
        let now = text(cx, &workspace);
        assert!(head(&now, "First").contains(has), "{now}");
        cx.simulate_keystrokes(window, "secondary-z");
        draw(cx, window);
        assert_eq!(text(cx, &workspace), deck);
    }
    choose(cx, &["First", "Second"]);
    run(cx, Command::GroupThings);
    let now = text(cx, &workspace);
    assert!(head(&now, "First").contains("group="), "{now}");
    assert!(head(&now, "Second").contains("group="), "{now}");
    cx.simulate_keystrokes(window, "secondary-z");
    draw(cx, window);
    assert_eq!(text(cx, &workspace), deck);

    choose(cx, &["First"]);
    run(cx, Command::Justify);
    assert_eq!(
        head(&text(cx, &workspace), "First"),
        "[text] {align=justify}"
    );
    cx.simulate_keystrokes(window, "secondary-z");
    draw(cx, window);

    choose(cx, &["First"]);
    run(cx, Command::InsertLink);
    update(cx, window, &workspace, |workspace, window, cx| {
        let Some(crate::workspace::Overlay::Link { input, .. }) = &workspace.overlay else {
            panic!("a field for the address");
        };
        let input = input.clone();
        input.update(cx, |input, cx| {
            input.set_value("https://example.com", window, cx);
        });
        workspace.confirm_link(window, cx);
    });
    cx.simulate_keystrokes(window, "escape");
    draw(cx, window);
    let linked = deck.replace("  First\n", "  [First](https://example.com)\n");
    assert_eq!(text(cx, &workspace), linked);
    run(cx, Command::Undo);
    assert_eq!(text(cx, &workspace), deck);

    // Without a thing the same key is for the slide.
    choose(cx, &[]);
    run(cx, Command::DuplicateThing);
    assert_eq!(text(cx, &workspace).matches("# One").count(), 2);
    cx.simulate_keystrokes(window, "secondary-z");
    draw(cx, window);
    assert_eq!(text(cx, &workspace), deck);

    // Two slides go behind the third one, and then away.
    let order = |cx: &TestAppContext| -> Vec<String> {
        let text = text(cx, &workspace);
        let titles = text.lines().filter_map(|line| line.strip_prefix("# "));
        titles.map(str::to_owned).collect()
    };
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap();
        tab.update(cx, |view, cx| view.pick_slides(&[0, 1], window, cx));
    });
    run(cx, Command::MoveSlideDown);
    assert_eq!(order(cx), ["Three", "One", "Two"]);
    run(cx, Command::MoveSlideUp);
    assert_eq!(text(cx, &workspace), deck);
    run(cx, Command::DeleteSlide);
    assert_eq!(order(cx), ["Three"]);
    cx.simulate_keystrokes(window, "secondary-z");
    draw(cx, window);
    assert_eq!(text(cx, &workspace), deck);
}

#[gpui_kit::test]
fn guides_are_put_dragged_and_taken_away_and_things_line_up_with_them(cx: &mut TestAppContext) {
    let slide = "::: slide\n[text] {at=2,2 box=4x2}\n  First\n:::\n";
    let (_directory, window, workspace) = open_text(cx, slide);
    let run = |cx: &mut TestAppContext, command| {
        cx.update_window(window, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run(command, window, cx));
        })
        .unwrap();
        draw(cx, window);
    };
    let pull = |cx: &mut TestAppContext, from: (f32, f32), to: (f32, f32), keys| {
        let from = at(cx, &workspace, from.0, from.1);
        let to = at(cx, &workspace, to.0, to.1);
        drag(cx, window, (from, to), keys);
        text(cx, &workspace)
    };
    let with = |guides: &str| format!("::: look {{guides={guides}}}\n:::\n\n{slide}");
    let held = Modifiers {
        platform: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    let free = Modifiers::default();

    // Before they are shown there is nothing to take, and showing them writes nothing.
    assert_eq!(pull(cx, (480., 480.), (606., 480.), free), slide);
    run(cx, Command::SlideGuides);
    assert_eq!(text(cx, &workspace), slide);
    assert_eq!(pull(cx, (480., 480.), (600., 480.), free), with("x10,y4.5"));
    assert_eq!(
        pull(cx, (600., 480.), (666., 480.), held),
        with("x11.1,y4.5")
    );
    // A thing goes to it.
    let now = pull(cx, (240., 180.), (789., 180.), free);
    assert!(now.contains("{at=11.1,2 box=4x2}"), "{now}");
    cx.simulate_keystrokes(window, "secondary-z");
    draw(cx, window);
    // Over the edge it goes away, and each of these was one step.
    let now = pull(cx, (100., 270.), (100., -30.), free);
    assert_eq!(now, with("x11.1"));
    run(cx, Command::AddLevelGuide);
    assert_eq!(text(cx, &workspace), with("x11.1,y4.5"));
    for guides in ["x11.1", "x11.1,y4.5", "x10,y4.5"] {
        cx.simulate_keystrokes(window, "secondary-z");
        draw(cx, window);
        assert_eq!(text(cx, &workspace), with(guides));
    }
    cx.simulate_keystrokes(window, "secondary-z");
    assert_eq!(text(cx, &workspace), slide);
}

#[gpui_kit::test]
fn a_thing_turns_by_single_degrees_and_with_shift_in_steps(cx: &mut TestAppContext) {
    let deck = "::: slide\n[text] {at=6,4 box=4x2}\n  First\n:::\n";
    let (_directory, window, workspace) = open_text(cx, deck);
    let middle = at(cx, &workspace, 480., 300.);
    mouse(cx, window).simulate_click(middle, Modifiers::default());
    draw(cx, window);
    let zoom = f32::from(at(cx, &workspace, 100., 0.).x - at(cx, &workspace, 0., 0.).x) / 100.;
    // The handle is above the middle of the top edge.
    let far = 60. * zoom + 5. + 26.;
    let round = |degrees: f32| {
        let (x, y) = degrees.to_radians().sin_cos();
        middle + gpui_kit::point(gpui_kit::px(x * far), gpui_kit::px(-y * far))
    };
    let turn = |cx: &mut TestAppContext, from: f32, to: f32, keys| {
        drag(cx, window, (round(from), round(to)), keys);
        text(cx, &workspace)
    };
    let with = |turn: &str| deck.replace("4x2", &format!("4x2 turn={turn}"));
    let (free, shift) = (Modifiers::default(), Modifiers::shift());
    assert_eq!(turn(cx, 0., 37., free), with("37"));
    // It goes on from where it is, also when the handle is not taken in its middle.
    assert_eq!(turn(cx, 40., 61., free), with("58"));
    assert_eq!(turn(cx, 58., 81., shift), with("75"));
    // Near upright it gets upright.
    assert_eq!(turn(cx, 75., 91.2, free), with("90"));
    assert_eq!(turn(cx, 90., 1., free), deck);
}

#[gpui_kit::test]
fn slides_show_their_printed_pages(cx: &mut TestAppContext) {
    let slide = |title: &str, hidden: &str| format!("::: slide{hidden}\n# {title}\n:::\n");
    let deck = slide("One", "") + &slide("Two", " {hidden}") + &slide("Three", "");
    let (_directory, window, workspace) = open_text(cx, &deck);
    let tab = cx.read(|cx| workspace.read(cx).tabs.active().unwrap().clone());
    let settle = |cx: &mut TestAppContext| (0..3).for_each(|_| draw(cx, window));
    let place = |cx: &TestAppContext| {
        cx.read(|cx| {
            let view = tab.read(cx);
            (view.slide_at_caret(cx), view.output.ready_page())
        })
    };
    let stage = cx.read(|cx| tab.read(cx).slides_zoom());
    cx.dispatch_action(window, commands::ToggleOutput);
    settle(cx);
    assert_eq!(place(cx), (0, Some((0, 2))));

    // The pages go to the slide that one works on. A hidden one has no page.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |view, cx| view.go_to_slide(2, window, cx));
    })
    .unwrap();
    settle(cx);
    assert_eq!(place(cx), (2, Some((1, 2))));
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |view, cx| view.go_to_slide(1, window, cx));
    })
    .unwrap();
    settle(cx);
    assert_eq!(place(cx), (1, Some((1, 2))));

    // A page goes to its slide. The size of the pages is not that of the slides.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |view, cx| {
            view.output.zoom = Some(150);
            window.focus(&view.output_focus, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_keystrokes(window, "home enter");
    settle(cx);
    assert_eq!(place(cx).0, 0);
    assert_eq!(cx.read(|cx| tab.read(cx).slides_zoom()), stage);

    // With every slide hidden no page is left, and one comes back with its slide.
    for (slide, pages) in [(0, 1), (2, 0), (2, 1)] {
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |view, cx| view.go_to_slide(slide, window, cx));
        })
        .unwrap();
        cx.dispatch_action(window, commands::HideSlide);
        settle(cx);
        let shown = cx.read(|cx| {
            let output = &tab.read(cx).output;
            output.shown.as_ref().map(|shown| shown.layout.page_count())
        });
        assert_eq!(shown, Some(pages));
    }
}
