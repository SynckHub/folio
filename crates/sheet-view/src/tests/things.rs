//! Charts, texts, shapes and pictures that lie on the cells.
use folio_format::Language;
use gpui_kit::{
    InputEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, TestAppContext, point, prelude::*, px, test::TestWindowExt as _,
};
use slide_format::Shape;

use super::Desk;
use crate::{RibbonTab, commands::Command};

const BOOK: &str = "\
::: grid Sales {rows=20 columns=8}
[window A1:B4] {show=line at=D2:G8}
[text] {at=D11:E13 fill=white border=thin}
  Look

| Month | Units
| Jan | 3
| Feb | 5
| Mar | 4
:::
";

impl Desk<'_> {
    /// The place on the screen of a part of a cell of the first grid, from its corner.
    fn point(&mut self, cell: &str, x: f32, y: f32) -> Point<Pixels> {
        let cell = sheet_format::Cells::parse(cell).unwrap();
        self.view(|view, _, _| {
            let id = view.active().expect("a cell").0;
            let room = view.cell_rect(id, (cell.row, cell.column)).unwrap();
            room.origin + point(px(x), px(y))
        })
    }

    pub(super) fn send(&mut self, event: impl InputEvent) {
        let event = event.to_platform_input();
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(event, cx);
                window.render_frame(cx);
            })
            .unwrap();
        self.cx.run_until_parked();
        self.draw();
    }

    pub(super) fn down(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        click_count: usize,
    ) {
        self.send(MouseMoveEvent {
            position,
            modifiers,
            ..Default::default()
        });
        self.send(MouseDownEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
    }

    fn up(&mut self, position: Point<Pixels>, modifiers: Modifiers) {
        self.send(MouseUpEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count: 1,
        });
    }

    fn drag_by(&mut self, from: Point<Pixels>, by: (f32, f32), modifiers: Modifiers) {
        self.down(from, modifiers, 1);
        for step in 1..=4 {
            let part = step as f32 / 4.;
            self.send(MouseMoveEvent {
                position: from + point(px(by.0 * part), px(by.1 * part)),
                modifiers,
                pressed_button: Some(MouseButton::Left),
            });
        }
        self.up(from + point(px(by.0), px(by.1)), modifiers);
    }
}

#[gpui_kit::test]
fn a_chart_is_moved_sized_and_copied_over_the_cells(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BOOK);
    let (none, exact) = (Modifiers::default(), Modifiers::command());
    let chart = |place: &str| BOOK.replace("at=D2:G8", place);
    let undone = |desk: &mut Desk, new: &str| {
        assert_eq!(desk.text(), new);
        desk.run(Command::Undo);
        assert_eq!(desk.text(), BOOK);
        desk.run(Command::Redo);
        assert_eq!(desk.text(), new);
        desk.run(Command::Undo);
    };
    // It keeps to the cells, unless the key for exact places is held.
    let at = desk.point("E5", 10., 10.);
    desk.drag_by(at, (88., 23.), none);
    undone(&mut desk, &chart("at=E3:H9"));
    desk.drag_by(at, (33., 14.), exact);
    undone(&mut desk, &chart("at=D2:H9 inset=33,14,57,11"));
    // Escape leaves it where it was.
    desk.down(at, none, 1);
    desk.send(MouseMoveEvent {
        position: at + point(px(60.), px(40.)),
        pressed_button: Some(MouseButton::Left),
        ..Default::default()
    });
    desk.keys("escape");
    desk.up(at + point(px(60.), px(40.)), none);
    assert_eq!(desk.text(), BOOK);
    // The grid goes on under it.
    let rows = |desk: &mut Desk| {
        desk.view(|view, _, _| view.frame_of(view.active().unwrap().0).shape.size().0)
    };
    let was = rows(&mut desk);
    desk.down(at, none, 1);
    desk.send(MouseMoveEvent {
        position: at + point(px(0.), px(25. * was as f32)),
        pressed_button: Some(MouseButton::Left),
        ..Default::default()
    });
    assert!(rows(&mut desk) >= was + 8);
    desk.keys("escape");
    assert!(rows(&mut desk) < was + 8);
    desk.up(at, none);
    // By its corner, which is there once it is chosen.
    let corner = desk.point("H9", 0., 0.);
    desk.drag_by(corner, (90., 50.), none);
    undone(&mut desk, &chart("at=D2:H10"));
    // Several keys are one step, and a copy is beside it.
    desk.keys("right down");
    undone(&mut desk, &chart("at=D2:H9 inset=5,5,85,20"));
    let copy = "  Look\n[window A1:B4] {show=line at=D2:H9 inset=20,20,70,5}\n";
    desk.run(Command::Duplicate);
    let copied = BOOK.replace("  Look\n", copy);
    undone(&mut desk, &copied);
    // The copy is no more, so the first one is chosen anew.
    desk.down(at, none, 1);
    desk.up(at, none);
    desk.keys("secondary-c secondary-v");
    undone(&mut desk, &copied);
    // At a cell it goes there, and so does what others wrote.
    desk.select("Sales!A15");
    desk.keys("secondary-v");
    let pasted = copy.replace("D2:H9 inset=20,20,70,5", "A15:D21");
    let grown = BOOK.replace("rows=20", "rows=21");
    undone(&mut desk, &grown.replace("  Look\n", &pasted));
    desk.down(at, none, 1);
    desk.up(at, none);
    desk.keys("backspace");
    undone(
        &mut desk,
        &BOOK.replace("[window A1:B4] {show=line at=D2:G8}\n", ""),
    );
}

