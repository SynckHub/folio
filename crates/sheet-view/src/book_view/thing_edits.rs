//! What is done to the things on the cells of a grid: new ones, their looks, copying them, and
//! the charts that go from the cells to a section of their own and back.
use std::rc::Rc;

use folio_format::{
    CellLine, ChartKind, Language, Window as Part,
    commands::{InlineStyle, LookChange, Selection, look_state, set_look, toggle_inline},
};
use folio_print::{LineUp, Over, Rect, lined_up, spaced, turned_room};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};
use sheet_core::{
    Book, Id, OnCells,
    over::{Lies, lies, put, usual_size},
};
use sheet_format::{self as format, Attribute, Cells, Look};
use shell::palette::Palette;
use slide_format::{Kind, Shape, Thing, read_thing, write_thing};

use super::{
    BookEvent, BookView, Question,
    charts::add_charts,
    thing_lists::{ThingList, thing_items},
};
use crate::{cells::USUAL_POINTS, commands::Command, l10n::tr, shape::Sort};

/// The size of a new shape and of a new chart, in pixels without zoom.
const SHAPE: (f64, f64) = (180., 100.);
/// The longest side of a new picture.
pub(super) const PICTURE: f64 = 480.;
/// How far a copy is from what it was copied from.
const BESIDE: f64 = 20.;

/// Things that were copied here, by the text that others got, and where.
pub(crate) struct CopiedThings {
    text: String,
    from: Id,
    /// They go beside those that they were copied from.
    at: Vec<Cells>,
}
impl Global for CopiedThings {}

fn new_thing(kind: Kind, words: &[(&str, Option<&str>)]) -> Thing {
    let mut thing = Thing::new(kind);
    // Its place comes first, and is said where it is put.
    thing.attributes.set("at", Some("A1"));
    for (name, value) in words {
        thing.attributes.set(name, *value);
    }
    thing
}

/// One for another section, where it gets another place.
fn without_place(mut thing: Thing) -> Thing {
    for name in ["at", "to", "inset", "turn"] {
        thing.attributes.remove(name);
    }
    thing
}

/// Takes charts out of their section, which goes too when it has no others.
fn take_charts(book: &mut Book, chosen: &super::things::Chosen) -> sheet_core::Result<()> {
    if book.things(chosen.id).len() == chosen.keys.len() {
        return book.delete_section(chosen.id);
    }
    book.delete_things(chosen.id, &chosen.keys)
}

/// A text with a style for all of it, or without it if all of it has it already.
fn styled(text: &str, style: InlineStyle) -> String {
    toggle_inline(&folio_format::parse(text), &whole(text), style).apply(text)
}

/// All of a text, for what is said of it.
fn whole(text: &str) -> [Selection; 1] {
    [Selection {
        anchor: 0,
        head: text.len(),
    }]
}

/// The things of a text that has nothing else.
fn read_things(text: &str) -> Option<Vec<Thing>> {
    let lines: Vec<&str> = text.lines().collect();
    let mut things = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if lines[at].trim().is_empty() {
            at += 1;
            continue;
        }
        let (thing, count) = read_thing(&lines[at..], 1)?;
        // One of those charts that stand side by side has no place.
        let is_there = format::place(&thing).is_some() || is_window(&thing);
        (is_there && thing.check_on_cells().is_empty()).then_some(())?;
        things.push(thing);
        at += count.max(1);
    }
    (!things.is_empty()).then_some(things)
}

fn is_window(thing: &Thing) -> bool {
    matches!(thing.kind, Kind::Window(_))
}

/// Whether a look means something for one.
fn takes(thing: &Thing, attribute: Attribute) -> bool {
    match attribute {
        Attribute::Fill => thing.kind != Kind::Line,
        Attribute::Color | Attribute::Size | Attribute::Vertical | Attribute::Align => {
            thing.kind.is_text() || thing.kind == Kind::Table
        }
        _ => false,
    }
}

impl BookView {
    /// Changes what is chosen, one after another.
    pub(super) fn change_things(
        &mut self,
        step: &str,
        cx: &mut Context<Self>,
        mut change: impl FnMut(&mut Thing),
    ) -> bool {
        let Some(chosen) = self.things.chosen.clone() else {
            return false;
        };
        let done = self.edit(step, cx, |book| {
            for key in &chosen.keys {
                let was = book.thing(chosen.id, *key).ok_or("it is not there")?;
                let mut thing = was.clone();
                change(&mut thing);
                if thing != was {
                    book.set_thing(chosen.id, *key, thing)?;
                }
            }
            Ok(())
        });
        done.is_some()
    }

