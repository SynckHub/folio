//! Other ways to look at a book: folded, by its outline, and as plain text.
use gpui_kit::{
    AppContext as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext,
    point, px,
};

use super::{Desk, SELLERS};
use crate::{Command, Look};

impl Desk<'_> {
    /// Of the four sections of the example, with an empty line between them.
    fn folded(&mut self) -> [bool; 4] {
        self.view(|view, _, _| {
            assert_eq!(view.book.doc().tabs[view.tab].blocks.len(), 7);
            [0, 2, 4, 6].map(|block| view.is_folded(block))
        })
    }

    /// The caret goes after some words of the plain text.
    fn caret_after(&mut self, words: &str) {
        self.view(|view, window, cx| {
            let (text, _) = view.plain_text(cx).expect("the plain text");
            let at = text.find(words).expect("the words") + words.len();
            view.go_to_words(at..at, window, cx);
            view.focus_view(window, cx);
        });
        self.draw();
    }
}

#[gpui_kit::test]
fn a_folded_section_stays_as_it_is_and_opens_when_one_goes_to_it(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Terms!B1");
    desk.run(Command::Fold);
    assert_eq!(desk.folded(), [false, true, false, false]);
    assert_eq!(desk.text(), SELLERS);
    assert!(!desk.is_changed());

    // Another one is not touched by it, and it opens for the keys.
    desk.select("Sellers!B2");
    assert_eq!(desk.folded(), [false, true, false, false]);
    desk.select("Terms!B1");
    assert_eq!(desk.folded(), [false; 4]);
    desk.run(Command::Fold);
    desk.keys("down");
    assert_eq!(desk.folded(), [false; 4]);
    assert_eq!(desk.at(), "Terms!B2 10%");

    // What one changes is seen.
    desk.run(Command::Fold);
    desk.run(Command::ClearCells);
    assert_eq!(desk.folded(), [false; 4]);

    desk.run(Command::FoldAll);
    assert_eq!(desk.folded(), [true; 4]);
    desk.run(Command::UnfoldAll);
    assert_eq!(desk.folded(), [false; 4]);
}

#[gpui_kit::test]
fn the_outline_has_the_tabs_the_sections_and_the_headings(cx: &mut TestAppContext) {
    let words = "# Sale\n\nThe terms.\n\n## Price";
    let text = SELLERS.replace("Payments to the sellers.", words);
    let mut desk = Desk::open(cx, &text);
    let entries = desk.view(|view, _, _| view.outline());
    let labels: Vec<_> = entries
        .iter()
        .map(|entry| (entry.depth, entry.label.to_string()))
        .collect();
    let expected = [
        (0, "Book"),
        (1, "Sale"),
        (2, "Price"),
        (3, "Terms"),
        (3, "Sellers"),
        (3, "Notes"),
    ];
    assert_eq!(labels, expected.map(|(depth, label)| (depth, label.into())));

    desk.run(Command::FoldAll);
    desk.view(|view, window, cx| view.go_to_entry(&entries[4], window, cx));
    desk.draw();
    assert_eq!(desk.at(), "Sellers!A1 Seller");
    assert_eq!(desk.folded(), [true, true, false, true]);
    let here = desk.view(|view, window, cx| view.outline_place(&entries, window, cx));
    assert_eq!(here, 4);
    desk.view(|view, window, cx| view.go_to_entry(&entries[2], window, cx));
    desk.draw();
    assert_eq!(desk.folded(), [false, true, false, true]);
}

#[gpui_kit::test]
fn what_is_written_in_the_plain_text_is_in_the_book_at_once(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!C2");
    assert_eq!(desk.at(), "Sellers!C2 £50,000.00");
    desk.run(Command::ShowPlainText);
    assert_eq!(desk.text(), SELLERS);

    desk.caret_after("| Anna Ruiz | 400");
    desk.write("00");
    let changed = SELLERS.replace("| 4000", "| 400000");
    assert_eq!(desk.text(), changed);
    // Both letters are one step.
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
    let shown = desk.view(|view, _, cx| view.plain_text(cx).unwrap().0);
    assert_eq!(shown, SELLERS);
    desk.run(Command::Redo);
    assert_eq!(desk.text(), changed);

    desk.run(Command::ShowPage);
    assert_eq!(desk.at(), "Sellers!C2 £5,000,000.00");
}