#[gpui_kit::test]
fn shapes_texts_and_lines_are_put_on_the_cells(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BOOK);
    desk.select("Sales!A8");
    desk.view(|view, window, cx| view.put_shape(Shape::Oval, window, cx));
    desk.write("Hi");
    desk.keys("escape");
    let oval = "[text] {at=A8:B11 shape=oval fill=accent align=center vertical=middle}\n  Hi\n";
    let with = |lines: &str| BOOK.replace("  Look\n", &format!("  Look\n{lines}"));
    assert_eq!(desk.text(), with(oval));
    // All that was written is one step.
    desk.run(Command::Undo);
    assert_eq!(desk.text(), with(oval.trim_end_matches("  Hi\n")));
    desk.run(Command::Redo);
    // The ribbon says how it looks and changes it.
    desk.run(Command::Bold);
    assert!(desk.view(|view, _, cx| view.is_on(Command::Bold, cx)));
    desk.view(|view, _, cx| view.set_look(sheet_format::Attribute::Fill, "#ff0000", cx));
    let red = oval.replace("accent", "#ff0000").replace("Hi", "**Hi**");
    assert_eq!(desk.text(), with(&red));
    desk.run(Command::Undo);
    desk.run(Command::Undo);
    desk.keys("escape backspace");
    assert_eq!(desk.text(), with(oval), "the cell is empty already");

    desk.select("Sales!A17");
    desk.run(Command::InsertArrow);
    let arrow = "[line] {at=A17 to=C20 border=\"medium accent\" arrow}\n";
    assert_eq!(desk.text(), with(&[oval, arrow].concat()));
    // In front, and behind.
    desk.run(Command::SendToBack);
    assert!(
        desk.text()
            .contains(&format!("columns=8}}\n{arrow}[window"))
    );
    // Writing over what is there, in a text that is chosen.
    let at = desk.point("D12", 20., 5.);
    desk.down(at, Modifiers::default(), 1);
    desk.up(at, Modifiers::default());
    desk.write("Seen");
    assert!(desk.text().contains("border=thin}\n  Seen\n"));
}