    pub(super) fn set_thing_word(
        &mut self,
        name: &str,
        value: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.change_things("step-look", cx, |thing| match value {
            Some(value) => thing.attributes.set(name, Some(value)),
            None => thing.attributes.remove(name),
        })
    }

    /// Makes the chosen charts others, which read what this kind can draw.
    pub(super) fn show_chart_as(&mut self, kind: ChartKind, cx: &mut Context<Self>) {
        let Some(chosen) = self.things.chosen.clone() else {
            return;
        };
        self.edit("step-chart", cx, |book| {
            for key in &chosen.keys {
                let place = book.doc().place(chosen.id).ok_or("it is not there")?;
                let was = book.thing(chosen.id, *key).ok_or("it is not there")?;
                let mut thing = was.clone();
                book.show_as(place, &mut thing, kind, &tr("report"))?;
                if thing != was {
                    book.set_thing(chosen.id, *key, thing)?;
                }
            }
            Ok(())
        });
    }

    /// What the ribbon shows of what is chosen, as if it was a cell.
    pub(super) fn look_of_things(&self) -> Option<Look> {
        let things = self.chosen_on();
        let first = things.first()?;
        let mut look = Look::default();
        let words = [
            (Attribute::Fill, "fill"),
            (Attribute::Color, "color"),
            (Attribute::Size, "size"),
            (Attribute::Align, "align"),
            (Attribute::Vertical, "vertical"),
        ];
        for (attribute, name) in words {
            if !takes(&first.thing, attribute) {
                continue;
            }
            let value = match attribute {
                Attribute::Fill | Attribute::Color => {
                    let color = first.thing.attributes.color(name, folio_format::ACCENT);
                    color.map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
                }
                _ => first.thing.attributes.get(name).map(str::to_owned),
            };
            if let Some(value) = value {
                let _ = look.try_set(attribute, &value);
            }
        }
        let text = first.thing.lines.join("\n");
        for (attribute, style) in [
            (Attribute::Bold, InlineStyle::Bold),
            (Attribute::Italic, InlineStyle::Italic),
            (Attribute::Underline, InlineStyle::Underline),
            (Attribute::Strike, InlineStyle::Strike),
        ] {
            // What would take it away found it.
            if first.thing.kind.is_text() && styled(&text, style).len() < text.len() {
                let _ = look.try_set(attribute, "yes");
            }
        }
        Some(look)
    }

    /// Gives a look of the ribbon to what is chosen. `false` if nothing is.
    pub(super) fn set_look_of_things(
        &mut self,
        attribute: Attribute,
        value: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.things.chosen.is_none() {
            return false;
        }
        let name = match attribute {
            Attribute::Fill => "fill",
            Attribute::Color => "color",
            Attribute::Size => "size",
            Attribute::Align => "align",
            Attribute::Vertical => "vertical",
            _ => return true,
        };
        self.change_things("step-look", cx, |thing| {
            if !takes(thing, attribute) {
                return;
            }
            // Without a word a shape has none, but a chart and a table have the paper.
            let is_none = value == "none" && !(name == "fill" && is_window(thing));
            match is_none {
                true => thing.attributes.remove(name),
                false => thing.attributes.set(name, Some(value)),
            }
        });
        true
    }

    /// The language of the first of the chosen things that has words, or none that all of it has.
    pub(super) fn language_of_things(&self) -> Option<Option<Language>> {
        let things = self.chosen_on();
        let first = things.iter().find(|on| on.thing.kind.is_text())?;
        let text = first.thing.lines.join("\n");
        look_state(&folio_format::parse(&text), &whole(&text)).language
    }

    pub(super) fn set_language_of_things(
        &mut self,
        language: Option<Language>,
        cx: &mut Context<Self>,
    ) {
        self.change_things("step-look", cx, |thing| {
            let text = thing.lines.join("\n");
            if !thing.kind.is_text() || text.trim().is_empty() {
                return;
            }
            let change = LookChange::Language(language);
            let change = set_look(&folio_format::parse(&text), &whole(&text), change);
            let text = change.apply(&text);
            thing.lines = text.split('\n').map(str::to_owned).collect();
        });
    }

    fn style_things(&mut self, style: InlineStyle, cx: &mut Context<Self>) {
        self.change_things("step-look", cx, |thing| {
            let text = thing.lines.join("\n");
            if !thing.kind.is_text() || text.trim().is_empty() {
                return;
            }
            let styled = styled(&text, style);
            thing.lines = styled.split('\n').map(str::to_owned).collect();
        });
    }