#[gpui_kit::test]
fn a_place_in_the_plain_text_is_shown_in_the_sheet(cx: &mut TestAppContext) {
    const PAID: &str =
        "\n::: table Paid\nWho\nAmount {number}\n\n| Ben \\| Co | 480 |\n| Anna | 1250\n:::\n";
    let mut desk = Desk::open(cx, &format!("{SELLERS}{PAID}"));
    for (words, cell) in [
        ("| Anna Ruiz | 40", "Sellers!B2 4000"),
        ("| Ben Co", "Sellers!A3 Ben Cole"),
        ("| Ben \\| Co | 4", "Paid!B2 480"),
        ("| Anna | 1250", "Paid!B3 1250"),
        // What is no row of cells leads to its section.
        ("C2:C3 = B2", "Sellers!A1 Seller"),
    ] {
        desk.run(Command::ShowPlainText);
        desk.caret_after(words);
        desk.view(|view, window, cx| view.show_in_sheet(window, cx));
        desk.draw();
        assert!(!desk.view(|view, _, _| view.is_plain()));
        assert_eq!(desk.at(), cell);
    }
}

#[gpui_kit::test]
fn a_section_that_cannot_be_read_stays_as_it_was_written(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.run(Command::ShowPlainText);
    desk.caret_after("::: grid Terms {rows");
    desk.write("\"");
    let broken = SELLERS.replacen("{rows=2", "{rows\"=2", 1);
    assert_eq!(desk.text(), broken);
    let problem = desk.view(|view, _, _| view.plain_problem()).unwrap();
    assert!(problem.contains("Line 5:"), "{problem}");
    desk.keys("backspace");
    assert_eq!(desk.text(), SELLERS);
    assert_eq!(desk.view(|view, _, _| view.plain_problem()), None);
}

#[gpui_kit::test]
fn commands_for_cells_do_nothing_to_the_plain_text(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!B2");
    desk.run(Command::ShowPlainText);
    for command in Command::ALL {
        if !command.is_for_text() {
            desk.view(|view, window, cx| view.run(*command, window, cx));
            desk.draw();
        }
    }
    assert_eq!(desk.text(), SELLERS);
}

#[gpui_kit::test]
fn the_plain_text_keeps_other_line_ends(cx: &mut TestAppContext) {
    let text = SELLERS.replace('\n', "\r\n");
    let mut desk = Desk::open(cx, &text);
    desk.select("Sellers!A1");
    desk.run(Command::ShowPlainText);
    // The caret is where the section begins.
    let (shown, caret) = desk.view(|view, _, cx| view.plain_text(cx).unwrap());
    assert!(shown[caret..].starts_with("::: grid Sellers"));
    desk.caret_after("| Total");
    desk.write("s");
    assert_eq!(desk.text(), text.replace("| Total", "| Totals"));
}

#[gpui_kit::test]
fn what_was_just_written_in_a_long_plain_text_is_not_lost(cx: &mut TestAppContext) {
    let text = format!("{SELLERS}\n{}", "Some more words.\n".repeat(5_000));
    let mut desk = Desk::open(cx, &text);
    desk.run(Command::ShowPlainText);
    desk.caret_after("| Anna Ruiz | 4000");
    desk.write("0");
    let changed = text.replace("| 4000", "| 40000");
    assert!(desk.is_changed());
    // The book reads it again after a pause, or when it is needed.
    desk.view(|view, _, cx| view.take_plain(cx));
    assert_eq!(desk.text(), changed);
}

impl Desk<'_> {
    /// What a trackpad sends with the pointer over the first grid.
    fn swipe(&mut self, phase: TouchPhase, x: f32, y: f32) {
        self.wheel(phase, ScrollDelta::Pixels(point(px(x), px(y))), false);
    }

    fn wheel(&mut self, touch_phase: TouchPhase, delta: ScrollDelta, shift: bool) {
        let position = self.view(|view, _, _| view.middle_of_first_grid());
        let event = PlatformInput::Scroll(ScrollEvent {
            position,
            delta,
            touch_phase,
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
            ..Default::default()
        });
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(event, cx)
            })
            .unwrap();
        self.draw();
    }

    fn scrolled(&mut self) -> (f64, f64) {
        self.view(|view, _, _| view.scrolled())
    }
}

/// A sheet that is longer and wider than the window.
fn large_sheet() -> String {
    let row = format!("|{}\n", " 7 |".repeat(60));
    format!("::: grid Large\n\n{}:::\n", row.repeat(400))
}