#[gpui_kit::test]
fn a_chart_goes_to_a_section_of_its_own_and_back(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BOOK);
    desk.select("Sales!A2");
    desk.run(Command::ChartOnCells);
    let on_cells = BOOK.replace(
        "  Look\n",
        "  Look\n[window A1:B4] {at=D1:H12 show=column}\n",
    );
    assert_eq!(desk.text(), on_cells);
    desk.run(Command::ChartToSection);
    let one = "[window Sales!A1:B4] {show=column width=450 height=300}\n";
    let apart = format!("{BOOK}\n::: chart Chart\n{one}:::\n");
    assert_eq!(desk.text(), apart);
    let with = |charts: &str| format!("{BOOK}\n::: chart Chart\n{charts}:::\n");

    // Its size, a copy, and their order.
    let none = Modifiers::default();
    let corner = desk.view(|view, _, _| view.frame_of_charts().origin);
    let at = |x: f32, y: f32| corner + point(px(x), px(y));
    desk.drag_by(at(450., 300.), (-150., -40.), none);
    let small = one.replace("450", "300").replace("300}", "260}");
    assert_eq!(desk.text(), with(&small));
    // Its section goes with it while the pointer has it, and is as it was if one gives it up.
    let room_at = |desk: &mut Desk, by: (f32, f32)| {
        desk.send(MouseMoveEvent {
            position: at(300. + by.0, 260. + by.1),
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        });
        desk.view(|view, _, _| view.frame_of_charts().size)
    };
    let was = desk.view(|view, _, _| view.frame_of_charts().size);
    desk.down(at(300., 260.), none, 1);
    let larger = room_at(&mut desk, (200., 40.));
    assert_eq!(larger, was + gpui_kit::size(px(200.), px(40.)));
    assert_eq!(room_at(&mut desk, (0., 10.)), larger);
    desk.keys("escape");
    assert_eq!(desk.view(|view, _, _| view.frame_of_charts().size), was);
    desk.up(at(300., 260.), none);
    assert_eq!(desk.text(), with(&small));
    desk.run(Command::Duplicate);
    desk.run(Command::ChartTitle);
    desk.write("Second");
    desk.keys("enter");
    let second = small.replace("260}", "260 title=Second}");
    assert_eq!(desk.text(), with(&[&small[..], &second].concat()));
    // The first one goes to the end of the row, and back with a key.
    desk.drag_by(at(100., 100.), (480., 0.), none);
    let turned = with(&[&second[..], &small].concat());
    assert_eq!(desk.text(), turned);
    desk.keys("left");
    assert_eq!(desk.text(), with(&[&small[..], &second].concat()));
    desk.run(Command::Undo);
    assert_eq!(desk.text(), turned);
    // Not far enough to go anywhere.
    desk.drag_by(at(100., 100.), (30., 0.), none);
    assert_eq!(desk.text(), turned);

    // The section goes with its last chart.
    desk.run(Command::SelectAll);
    desk.run(Command::ChartToCells);
    let text = desk.text();
    assert!(!text.contains("::: chart"), "{text}");
    assert!(
        text.contains("[window A1:B4] {show=column title=Second at="),
        "{text}"
    );
}

#[gpui_kit::test]
fn the_ribbon_says_things_of_a_chart_and_of_its_series(cx: &mut TestAppContext) {
    const TWO: &str = "\
::: grid Sales {rows=20 columns=8}
[window A1:C3] {show=column at=D5:G12}

| Month | Units | Price
| Jan | 3 | 10
| Feb | 5 | 12
:::
";
    let mut desk = Desk::open(cx, TWO);
    desk.select("Sales!A2");
    assert_eq!(desk.view(|view, _, _| view.context_tab()), None);
    let at = desk.point("E7", 10., 10.);
    desk.down(at, Modifiers::default(), 1);
    desk.up(at, Modifiers::default());
    let tab = desk.view(|view, _, _| view.context_tab());
    assert_eq!(tab, Some(RibbonTab::Chart));

    let window = "[window A1:C3] {show=column at=D5:G12}\n";
    let said = |more: &str| TWO.replace(window, more);
    let say = |desk: &mut Desk, of: usize, name: &str, value: Option<Option<&str>>| {
        desk.view(|view, _, cx| {
            let series = view.things_now().chart.expect("a chart").series;
            assert_eq!(series.len(), 2);
            view.set_series_word(&series[of], name, value, cx);
        });
    };
    let line = format!("{window}  [series C2:C3] {{axis=right}}\n");
    say(&mut desk, 1, "axis", Some(Some("right")));
    assert_eq!(desk.text(), said(&line));
    say(&mut desk, 1, "trend", Some(None));
    assert_eq!(desk.text(), said(&line.replace("right}", "right trend}")));
    desk.run(Command::Undo);
    assert_eq!(desk.text(), said(&line));

    // What was said of a column says nothing of a row.
    desk.run(Command::TurnChart);
    let turned = window.replace("G12}", "G12 series=rows}");
    assert_eq!(desk.text(), said(&turned));
    desk.run(Command::Undo);
    assert_eq!(desk.text(), said(&line));

    // A line that says nothing any more goes.
    say(&mut desk, 1, "axis", None);
    assert_eq!(desk.text(), TWO);
    desk.run(Command::ChartNumbers);
    let numbers = window.replace("G12}", "G12 numbers}");
    assert_eq!(desk.text(), said(&numbers));
    desk.run(Command::ChartNumbers);
    assert_eq!(desk.text(), TWO);
}