    /// The line around them, or the line that they are. `None` takes away the word itself.
    pub(super) fn draw_line(
        &mut self,
        cx: &mut Context<Self>,
        change: impl Fn(Option<CellLine>, &Thing) -> Option<CellLine>,
    ) {
        self.change_things("step-look", cx, |thing| {
            let now = change(thing.attributes.border().flatten(), thing);
            // What has a line by itself has to say that it has none.
            let has_one = is_window(thing) || thing.kind == Kind::Line;
            match (now, has_one) {
                (None, false) => thing.attributes.remove("border"),
                (now, _) => thing.attributes.set("border", Some(&CellLine::write(now))),
            }
        });
    }

    /// What a command does to the things of a grid. `false` if it is about something else.
    pub(super) fn run_on_things(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            Command::InsertPicture => self.ask_for_pictures(cx),
            Command::ChartOnCells => self.put_chart(window, cx),
            Command::InsertTextBox => {
                let look = [("fill", Some("white")), ("border", Some("thin"))];
                self.put_new(new_thing(Kind::Text, &look), window, cx);
            }
            Command::InsertLine => {
                self.put_line(&[("border", Some("medium accent"))], window, cx);
            }
            Command::InsertArrow => {
                let look = [("border", Some("medium accent")), ("arrow", None)];
                self.put_line(&look, window, cx);
            }
            Command::Paste | Command::PasteValues => return self.paste_things(window, cx),
            Command::Cut | Command::Copy => {
                if self.things.chosen.is_none() {
                    return false;
                }
                self.copy_things(cx);
                if command == Command::Cut {
                    self.delete_things(cx);
                }
            }
            _ if self.things.chosen.is_none() => return false,
            Command::ClearCells | Command::ClearAll => self.delete_things(cx),
            Command::Duplicate | Command::FillDown => self.duplicate_things(cx),
            Command::BringToFront | Command::SendToBack => {
                let chosen = self.things.chosen.clone().expect("something is chosen");
                let to_front = command == Command::BringToFront;
                self.edit("step-order", cx, |book| {
                    book.order_things(chosen.id, &chosen.keys, to_front)
                });
            }
            Command::LineUpLeft => self.line_up(LineUp::Left, cx),
            Command::LineUpCenter => self.line_up(LineUp::Center, cx),
            Command::LineUpRight => self.line_up(LineUp::Right, cx),
            Command::LineUpTop => self.line_up(LineUp::Top, cx),
            Command::LineUpMiddle => self.line_up(LineUp::Middle, cx),
            Command::LineUpBottom => self.line_up(LineUp::Bottom, cx),
            Command::SpaceAcross | Command::SpaceDown => {
                let is_across = command == Command::SpaceAcross;
                self.arrange(|rooms| spaced(rooms, is_across, None), cx);
            }
            Command::ChartToSection => self.charts_to_section(cx),
            Command::ChartToCells => self.charts_to_cells(window, cx),
            Command::CropPicture | Command::ResetPictureSize | Command::EditPictureAlt => {
                self.run_on_picture(command, window, cx);
            }
            Command::ChartTitle => self.ask_title(window, cx),
            Command::ChartCells => self.ask_cells(window, cx),
            Command::TurnChart => self.turn_chart(cx),
            Command::ChartNumbers => {
                let has_numbers = self.has_chart_numbers();
                self.change_things("step-chart", cx, |thing| {
                    let words = &mut thing.attributes;
                    let kind = words.get("show").and_then(ChartKind::from_name);
                    let is_usual = kind.is_some_and(ChartKind::writes_numbers);
                    match (has_numbers, is_usual) {
                        (true, true) => words.set("numbers", Some("no")),
                        (true, false) | (false, true) => words.remove("numbers"),
                        (false, false) => words.set("numbers", None),
                    }
                });
            }
            Command::EditCell => self.open_thing(window, cx),
            Command::SelectAll => {
                let id = self.things.chosen.as_ref().expect("something is chosen").id;
                let keys = self.read_things(id).iter().map(|on| on.key).collect();
                self.choose_things(id, keys, cx);
            }
            Command::Bold => self.style_things(InlineStyle::Bold, cx),
            Command::Italic => self.style_things(InlineStyle::Italic, cx),
            Command::Underline => self.style_things(InlineStyle::Underline, cx),
            Command::Strike => self.style_things(InlineStyle::Strike, cx),
            Command::BorderNone => self.draw_line(cx, |_, _| None),
            Command::BorderAll | Command::BorderOutside | Command::BorderThick => {
                let words = match command {
                    Command::BorderThick => "medium",
                    _ => "thin",
                };
                let new = CellLine::read(words).flatten().expect("a line");
                self.draw_line(cx, |was, _| {
                    Some(CellLine {
                        color: was.and_then(|was| was.color),
                        ..new
                    })
                });
            }
            Command::ClearFormatting => {
                self.change_things("step-look", cx, |thing| {
                    let looks = [
                        "fill",
                        "fade",
                        "border",
                        "color",
                        "size",
                        "align",
                        "vertical",
                        "margin",
                        "transparency",
                    ];
                    for name in looks {
                        thing.attributes.remove(name);
                    }
                });
            }
            Command::LargerText | Command::SmallerText => {
                let look = self.look_of_things().unwrap_or_default();
                let now = look.number(Attribute::Size).unwrap_or(USUAL_POINTS) as u32;
                if let Some(size) = super::edits::next_size(now, command == Command::LargerText) {
                    self.set_look_of_things(Attribute::Size, &size.to_string(), cx);
                }
            }
            // The looks of cells that things have too come by `set_look`.
            Command::AlignLeft
            | Command::AlignCenter
            | Command::AlignRight
            | Command::Justify
            | Command::AlignTop
            | Command::AlignMiddle
            | Command::AlignBottom => return false,
            _ => return false,
        }
        true
    }

    fn line_up(&mut self, how: LineUp, cx: &mut Context<Self>) {
        let put = |rooms: &[Rect]| {
            let all = rooms.iter().copied().reduce(Rect::union);
            let all = all.unwrap_or_default();
            rooms.iter().map(|room| lined_up(*room, how, all)).collect()
        };
        self.arrange(put, cx);
    }

    /// Moves the chosen things, by how much `moves` says for the room that one sees of each.
    fn arrange(&mut self, moves: impl Fn(&[Rect]) -> Vec<(f32, f32)>, cx: &mut Context<Self>) {
        let Some(chosen) = self.things.chosen.clone() else {
            return;
        };
        let shape = self.pane.shapes.get(&chosen.id).cloned();
        let Some(shape) = shape.filter(|shape| shape.sort == Sort::Grid) else {
            return;
        };
        let zoom = f64::from(self.zoom);
        let there: Vec<_> = self
            .chosen_on()
            .into_iter()
            .filter_map(|on| {
                let lies = lies(shape.axes(), on, zoom)?;
                let [left, top, right, bottom] = lies.room();
                let rect = Rect {
                    left: left as f32,
                    top: top as f32,
                    width: (right - left) as f32,
                    height: (bottom - top) as f32,
                };
                let turn = Over::turn_of(&on.thing);
                Some((on.key, lies, turned_room(rect, turn)))
            })
            .collect();
        let rooms: Vec<_> = there.iter().map(|(_, _, room)| *room).collect();
        let moves = moves(&rooms);
        self.edit_on("step-move", cx, |book| {
            for ((key, lies, _), (x, y)) in there.iter().zip(&moves) {
                if (*x, *y) != (0., 0.) {
                    let mut thing = book.thing(chosen.id, *key).ok_or("it is not there")?;
                    let to = lies.moved((f64::from(*x), f64::from(*y)));
                    put(shape.axes(), &mut thing, to, zoom);
                    book.set_thing(chosen.id, *key, thing)?;
                }
            }
            Ok(())
        });
    }

    // New ones ---------------------------------------------------------------

    /// The grid that new things go to, and its active cell.
    fn grid_here(&mut self, cx: &mut Context<Self>) -> Option<(Id, u32, u32)> {
        let here = self
            .active()
            .filter(|(id, ..)| self.sort_of(*id) == Some(Sort::Grid));
        if here.is_none() {
            self.notice = Some(tr("things-need-grid"));
            cx.notify();
        }
        here
    }

    /// A place of this size at a cell, on whole cells if they are nearly as large.
    fn place_at(
        &mut self,
        (id, row, column): (Id, u32, u32),
        thing: &mut Thing,
        (width, height): (f64, f64),
        window: &Window,
    ) {
        let Some(shape) = self.shape(id, window) else {
            return;
        };
        let zoom = f64::from(self.zoom);
        let from = (shape.columns.start(column), shape.rows.start(row));
        let end = |axis: &sheet_core::Axis, from: f64, length: f64| {
            let to = from + length * zoom;
            let line = axis.reach(to);
            let (before, after) = (axis.start(line), axis.start(line + 1));
            let nearest = if to - before < after - to {
                before
            } else {
                after
            };
            if nearest > from { nearest } else { after }
        };
        let to = match thing.kind {
            Kind::Picture(_) => (from.0 + width * zoom, from.1 + height * zoom),
            _ => (
                end(&shape.columns, from.0, width),
                end(&shape.rows, from.1, height),
            ),
        };
        let lies = match thing.kind {
            Kind::Line => Lies::Line(from, to),
            _ => Lies::Room(from, to),
        };
        put(shape.axes(), thing, lies, zoom);
    }

    fn add_things(&mut self, id: Id, things: Vec<Thing>, step: &str, cx: &mut Context<Self>) {
        let keys = self.edit(step, cx, |book| {
            let keys = things.into_iter().map(|thing| book.add_thing(id, thing));
            keys.collect::<sheet_core::Result<Vec<_>>>()
        });
        if let Some(keys) = keys {
            self.choose_things(id, keys, cx);
        }
    }

    /// A line goes from the middle of a cell to the middle of another one.
    fn put_line(
        &mut self,
        words: &[(&str, Option<&str>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, row, column)) = self.grid_here(cx) else {
            return;
        };
        let mut thing = new_thing(Kind::Line, &[&[("to", Some("A1"))], words].concat());
        let to = Cells::cell(row + 3, column + 2);
        format::set_place(&mut thing, Cells::cell(row, column), Some(to));
        self.focus_view(window, cx);
        self.add_things(id, vec![thing], "step-insert", cx);
    }

    pub(crate) fn put_new(
        &mut self,
        mut thing: Thing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(here) = self.grid_here(cx) else {
            return;
        };
        let size = match is_window(&thing) {
            true => usual_size(&thing).into(),
            false => SHAPE,
        };
        self.place_at(here, &mut thing, size, window);
        let is_empty_text = thing.kind == Kind::Text && thing.shape().is_none();
        self.focus_view(window, cx);
        self.add_things(here.0, vec![thing], "step-insert", cx);
        if is_empty_text {
            self.open_thing(window, cx);
        }
    }

    pub(crate) fn put_shape(&mut self, shape: Shape, window: &mut Window, cx: &mut Context<Self>) {
        let form = [("shape", Some(shape.name()))];
        let look: &[_] = match shape.is_open() {
            true => &[("border", Some("medium accent"))],
            false => &[
                ("fill", Some("accent")),
                ("align", Some("center")),
                ("vertical", Some("middle")),
            ],
        };
        self.put_new(
            new_thing(Kind::Text, &[&form[..], look].concat()),
            window,
            cx,
        );
    }

    fn ask_for_pictures(&mut self, cx: &mut Context<Self>) {
        if self.grid_here(cx).is_some() {
            cx.emit(BookEvent::ChoosePictures);
        }
    }

    /// Pictures that are in the package now, as they are written, with their size in pixels.
    pub fn put_pictures(
        &mut self,
        pictures: Vec<(String, (u32, u32))>,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(at) = at
            && let Some(frame) = self
                .pane
                .frame
                .with_things()
                .find(|frame| frame.shape.sort == Sort::Grid && frame.clip.contains(&at))
        {
            let (row, column) = frame.nearest(at);
            self.selected = Some(super::Selected::cell(frame.id(), row, column));
        }
        let Some((id, row, column)) = self.grid_here(cx) else {
            return;
        };
        let mut things = Vec::new();
        for (index, (picture, (width, height))) in pictures.into_iter().enumerate() {
            let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
            let scale = (PICTURE / width.max(height)).min(1.);
            let mut thing = Thing::new(Kind::Picture(picture));
            let cell = (id, row + index as u32, column + index as u32);
            self.place_at(cell, &mut thing, (width * scale, height * scale), window);
            things.push(thing);
        }
        self.add_things(id, things, "step-insert", cx);
    }

    /// A chart of the selected cells, beside them.
    fn put_chart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((grid, ..)) = self.grid_here(cx) else {
            return;
        };
        let Some((_, cells)) = self.cells_to_draw() else {
            return;
        };
        let mut thing = Thing::new(Kind::Window(cells.to_string()));
        let beside = (grid, cells.row, cells.last_column + 2);
        let size = usual_size(&thing).into();
        self.place_at(beside, &mut thing, size, window);
        self.focus_view(window, cx);
        let key = self.edit("step-chart", cx, |book| {
            let chart = book.chart_of((0, 0), (grid, cells), "", None)?;
            for (name, value) in chart.attributes.iter() {
                thing.attributes.set(name, value);
            }
            book.add_thing(grid, thing)
        });
        if let Some(key) = key {
            self.choose_things(grid, vec![key], cx);
        }
    }

    /// The chosen charts go from a section of charts to the first grid of the same sheet.
    fn charts_to_cells(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.things.chosen.clone() else {
            return;
        };
        let mut grids = self.blocks().iter().filter_map(|block| match block {
            sheet_core::Block::Section(section) => section.grid().map(|_| section.id),
            _ => None,
        });
        let Some(grid) = grids.next() else {
            self.notice = Some(tr("things-need-grid"));
            cx.notify();
            return;
        };
        let column = self
            .book
            .section(grid)
            .map_or(1, |section| section.size().1)
            + 2;
        let on: Vec<OnCells> = self.chosen_on().into_iter().cloned().collect();
        let (mut row, mut things) = (2, Vec::new());
        for on in on {
            let [width, height] = usual_size(&on.thing);
            let size = |name, usual| on.thing.attributes.pixels(name).unwrap_or(usual);
            let size = (size("width", width), size("height", height));
            let mut thing = without_place(on.thing);
            for name in ["width", "height"] {
                thing.attributes.remove(name);
            }
            self.place_at((grid, row, column), &mut thing, size, window);
            row = format::place(&thing).map_or(row, |(at, _)| at.last_row + 2);
            things.push(thing);
        }
        let keys = self.edit("step-chart", cx, |book| {
            take_charts(book, &chosen)?;
            let keys = things.into_iter().map(|thing| book.add_thing(grid, thing));
            keys.collect::<sheet_core::Result<Vec<_>>>()
        });
        if let Some(keys) = keys {
            self.choose_things(grid, keys, cx);
            self.selected = Some(super::Selected::cell(grid, 2, column));
            self.pane.reveal = true;
        }
    }

    /// Charts of the cells go to the section of charts that stands under the grid, or to a new
    /// one there.
    fn charts_to_section(&mut self, cx: &mut Context<Self>) {
        let Some(chosen) = self.things.chosen.clone() else {
            return;
        };
        let Some(shape) = self.pane.shapes.get(&chosen.id).cloned() else {
            return;
        };
        let zoom = f64::from(self.zoom);
        let on: Vec<OnCells> = self.chosen_on().into_iter().cloned().collect();
        let charts: Vec<Thing> = on
            .into_iter()
            .filter_map(|on| {
                let lies = sheet_core::over::lies(shape.axes(), &on, zoom)?;
                let [left, top, right, bottom] = lies.room();
                let mut thing = without_place(on.thing);
                for (name, size) in [("width", right - left), ("height", bottom - top)] {
                    let size = (size / zoom).round().max(1.);
                    thing.attributes.set(name, Some(&size.to_string()));
                }
                Some(thing)
            })
            .collect();
        let Some((tab, block)) = self.book.doc().place(chosen.id) else {
            return;
        };
        let next = self.blocks()[block + 1..]
            .iter()
            .find_map(|block| match block {
                sheet_core::Block::Section(section) => Some((section.id, section.is_charts())),
                _ => None,
            });
        let new = self.edit("step-chart", cx, |book| {
            book.delete_things(chosen.id, &chosen.keys)?;
            let id = match next {
                Some((id, true)) => id,
                _ => add_charts(book, (tab, block + 1))?,
            };
            let keys = charts.into_iter().map(|thing| book.add_thing(id, thing));
            Ok((id, keys.collect::<sheet_core::Result<Vec<_>>>()?))
        });
        if let Some((id, keys)) = new {
            self.choose_things(id, keys, cx);
            self.pane.reveal = true;
        }
    }

    // Copies -----------------------------------------------------------------

    fn delete_things(&mut self, cx: &mut Context<Self>) {
        let Some(chosen) = self.things.chosen.take() else {
            return;
        };
        self.edit("step-delete", cx, |book| {
            book.delete_things(chosen.id, &chosen.keys)
        });
        cx.emit(BookEvent::Selected);
    }

    fn copy_things(&mut self, cx: &mut Context<Self>) {
        let Some(from) = self.things.chosen.as_ref().map(|chosen| chosen.id) else {
            return;
        };
        let is_charts = self.is_charts(from);
        let on = self.chosen_on();
        let lines = on.iter().flat_map(|on| match is_charts {
            true => write_thing(&without_place(on.thing.clone())),
            false => write_thing(&on.thing),
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        let at = on.iter().map(|on| on.at).collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        cx.set_global(super::paste::CopiedCells::default());
        cx.set_global(CopiedThings { text, from, at });
        cx.notify();
    }

    /// `false` if the clipboard has something else.
    fn paste_things(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        if item.text().is_none_or(|text| text.is_empty()) {
            let mut entries = item.entries().iter();
            let has_picture = entries.any(|entry| matches!(entry, ClipboardEntry::Image(_)));
            if has_picture && self.grid_here(cx).is_some() {
                cx.emit(BookEvent::PastePicture);
            }
            return has_picture;
        }
        let Some(things) = item.text().and_then(|text| read_things(&text)) else {
            return false;
        };
        if let Some((id, ..)) = self.active()
            && self.is_charts(id)
        {
            self.add_things(id, things, "step-paste", cx);
            return true;
        }
        let Some((id, row, column)) = self.grid_here(cx) else {
            return true;
        };
        let things: Vec<Thing> = things
            .into_iter()
            .map(|mut thing| {
                if format::place(&thing).is_none() {
                    let [width, height] = usual_size(&thing);
                    let size = |name, usual| thing.attributes.pixels(name).unwrap_or(usual);
                    let size = (size("width", width), size("height", height));
                    self.place_at((id, row, column), &mut thing, size, window);
                }
                thing
            })
            .collect();
        let text = item.text().unwrap_or_default();
        let is_beside = self.things.chosen.is_some()
            && cx.try_global::<CopiedThings>().is_some_and(|copied| {
                copied.text == text && copied.from == id && !copied.at.is_empty()
            });
        if is_beside {
            self.put_copies(id, things, "step-paste", cx);
            return true;
        }
        // The first one goes to the active cell, and the others as far from it as they were.
        let places = things.iter().filter_map(format::place);
        let corner = places.fold((u32::MAX, u32::MAX), |corner, (at, to)| {
            let to = to.unwrap_or(at);
            (
                corner.0.min(at.row).min(to.row),
                corner.1.min(at.column).min(to.column),
            )
        });
        let moved = |cells: Cells| Cells {
            row: cells.row - corner.0 + row,
            last_row: cells.last_row - corner.0 + row,
            column: cells.column - corner.1 + column,
            last_column: cells.last_column - corner.1 + column,
        };
        let things = things.into_iter().filter_map(|mut thing| {
            let (at, to) = format::place(&thing)?;
            format::set_place(&mut thing, moved(at), to.map(moved));
            Some(thing)
        });
        let things = things.collect();
        self.add_things(id, things, "step-paste", cx);
        true
    }

    /// Copies a little to the right and below.
    fn put_copies(&mut self, id: Id, things: Vec<Thing>, step: &str, cx: &mut Context<Self>) {
        let Some(shape) = self.pane.shapes.get(&id).cloned() else {
            return;
        };
        let zoom = f64::from(self.zoom);
        let by = BESIDE * zoom;
        let things = things.into_iter().filter_map(|mut thing| {
            let (at, to) = format::place(&thing)?;
            let on = OnCells {
                key: 0,
                at,
                to,
                thing: thing.clone(),
            };
            let lies = sheet_core::over::lies(shape.axes(), &on, zoom)?;
            put(shape.axes(), &mut thing, lies.moved((by, by)), zoom);
            Some(thing)
        });
        let things = things.collect();
        self.add_things(id, things, step, cx);
    }

    fn duplicate_things(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.things.chosen.as_ref().map(|chosen| chosen.id) else {
            return;
        };
        let things = self.chosen_on().into_iter();
        let things = things.map(|on| on.thing.clone()).collect();
        if self.is_charts(id) {
            return self.add_things(id, things, "step-duplicate", cx);
        }
        self.put_copies(id, things, "step-duplicate", cx);
    }

    // Charts -----------------------------------------------------------------

    /// The one window that is chosen, if there is only one thing.
    fn chosen_chart(&self) -> Option<(Id, i32, Thing, Part)> {
        let id = self.things.chosen.as_ref()?.id;
        let [on] = self.chosen_on()[..] else {
            return None;
        };
        Some((id, on.key, on.thing.clone(), on.thing.window()?))
    }

    fn ask_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, key, thing, _)) = self.chosen_chart() else {
            return;
        };
        let now = thing.attributes.get("title").unwrap_or_default().to_owned();
        self.ask(
            tr("chart"),
            tr("thing-title-about"),
            vec![Question::line(
                "chart-title-field",
                now,
                "chart-title-example",
            )],
            window,
            cx,
            move |view, answers, _, cx| {
                let title = answers[0].trim();
                let change = view.edit("step-chart", cx, |book| {
                    let mut thing = book.thing(id, key).ok_or("it is not there")?;
                    match title.is_empty() {
                        true => thing.attributes.remove("title"),
                        false => thing.attributes.set("title", Some(title)),
                    }
                    book.set_thing(id, key, thing)
                });
                change.is_some()
            },
        );
    }

    /// Asks for the cells that a chart shows.
    fn ask_cells(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, key, _, _)) = self.chosen_chart() else {
            return;
        };
        let Some(Kind::Window(now)) = self.book.thing(id, key).map(|thing| thing.kind) else {
            return;
        };
        self.ask(
            tr("chart"),
            tr("chart-cells-about"),
            vec![Question::line(
                "chart-cells-field",
                now,
                "chart-cells-example",
            )],
            window,
            cx,
            move |view, answers, _, cx| {
                let cells = answers[0].trim();
                let change = view.edit("step-chart", cx, |book| {
                    let mut thing = book.thing(id, key).ok_or("it is not there")?;
                    thing.kind = Kind::Window(cells.to_owned());
                    let mut full = cells.to_owned();
                    if Cells::parse(cells).is_some() {
                        let name = book.section(id)?.name.clone();
                        full = format!("{}!{cells}", sheet_core::quote(&name));
                    }
                    book.place_of(&full)?;
                    book.set_thing(id, key, thing)
                });
                change.is_some()
            },
        );
    }

    // The menu ---------------------------------------------------------------

    pub(super) fn thing_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = Palette::interface(cx);
        let Some(chosen) = &self.things.chosen else {
            return;
        };
        let is_charts = self.is_charts(chosen.id);
        let one = match self.chosen_on()[..] {
            [on] => Some(on.thing.kind.clone()),
            _ => None,
        };
        let now = Rc::new(self.things_now());
        let has_numbers = self.has_chart_numbers();
        let view = cx.weak_entity();
        self.open_popup(at, window, cx, move |menu, window, cx| {
            let add = |menu: PopupMenu, commands: &[Command]| {
                commands
                    .iter()
                    .fold(menu, |menu, command| menu.item(command.menu_item(p)))
            };
            let mut menu = add(
                menu,
                &[
                    Command::Cut,
                    Command::Copy,
                    Command::Paste,
                    Command::Duplicate,
                ],
            );
            let delete = view.clone();
            let delete = PopupMenuItem::new(tr("delete")).on_click(move |_, window, cx| {
                let _ = delete.update(cx, |view, cx| view.run(Command::ClearCells, window, cx));
            });
            menu = menu.item(delete).separator();
            if one.as_ref().is_some_and(Kind::is_text) {
                menu = add(menu, &[Command::EditCell]).separator();
            }
            if let Some(Kind::Picture(_)) = one {
                let tools = [
                    Command::CropPicture,
                    Command::ResetPictureSize,
                    Command::EditPictureAlt,
                ];
                menu = add(menu, &tools).separator();
            }
            if now.chart_kind().is_some() {
                let is_plain = now.chart_kind() == Some(ChartKind::Number);
                let numbers = Command::ChartNumbers.menu_item(p).checked(has_numbers);
                menu = add(menu, &[Command::ChartTitle, Command::ChartCells]);
                if !is_plain {
                    menu = add(menu, &[Command::TurnChart]);
                }
                let other = match is_charts {
                    true => Command::ChartToCells,
                    false => Command::ChartToSection,
                };
                menu = add(menu.when(!is_plain, |menu| menu.item(numbers)), &[other]);
            }
            for list in ThingList::ALL.into_iter().filter(|list| now.has(*list)) {
                let (inside, view) = (Rc::clone(&now), view.clone());
                menu = menu.submenu(now.label(list), window, cx, move |menu, window, cx| {
                    thing_items(list, menu, &inside, &view, window, cx)
                });
            }
            if now.are_several() && !is_charts {
                menu = menu.submenu(tr("line-up"), window, cx, move |menu, _, _| {
                    let groups = crate::ribbon::LINE_UPS.iter().enumerate();
                    groups.fold(menu, |menu, (index, group)| {
                        let menu = menu.when(index > 0, |menu| menu.separator());
                        let items = group.iter().map(|command| command.menu_item(p));
                        items.fold(menu, PopupMenu::item)
                    })
                });
            }
            match is_charts {
                true => menu,
                false => add(
                    menu.separator(),
                    &[Command::BringToFront, Command::SendToBack],
                ),
            }
        });
    }

    /// A click on one that was chosen already, or two on any: its words are written, or a chart
    /// says which cells it shows.
    pub(super) fn open_thing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [on] = self.chosen_on()[..] else {
            return;
        };
        let (id, key) = (self.things.chosen.as_ref().expect("one is").id, on.key);
        if on.thing.kind.is_text() {
            self.write_in_thing(id, key, None, window, cx);
        } else if is_window(&on.thing) {
            self.ask_cells(window, cx);
        } else if matches!(on.thing.kind, Kind::Picture(_)) {
            cx.emit(BookEvent::ShowFormat);
        }
    }

    pub(super) fn click_thing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_text = |on: &&OnCells| on.thing.kind.is_text();
        if self.chosen_on().first().is_some_and(is_text) {
            self.open_thing(window, cx);
        }
    }
}