#[gpui_kit::test]
fn one_can_scroll_down_after_a_swipe_that_ended_sideways(cx: &mut TestAppContext) {
    use TouchPhase::{Ended, Moved, Started};
    let mut desk = Desk::open(cx, &large_sheet());
    let ends: [&[(TouchPhase, f32, f32)]; 4] = [
        // The fingers turn before they lift, or while they do.
        &[(Moved, -60., -4.), (Ended, 0., 0.)],
        &[(Ended, -60., -4.)],
        // The page goes on by itself, and turns at the end.
        &[(Ended, 0., 0.), (Moved, 0., -8.), (Moved, -6., -1.)],
        // A mouse has no phases.
        &[(Moved, 0., -8.), (Moved, -60., 0.)],
    ];
    for end in ends {
        desk.swipe(Started, 0., -20.);
        desk.swipe(Moved, 0., -40.);
        for (phase, x, y) in end {
            desk.swipe(*phase, *x, *y);
        }
        desk.wait(1);
        let (before, _) = desk.scrolled();
        desk.swipe(Started, 0., -20.);
        desk.swipe(Moved, 0., -40.);
        desk.swipe(Ended, 0., 0.);
        assert_eq!(desk.scrolled().0, before + 60., "after {end:?}");
        desk.wait(1);
    }
}

// Elsewhere the wheel does not say when a swipe begins and ends.
#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn a_swipe_keeps_the_way_it_began(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &large_sheet());
    desk.swipe(TouchPhase::Started, -20., -3.);
    desk.swipe(TouchPhase::Moved, -10., -14.);
    desk.swipe(TouchPhase::Moved, -30., 0.);
    desk.swipe(TouchPhase::Ended, 0., 0.);
    // It goes on by itself for a while.
    desk.swipe(TouchPhase::Moved, -10., -12.);
    assert_eq!(desk.scrolled(), (0., 70.));

    desk.swipe(TouchPhase::Started, 0., -20.);
    desk.swipe(TouchPhase::Moved, -14., -10.);
    desk.swipe(TouchPhase::Ended, 0., 0.);
    assert_eq!(desk.scrolled(), (30., 70.));
}

#[gpui_kit::test]
fn the_shift_key_turns_the_wheel_of_a_mouse(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &large_sheet());
    let step = ScrollDelta::Lines(point(0., -1.));
    desk.wheel(TouchPhase::Moved, step, false);
    let (line, _) = desk.scrolled();
    assert!(line > 0.);
    desk.wheel(TouchPhase::Moved, step, true);
    desk.wheel(TouchPhase::Moved, step, true);
    assert_eq!(desk.scrolled(), (line, 80.));
    // At once, without a pause.
    desk.wheel(TouchPhase::Moved, step, false);
    assert_eq!(desk.scrolled(), (2. * line, 80.));
}

#[gpui_kit::test]
fn no_way_to_swipe_stops_the_page(cx: &mut TestAppContext) {
    use TouchPhase::{Ended, Moved, Started};
    let mut desk = Desk::open(cx, &large_sheet());
    let mut seed = 7_u32;
    let mut pick = |most: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) % most
    };
    for turn in 0..60 {
        let mut packets = Vec::new();
        for _ in 0..=pick(7) {
            let phase = [Started, Moved, Moved, Moved, Ended][pick(5) as usize];
            let by = [0., -1., 9., -30., 45.];
            let (x, y) = (by[pick(5) as usize], by[pick(5) as usize]);
            let shift = pick(8) == 0;
            desk.wheel(phase, ScrollDelta::Pixels(point(px(x), px(y))), shift);
            packets.push((phase, x, y, shift));
        }
        desk.wait(1);
        let (before, _) = desk.scrolled();
        // Away from the top, where there is nowhere to go.
        let by = if before < 1_000. { -40. } else { 40. };
        desk.swipe(Started, 0., by);
        desk.swipe(Moved, 0., by);
        desk.swipe(Ended, 0., 0.);
        let moved = desk.scrolled().0 - before;
        assert_eq!(moved, f64::from(-2. * by), "turn {turn}, after {packets:?}");
        desk.wait(1);
    }
}