struct Site;

impl folio_format::Resources for Site {
    fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
        let mut file = std::io::Cursor::new(Vec::new());
        let picture = image::RgbaImage::from_pixel(200, 100, image::Rgba([20, 90, 160, 255]));
        picture
            .write_to(&mut file, image::ImageFormat::Png)
            .unwrap();
        Ok(file.into_inner())
    }
}

#[gpui_kit::test]
fn a_picture_on_the_cells_is_cropped_named_and_reset(cx: &mut TestAppContext) {
    // Twice as wide as high, and as large as by itself times two.
    let book = "::: grid Sales {rows=30 columns=12}\n\
        ![Site](assets/site.png) {at=B2 inset=0,0,0,0 width=400 height=200}\n:::\n";
    let mut desk = Desk::open(cx, book);
    desk.view(|view, _, cx| view.set_resources(std::rc::Rc::new(Site), cx));
    desk.draw();
    let none = Modifiers::default();
    let corner = desk.point("B2", 0., 0.);
    let at = |x: f32, y: f32| corner + point(px(x), px(y));
    desk.down(at(200., 100.), none, 1);
    desk.up(at(200., 100.), none);
    desk.run(Command::CropPicture);
    assert!(desk.view(|view, _, _| view.is_cropping()));
    // What is left keeps its scale.
    desk.drag_by(at(397., 100.), (-100., 0.), none);
    let cropped = desk.text();
    assert!(cropped.contains("width=300"), "{cropped}");
    assert!(cropped.contains("height=200"), "{cropped}");
    assert!(cropped.contains("crop=0,25,0,0"), "{cropped}");
    assert!(cropped.contains("{at=B2 "), "{cropped}");
    // The frame goes over the picture, and it is still the same cropping.
    desk.drag_by(at(150., 100.), (100., 0.), none);
    let moved = desk.text();
    assert!(moved.contains("crop=0,0,0,25"), "{moved}");
    assert!(moved.contains("width=300"), "{moved}");
    assert!(desk.view(|view, _, _| view.is_cropping()));
    desk.keys("escape");
    assert!(!desk.view(|view, _, _| view.is_cropping()));
    // Once more: the cut is taken back, and the picture is where it was.
    desk.run(Command::CropPicture);
    desk.drag_by(at(103., 100.), (-150., 0.), none);
    let whole = desk.text();
    assert!(!whole.contains("crop="), "{whole}");
    assert!(whole.contains("width=400"), "{whole}");
    // A step for each, and what is undone is not cropped any more.
    for step in [&moved[..], &cropped, book] {
        desk.run(Command::Undo);
        assert_eq!(desk.text(), step);
        assert!(!desk.view(|view, _, _| view.is_cropping()));
    }
    desk.run(Command::Redo);
    desk.run(Command::ResetPictureSize);
    let own = desk.text();
    assert!(!own.contains("crop="), "{own}");
    assert!(own.contains("width=200 height=100"), "{own}");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), cropped);
    desk.run(Command::Undo);
    desk.show(crate::Panel::Format);
    desk.run(Command::EditPictureAlt);
    desk.keys("secondary-a");
    desk.write("The [new] site");
    desk.keys("enter");
    let named = book.replace("![Site]", "![The \\[new\\] site]");
    assert_eq!(desk.text(), named);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), book);
}