impl Desk<'_> {
    /// The middle of the strip beside a block, at its name.
    pub(super) fn beside(&mut self, block: usize) -> Point<Pixels> {
        self.view(|view, _, _| view.beside(block))
    }

    fn pointer(&mut self, event: PlatformInput) {
        let mut cx = VisualTestContext::from_window(self.window, self.cx);
        cx.update(|window, cx| {
            window.dispatch_event(event, cx);
        });
        self.draw();
    }

    /// Takes something and goes to another place in steps, and holds it there.
    fn hold(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let button = MouseButton::Left;
        self.pointer(PlatformInput::MouseMove(MouseMoveEvent {
            position: from,
            ..Default::default()
        }));
        self.pointer(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: from,
            click_count: 1,
            ..Default::default()
        }));
        for part in 1..=6 {
            self.pointer(PlatformInput::MouseMove(MouseMoveEvent {
                position: from + (to - from) * (part as f32 / 6.),
                pressed_button: Some(button),
                ..Default::default()
            }));
        }
    }

    fn let_go(&mut self, position: Point<Pixels>) {
        self.pointer(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }));
    }

    pub(super) fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.hold(from, to);
        self.let_go(to);
    }
}

#[gpui_kit::test]
fn whole_columns_and_rows_are_added_and_moved_at_their_heads(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!B2");
    let id = desk.view(|view, _, _| view.active().unwrap().0);
    let heads = |desk: &mut Desk, column, at| desk.view(|view, _, _| view.heads_of(id, column, at));
    // The circle adds one there, over the title too.
    let (add, _) = heads(&mut desk, true, 2);
    desk.drag(add, add);
    assert_eq!(desk.at(), "Sellers!B1 ");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
    // The dots take the column along, and a click on them only selects it.
    let ((_, grip), (_, first)) = (heads(&mut desk, true, 2), heads(&mut desk, true, 1));
    desk.drag(grip, grip);
    assert!(!desk.is_changed());
    let name = desk.at();
    desk.drag(grip, first - point(px(20.), px(0.)));
    assert_eq!(desk.at(), name.replace("B1", "A1"));
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
    let ((_, grip), (_, last)) = (heads(&mut desk, false, 2), heads(&mut desk, false, 3));
    desk.drag(grip, last + point(px(0.), px(8.)));
    assert_ne!(desk.text(), SELLERS);
    desk.run(Command::Undo);
    // Escape leaves it where it was.
    desk.hold(grip, last + point(px(0.), px(8.)));
    desk.keys("escape");
    desk.let_go(last);
    assert_eq!(desk.text(), SELLERS);
}

/// The number beside the pointer is the one that the file gets.
#[gpui_kit::test]
fn a_size_is_seen_while_it_is_dragged(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Sellers!B2");
    let id = desk.view(|view, _, _| view.active().unwrap().0);
    for (column, attribute) in [(true, "width"), (false, "height")] {
        let edge = desk.view(|view, _, _| view.edge_of(id, column, 2));
        let along = |by: f32| match column {
            true => edge + point(px(by), px(0.)),
            false => edge + point(px(0.), px(by)),
        };
        desk.hold(edge, along(12.));
        let near = desk.view(|view, _, _| view.drag_tip(id).unwrap());
        desk.hold(edge, along(30.));
        let tip = desk.view(|view, _, _| view.drag_tip(id).unwrap());
        assert_ne!(near, tip);
        desk.let_go(along(30.));
        let size = tip.rsplit(' ').next().unwrap();
        assert!(
            desk.text().contains(&format!("{attribute}={size}")),
            "{tip}"
        );
        assert!(desk.view(|view, _, _| view.drag_tip(id).is_none()));
        desk.run(Command::Undo);
        assert_eq!(desk.text(), SELLERS);
        // Nothing is left of it.
        desk.hold(edge, along(-2000.));
        assert_eq!(desk.view(|view, _, _| view.drag_tip(id).unwrap()), "Hidden");
        desk.keys("escape");
        desk.let_go(edge);
        assert_eq!(desk.text(), SELLERS);
    }
}

/// The parts of the example in another order.
fn parts(order: [usize; 4]) -> String {
    let at = |words: &str| SELLERS.find(words).unwrap();
    let (terms, sellers, last) = (at("::: grid T"), at("::: grid S"), at("::: text N"));
    let parts = [
        &SELLERS[..terms - 1],
        &SELLERS[terms..sellers - 1],
        &SELLERS[sellers..last - 1],
        &SELLERS[last..],
    ];
    order.map(|part| parts[part]).join("\n")
}

#[gpui_kit::test]
fn a_section_goes_where_one_drags_it(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    desk.select("Terms!B1");
    assert_eq!(parts([0, 1, 2, 3]), SELLERS);
    let (terms, sellers, last) = (desk.beside(2), desk.beside(4), desk.beside(6));
    desk.drag(sellers, terms);
    assert_eq!(desk.text(), parts([0, 2, 1, 3]));
    assert_eq!(desk.at(), "Terms!B1 12.5");
    assert_eq!(desk.folded(), [false; 4]);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
    desk.run(Command::Redo);
    assert_eq!(desk.text(), parts([0, 2, 1, 3]));
    desk.run(Command::Undo);

    // By its name too, and to the end.
    let name = terms + point(px(100.), px(0.));
    desk.drag(name, last + point(px(80.), px(60.)));
    assert_eq!(desk.text(), parts([0, 2, 3, 1]));
    desk.run(Command::Undo);

    // The text at the end, to between the sections.
    desk.drag(last, sellers);
    assert_eq!(desk.text(), parts([0, 1, 3, 2]));
    desk.run(Command::Undo);
    assert_eq!(desk.text(), SELLERS);
}

#[gpui_kit::test]
fn a_section_that_is_not_taken_anywhere_stays(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    let (terms, sellers) = (desk.beside(2), desk.beside(4));
    let clean = |desk: &mut Desk| {
        assert_eq!(desk.text(), SELLERS);
        assert!(!desk.is_changed());
    };
    // To where it is, on its own fold sign, and with the Escape key.
    desk.drag(sellers, sellers + point(px(200.), px(30.)));
    clean(&mut desk);
    desk.drag(sellers, sellers + point(px(5.), px(3.)));
    assert_eq!(desk.folded(), [false; 4]);
    clean(&mut desk);
    desk.hold(sellers, terms);
    desk.keys("escape");
    desk.let_go(terms);
    clean(&mut desk);

    // A click on the sign folds, one under it goes to the section.
    desk.drag(sellers, sellers);
    assert_eq!(desk.folded(), [false, false, true, false]);
    desk.drag(sellers, sellers);
    let under = sellers + point(px(0.), px(40.));
    desk.drag(under, under);
    assert_eq!(desk.folded(), [false; 4]);
    assert_eq!(desk.at(), "Sellers!A1 Seller");
    clean(&mut desk);
}

#[gpui_kit::test]
fn a_folded_text_is_still_folded_where_it_goes(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, SELLERS);
    let last = desk.beside(6);
    desk.drag(last, last);
    assert_eq!(desk.folded(), [false, false, false, true]);
    let sellers = desk.beside(4);
    desk.drag(last, sellers);
    assert_eq!(desk.text(), parts([0, 1, 3, 2]));
    let folded = desk.view(|view, _, _| [0, 2, 4, 6].map(|block| view.is_folded(block)));
    assert_eq!(folded, [false, false, true, false]);
}

#[gpui_kit::test]
fn the_page_goes_on_while_a_section_is_dragged_past_its_edge(cx: &mut TestAppContext) {
    let first = "::: grid First {rows=2 columns=1}\n| 1\n| 2\n:::\n";
    let large = large_sheet();
    let mut desk = Desk::open(cx, &format!("{first}\n{large}"));
    let from = desk.beside(0);
    let bottom = desk.view(|view, _, _| view.page_bottom());
    let down = point(from.x, bottom - px(4.));
    desk.hold(from, down);
    let mut before = 0.;
    for _ in 0..5 {
        desk.pointer(PlatformInput::MouseMove(MouseMoveEvent {
            position: down,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        }));
        let (now, sideways) = desk.scrolled();
        assert_eq!(sideways, 0.);
        assert!(now > before, "{now} after {before}");
        before = now;
    }
    // In the lower half of what one sees of the other, it goes after that.
    desk.let_go(down);
    assert_eq!(desk.text(), format!("{large}\n{first}"));
}

#[gpui_kit::test]
fn the_texts_are_as_wide_as_the_window_says(cx: &mut TestAppContext) {
    let words = "Many words that go on and on. ".repeat(30);
    let mut desk = Desk::open(cx, &format!("::: text T\n{words}\n:::\n"));
    let heights = [Some(300.), Some(560.), None].map(|width| {
        desk.with(|_, _, cx| cx.global_mut::<Look>().text_width = width);
        desk.draw();
        desk.view(|view, _, _| view.height_of(0))
    });
    assert!(
        heights.is_sorted_by(|narrow, wide| narrow > wide),
        "{heights:?}"
    );
}