#[gpui_kit::test]
fn a_language_is_said_of_cells_of_a_text_and_of_a_shape(cx: &mut TestAppContext) {
    let book = "\
::: text About
Payments
:::

::: grid Terms {rows=8 columns=4}
A {language=es}

[text] {at=B3:C6 fill=white}
  Force majeure

| Precio | 12
| Plazo | 30
:::
";
    let mut desk = Desk::open(cx, book);
    let say = |desk: &mut Desk, language: Option<&str>| {
        let language = language.map(|tag| Language::read(tag).unwrap());
        desk.view(|view, window, cx| {
            let (of, _) = view.language(window, cx);
            view.set_language(&of, language, window, cx);
            assert_eq!(view.language(window, cx).1, Some(language));
        });
        desk.draw();
    };
    // Back to that of the folio, over what the column says.
    desk.select("Terms!A2");
    say(&mut desk, None);
    let cell = book.replace("{language=es}\n", "{language=es}\nA2 {language=folio}\n");
    assert_eq!(desk.text(), cell);
    say(&mut desk, Some("none"));
    assert_eq!(desk.text(), cell.replace("=folio", "=none"));
    say(&mut desk, Some("es"));
    assert_eq!(desk.text(), book);
    desk.run(Command::Undo);
    desk.run(Command::Undo);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), book);

    let shape = desk.point("B4", 20., 6.);
    let text = desk.beside(0) + point(px(80.), px(28.));
    desk.down(text, Modifiers::default(), 1);
    desk.up(text, Modifiers::default());
    say(&mut desk, Some("fr"));
    let line = book.replace("Payments", "Payments {language=fr}");
    assert_eq!(desk.text(), line);

    desk.down(shape, Modifiers::default(), 1);
    desk.up(shape, Modifiers::default());
    say(&mut desk, Some("fr"));
    let shape = line.replace("Force majeure", "Force majeure {language=fr}");
    assert_eq!(desk.text(), shape);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), line);
}

#[gpui_kit::test]
fn a_section_goes_while_the_pointer_is_on_it(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, super::SELLERS);
    desk.select("Sellers!B2");
    let position = desk.point("B2", 5., 5.);
    desk.send(MouseMoveEvent {
        position,
        ..Default::default()
    });
    assert!(desk.view(|view, _, _| view.hovered_cell().is_some()));
    // Somebody else deletes it.
    desk.view(|view, window, cx| {
        let id = view.active().unwrap().0;
        view.receive(window, cx, |book| {
            book.change("", |book| book.delete_section(id)).unwrap();
        });
    });
    desk.draw();
    assert!(desk.view(|view, _, _| view.hovered_cell().is_none()));
}

#[gpui_kit::test]
fn things_are_lined_up_and_spaced_out(cx: &mut TestAppContext) {
    let grid = |places: [&str; 3]| {
        let shapes: String = places
            .iter()
            .map(|place| format!("[text] {{at={place} shape=rectangle}}\n"))
            .collect();
        format!("::: grid G {{rows=20 columns=12}}\n{shapes}\n| 1\n:::\n")
    };
    let book = grid(["B2:C4", "E3:F6", "J9:K10"]);
    let mut desk = Desk::open(cx, &book);
    desk.view(|view, _, cx| {
        let id = view.active().unwrap().0;
        let keys = view.book.things(id).iter().map(|thing| thing.key).collect();
        view.choose_things(id, keys, cx);
    });
    for (command, places) in [
        (Command::LineUpLeft, ["B2:C4", "B3:C6", "B9:C10"]),
        (Command::LineUpRight, ["J2:K4", "J3:K6", "J9:K10"]),
        (Command::LineUpTop, ["B2:C4", "E2:F5", "J2:K3"]),
        (Command::SpaceAcross, ["B2:C4", "F3:G6", "J9:K10"]),
    ] {
        desk.run(command);
        assert_eq!(desk.text(), grid(places), "{command:?}");
        desk.run(Command::Undo);
        assert_eq!(desk.text(), book);
        desk.run(Command::Redo);
        assert_eq!(desk.text(), grid(places));
        desk.run(Command::Undo);
    }
}