#[gpui_kit::test]
fn the_numbers_of_the_groups_open_and_fold_each_depth(cx: &mut TestAppContext) {
    let mut desk = Desk::open(
        cx,
        "::: grid Plan {rows=8 columns=8}\n2:5 {level=1}\n3:4 {level=2}\nB:C {level=1}\n:::\n",
    );
    let folded = |desk: &mut Desk, is_column: bool| {
        desk.view(|view, _, _| {
            let id = view.active().expect("a cell").0;
            let shape = view.frame_of(id).shape.clone();
            let lines = match is_column {
                true => &shape.column_groups,
                false => &shape.row_groups,
            };
            let groups = crate::paint::groups(lines).into_iter();
            groups
                .map(|group| (group.first, group.last, group.folded))
                .collect::<Vec<_>>()
        })
    };
    // A number, or the sign of a group.
    let click = |desk: &mut Desk, is_column: bool, level: Option<u8>| {
        let at = desk.view(|view, _, _| {
            let id = view.active().expect("a cell").0;
            let frame = view.frame_of(id);
            let Some(level) = level else {
                let group = crate::paint::groups(&frame.shape.row_groups)[0];
                let (line, sign) = crate::paint::row_group(&frame, group, 1.);
                return match group.folded {
                    true => sign.center(),
                    // The line folds it as the sign does.
                    false => line.origin + gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)),
                };
            };
            let levels = frame.levels(is_column, 1.);
            let room = levels.iter().find(|(there, _)| *there == level);
            room.expect("the number is there").1.center()
        });
        let window = desk.window;
        desk.cx
            .update_window(window, |_, window, cx| {
                use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
                let (button, position, click_count) = (MouseButton::Left, at, 1);
                let down = MouseDownEvent {
                    button,
                    position,
                    click_count,
                    ..Default::default()
                };
                let up = MouseUpEvent {
                    button,
                    position,
                    click_count,
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::MouseDown(down), cx);
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            })
            .unwrap();
        desk.draw();
    };
    let open = desk.text();
    assert_eq!(folded(&mut desk, false), [(2, 5, false), (3, 4, false)]);
    click(&mut desk, false, Some(2));
    assert_eq!(folded(&mut desk, false), [(2, 5, false), (3, 4, true)]);
    // What is in a folded one has no sign.
    click(&mut desk, false, Some(1));
    assert_eq!(folded(&mut desk, false), [(2, 5, true)]);
    // The sign of a group with others in it opens it again.
    click(&mut desk, false, None);
    assert_eq!(folded(&mut desk, false), [(2, 5, false), (3, 4, false)]);
    click(&mut desk, false, None);
    click(&mut desk, false, Some(3));
    assert_eq!(folded(&mut desk, false), [(2, 5, false), (3, 4, false)]);
    click(&mut desk, true, Some(1));
    assert_eq!(folded(&mut desk, true), [(2, 3, true)]);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), open);
}

#[gpui_kit::test]
fn the_cell_under_two_fingers_stays_there(cx: &mut TestAppContext) {
    let text = "::: grid Costs {rows=40 columns=30}\n| 1\n:::\n\nWords between.\n\n::: grid Plan {rows=200 columns=60}\n| 1\n:::\n";
    let mut desk = Desk::open(cx, text);
    let ids = |view: &crate::BookView| -> Vec<_> {
        view.frame_places()
            .iter()
            .filter_map(|place| place.id)
            .collect()
    };
    let plan = desk.view(|view, _, cx| {
        let plan = ids(view)[1];
        view.scroll_far(plan, (2500., 900.), cx);
        plan
    });
    desk.draw();
    let at = point(px(700.), px(500.));
    // Which cell is there, and how far into it.
    let there = |desk: &mut Desk| {
        desk.view(|view, _, _| {
            let frame = view.frame_of(plan);
            let place = |row, column| frame.rect(sheet_format::Cells::cell(row, column));
            let column = (1..60).find(|column| place(50, *column).right() > at.x);
            let column = column.expect("a column");
            let row = (1..200).find(|row| place(*row, column).bottom() > at.y);
            let row = row.expect("a row");
            let cell = place(row, column);
            let into = at - cell.origin;
            (
                row as f32 + into.y / cell.size.height,
                column as f32 + into.x / cell.size.width,
            )
        })
    };
    let before = there(&mut desk);
    let turn = |desk: &mut Desk, zooms: &mut dyn Iterator<Item = u16>| {
        for zoom in zooms {
            desk.view(|view, _, cx| {
                view.zoom_at(at);
                cx.global_mut::<Look>().zoom = zoom;
            });
            desk.cx.run_until_parked();
            desk.draw();
        }
        there(desk)
    };
    for after in [
        turn(&mut desk, &mut (101..=150)),
        turn(&mut desk, &mut (70..150).rev()),
    ] {
        let off = ((after.0 - before.0).abs(), (after.1 - before.1).abs());
        assert!(off.0 < 0.25 && off.1 < 0.25, "{before:?} {after:?}");
    }
}

#[gpui_kit::test]
fn a_long_sheet_is_seen_in_two_parts(cx: &mut TestAppContext) {
    let rows: String = (1..=300).map(|row| format!("| Row {row}\n")).collect();
    let text = format!("::: text Notes\nOne\n:::\n\n::: grid Long\n{rows}:::\n");
    let mut desk = Desk::open(cx, &text);
    let tops = |desk: &mut Desk| desk.view(|view, _, _| view.tops());
    desk.select("Long!A1");
    desk.run(Command::SplitView);
    // What was in the lower half of the page is still there.
    let (top, other) = tops(&mut desk);
    assert_eq!(top, 0.);
    assert!(other.unwrap() > 100., "{other:?}");

    // Far down in the lower part, and the upper one stays.
    let end = desk.view(|view, _, _| view.page_bottom());
    let split = desk.view(|view, window, cx| {
        view.go_to_pane(true, window, cx);
        view.card()
    });
    assert!(split.top() > end);
    desk.view(|view, _, cx| {
        let id = view.active().unwrap().0;
        view.scroll_far(id, (3000., 0.), cx);
    });
    desk.draw();
    assert_eq!(tops(&mut desk), (3000., Some(0.)));
    // A click in the upper one, then one in the lower one.
    let click = |desk: &mut Desk, at: Point<Pixels>| {
        desk.hold(at, at);
        desk.let_go(at);
    };
    let upper = desk.view(|view, window, cx| {
        view.go_to_pane(false, window, cx);
        let id = view.active().unwrap().0;
        view.cell_rect(id, (2, 1)).unwrap().center()
    });
    click(&mut desk, upper);
    assert_eq!(desk.at(), "Long!A2 Row 2");
    click(&mut desk, split.center());
    let at = desk.at();
    assert!(!at.starts_with("Long!A2 "), "{at}");
    assert_eq!(tops(&mut desk), (3000., Some(0.)));
    // The keys go on where one clicked.
    desk.keys("secondary-down");
    assert_eq!(desk.at(), "Long!A300 Row 300");
    let (now, other) = tops(&mut desk);
    assert!(now > 3000. && other == Some(0.));

    // It is so for this sheet until the line is gone, and nothing changed in the file.
    desk.run(Command::SplitView);
    assert_eq!(tops(&mut desk), (now, None));
    assert_eq!(desk.at(), "Long!A300 Row 300");
    assert_eq!(desk.text(), text);
    assert!(!desk.is_changed());
}

#[gpui_kit::test]
fn both_parts_of_a_sheet_have_its_words(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, "::: text Notes\nOne\n:::\n");
    desk.run(Command::SplitView);
    desk.view(|view, window, cx| {
        view.go_to_pane(true, window, cx);
        assert!(view.enter_words(window, cx));
    });
    desk.draw();
    desk.write(" more");
    assert_eq!(desk.text(), "::: text Notes\nOne more\n:::\n");
    let words = desk.view(|view, _, cx| {
        let mut words = Vec::new();
        view.in_each_pane(|view| {
            let editors = view.editors();
            words.extend(
                editors
                    .iter()
                    .map(|editor| editor.read(cx).snapshot().text()),
            );
        });
        words
    });
    assert_eq!(words, ["One more", "One more"]);
    desk.run(Command::Undo);
    desk.run(Command::SplitView);
    assert_eq!(desk.text(), "::: text Notes\nOne\n:::\n");
}
