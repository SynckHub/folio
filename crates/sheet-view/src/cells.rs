//! How cells look on the screen: their fonts and colours, and their text ready
//! to be painted, kept until something changes.
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    ops::Range,
    rc::Rc,
    sync::{Arc, LazyLock},
};

use folio_editor::link_ink;
use folio_format::{NumberFormat, TextColor, TextStyle};
use folio_print::{CODE_FONT, SheetCell, is_upright};
use gpui_kit::*;
use sheet_core::{Book, Id, Mark, Shown, ShownKind, Sign};
use sheet_format::{Attribute, Emphasis, Input, Look, ONLY_MARKS};
use shell::palette::Palette;

use crate::{
    answers::file_name,
    book_view::{printed, printed_words},
    signs,
    sparkline::{self, Stroke},
    turned::{self, Turned},
    typed::as_typed,
};

/// The size of a text that says none, in points and on the screen.
pub(crate) const USUAL_POINTS: f64 = 11.;
const USUAL_SIZE: f32 = 13.;
/// White space at the sides of a cell.
pub(crate) const PAD: f32 = 6.;
pub(crate) const INDENT: f32 = 9.;
/// The room of an icon beside a number.
pub(crate) const ICON: f32 = SIGN * INDENT;
/// The room of a sign before a text, in the steps of an indent.
const SIGN: f32 = 1.8;
/// More than any screen shows.
const MOST_KEPT: usize = 8_000;

/// Figures of one width, so that they stand under each other.
static FIGURES: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Align {
    /// Numbers at the right, texts at the left.
    #[default]
    ByKind,
    Left,
    Center,
    Right,
    Justify,
    Fill,
    /// In the middle of this cell and the empty ones after it.
    Across,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Border {
    pub width: f32,
    pub color: Hsla,
    pub line: Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Solid,
    Double,
    Dotted,
    Dashed,
}

#[derive(Clone, Debug)]
pub(crate) struct CellLook {
    pub font: Font,
    pub size: Pixels,
    pub color: Option<Hsla>,
    pub fill: Option<Hsla>,
    pub align: Align,
    pub vertical: f32,
    /// In degrees, with the hands of a clock.
    pub turn: f32,
    pub indent: f32,
    pub wrap: bool,
    pub underline: bool,
    pub strike: bool,
    /// The other marks around its words.
    pub marks: Emphasis,
    /// Top, right, bottom and left.
    pub borders: [Option<Border>; 4],
    /// Whether it says how its number looks.
    pub has_format: bool,
}

impl CellLook {
    pub fn align_of(&self, kind: ShownKind) -> Align {
        match (self.align, kind) {
            (Align::ByKind, ShownKind::Number) => Align::Right,
            (Align::ByKind, ShownKind::YesNo | ShownKind::Error) => Align::Center,
            // As in Excel, a text that goes up stands at the right.
            (Align::ByKind, _) if self.turn == -90. || self.turn > 0. && self.turn < 90. => {
                Align::Right
            }
            (Align::ByKind, _) => Align::Left,
            (align, _) => align,
        }
    }

    fn line_height(&self) -> Pixels {
        (self.size * 1.32).round()
    }
}

pub(crate) enum Text {
    None,
    One(Box<ShapedLine>),
    Several(Vec<WrappedLine>),
    Turned(Turned),
    /// A box to tick, in the color of the text.
    Tick(bool, Hsla),
}

/// A cell ready to be painted.
pub(crate) struct Painted {
    pub look: Rc<CellLook>,
    pub kind: ShownKind,
    pub text: Text,
    /// As wide as its text, without the space around it.
    pub width: Pixels,
    /// A chart, in place of its text.
    pub chart: Vec<Stroke>,
}

impl Painted {
    /// Where the text stands.
    pub fn align(&self) -> Align {
        self.look.align_of(self.kind)
    }

    /// Only text goes over the empty cells beside it.
    pub fn overflows(&self) -> bool {
        self.kind == ShownKind::Text
            && match self.text {
                Text::One(_) => true,
                Text::Turned(_) => self.look.turn == 0. && !self.look.wrap,
                Text::None | Text::Several(_) | Text::Tick(..) => false,
            }
    }

    /// Whether it goes over the cells beside it, as those are slanted too.
    pub fn is_slanted(&self) -> bool {
        matches!(self.text, Text::Turned(_)) && self.look.turn != 0. && !is_upright(self.look.turn)
    }

    pub fn line_height(&self) -> Pixels {
        self.look.line_height()
    }

    pub fn is_empty(&self) -> bool {
        matches!(self.text, Text::None) && self.chart.is_empty()
    }

    pub fn height(&self) -> Pixels {
        let line = self.look.line_height();
        match &self.text {
            Text::None => Pixels::ZERO,
            Text::One(_) | Text::Tick(..) => line,
            Text::Several(lines) => lines.iter().map(|text| text.size(line).height).sum(),
            Text::Turned(turned) => turned.height,
        }
    }

    /// Where the box to tick is, if it has one.
    pub fn tick_square(&self, cell: Bounds<Pixels>, zoom: f32) -> Option<Bounds<Pixels>> {
        let Text::Tick(..) = self.text else {
            return None;
        };
        let pad = px((PAD + self.look.indent * INDENT) * zoom);
        let x = match self.align() {
            Align::Right => cell.right() - pad - self.width,
            Align::Center | Align::Across => cell.center().x - self.width / 2.,
            _ => cell.left() + pad,
        };
        let y = self.top(cell, zoom) + (self.look.line_height() - self.width) / 2.;
        Some(Bounds::new(point(x, y), size(self.width, self.width)))
    }

    /// Where its first line starts.
    fn top(&self, cell: Bounds<Pixels>, zoom: f32) -> Pixels {
        let free = (cell.size.height - self.height()).max(Pixels::ZERO);
        // Some room above and below, so that one line stands in the middle.
        let edge = (free / 2.).min(px(4. * zoom));
        cell.top() + (edge + (free - edge * 2.) * self.look.vertical).floor()
    }

    /// Paints the text in a cell. `room` can be wider than the cell when the
    /// text goes over the next ones.
    pub fn paint(&self, cell: Bounds<Pixels>, zoom: f32, window: &mut Window, cx: &mut App) {
        let line = self.look.line_height();
        let height = self.height();
        let mut y = self.top(cell, zoom);
        let pad = px(PAD * zoom);
        let indent = px(self.look.indent * INDENT * zoom);
        let align = self.align();
        let x = |width: Pixels| match align {
            Align::Right => cell.right() - pad - indent - width,
            Align::Center | Align::Across => cell.center().x - width / 2.,
            _ => cell.left() + pad + indent,
        };
        match &self.text {
            Text::None => {}
            Text::Tick(is_ticked, color) => {
                let square = self.tick_square(cell, zoom).expect("it has one");
                signs::paint_forms(signs::tick(*is_ticked, *color), square, window);
            }
            Text::Turned(turned) => {
                let edges = [px(PAD * zoom), px(4. * zoom)];
                turned.paint(cell, edges, x, window);
            }
            Text::One(text) => {
                let at = point(x(self.width), y);
                let _ = text.paint_background(at, line, TextAlign::Left, None, window, cx);
                let _ = text.paint(at, line, TextAlign::Left, None, window, cx);
            }
            Text::Several(lines) => {
                let side = match align {
                    Align::Right => TextAlign::Right,
                    Align::Center | Align::Across => TextAlign::Center,
                    _ => TextAlign::Left,
                };
                let left = cell.left() + pad + indent;
                let room = Bounds::new(point(left, y), size(cell.right() - pad - left, height));
                for text in lines {
                    let at = point(left, y);
                    let _ = text.paint_background(at, line, side, Some(room), window, cx);
                    let _ = text.paint(at, line, side, Some(room), window, cx);
                    y += text.size(line).height;
                }
            }
        }
    }
}

fn holds_files(book: &Book, id: Id, column: u32) -> bool {
    let columns = book.section(id).map(|section| section.columns());
    let column = columns.ok().and_then(|all| all.get(column as usize - 1));
    column.is_some_and(|column| column.look.is_file())
}

/// A document is known by its name. Its folders are seen on hover.
fn name_document(book: &Book, (id, row, column): (Id, u32, u32), shown: &mut Shown) {
    if row > 1 && shown.kind == ShownKind::Text && holds_files(book, id, column) {
        shown.text = file_name(&shown.text).to_owned();
        shown.marks.clear();
    }
}

/// What the cells of a book look like at one zoom.
pub(crate) struct Painter {
    pub zoom: f32,
    pub dark: bool,
    pub family: SharedString,
    pub ink: Hsla,
    paper: Hsla,
    looks: RefCell<HashMap<i32, Rc<CellLook>>>,
    painted: RefCell<HashMap<(Id, u32, u32), Rc<Painted>>>,
    pub shows_formulas: bool,
    formulas: RefCell<HashMap<Id, Rc<Formulas>>>,
}

type Formulas = HashMap<(u32, u32), String>;

impl Painter {
    pub fn new(zoom: f32, family: SharedString, p: Palette) -> Self {
        Self {
            zoom,
            dark: p.dark,
            family,
            ink: p.document_ink,
            paper: p.paper,
            looks: RefCell::default(),
            painted: RefCell::default(),
            shows_formulas: false,
            formulas: RefCell::default(),
        }
    }

    /// Something in the book changed.
    pub fn forget(&mut self) {
        self.looks.borrow_mut().clear();
        self.painted.borrow_mut().clear();
        self.formulas.borrow_mut().clear();
    }

    /// The formula of a cell, if cells show them.
    fn formula(&self, book: &Book, (id, row, column): (Id, u32, u32)) -> Option<String> {
        let formulas = self.shows_formulas.then(|| self.formulas_of(book, id))?;
        formulas.get(&(row, column)).cloned()
    }

    fn formulas_of(&self, book: &Book, id: Id) -> Rc<Formulas> {
        let mut kept = self.formulas.borrow_mut();
        let formulas = kept.entry(id).or_insert_with(|| {
            let formulas = book.formulas(id).into_iter();
            let numbers = book.numbers();
            let written = |(row, column, formula): (u32, u32, String)| {
                ((row, column), as_typed(&format!("={formula}"), numbers))
            };
            Rc::new(formulas.map(written).collect())
        });
        Rc::clone(formulas)
    }

    /// About how wide each column has to be for its longest formula.
    pub fn widths_of_formulas(&self, book: &Book, id: Id) -> BTreeMap<u32, f32> {
        let mut widths = BTreeMap::new();
        for ((_, column), formula) in self.formulas_of(book, id).iter() {
            let letters = formula.chars().count() as f32;
            let needed = (letters * 7.4 + 2. * PAD) * self.zoom;
            let width: &mut f32 = widths.entry(*column).or_default();
            *width = width.max(needed);
        }
        widths
    }

    /// A colour of the file, as it is seen on this background.
    pub fn color(&self, text: &str) -> Option<Hsla> {
        let rgb = Rgba::try_from(text).ok()?;
        let mut color = Hsla::from(rgb);
        if self.dark {
            // Light and dark change places, as the page does. Pure white becomes
            // the paper and not black.
            color.l = 0.12 + (1. - color.l) * 0.84;
        }
        Some(color)
    }

    /// The colour of a text on what is behind it. The light look shows the
    /// colours of the file as they are; the dark one changes them, so it sees
    /// to it that they can be read.
    pub fn text_color(&self, asked: Option<Hsla>, fill: Option<Hsla>) -> Hsla {
        let color = asked.unwrap_or(self.ink);
        if !self.dark {
            return color;
        }
        let back = fill.unwrap_or(self.paper);
        // A usual text on a bright fill is as dark as the paper.
        match asked.is_none() && contrast(color, back) < CONTRAST {
            true => readable(self.paper, back),
            false => readable(color, back),
        }
    }

    fn border(&self, value: &str) -> Option<Border> {
        let mut parts = value.split_whitespace();
        let (width, line) = match parts.next()? {
            "thin" => (1., Line::Solid),
            "medium" => (2., Line::Solid),
            "thick" => (3., Line::Solid),
            "double" => (3., Line::Double),
            "dotted" => (1., Line::Dotted),
            "dashed" => (1., Line::Dashed),
            _ => return None,
        };
        let color = parts.next().and_then(|color| self.color(color));
        Some(Border {
            width,
            color: color.unwrap_or(self.ink),
            line,
        })
    }

    pub fn look_of(&self, look: &Look, title: bool) -> CellLook {
        let family = match look.get(Attribute::Font) {
            // Free ones with the same widths come with the app.
            Some("Calibri") => "Carlito".into(),
            Some("Cambria") => "Caladea".into(),
            Some(name) if name != "none" => name.to_string().into(),
            _ => self.family.clone(),
        };
        let mut font = font(family);
        font.features = FIGURES.clone();
        if title || look.has(Attribute::Bold) {
            font.weight = FontWeight::BOLD;
        }
        if look.has(Attribute::Italic) {
            font.style = FontStyle::Italic;
        }
        let points = look.number(Attribute::Size).unwrap_or(USUAL_POINTS);
        let borders = [
            Attribute::Top,
            Attribute::Right,
            Attribute::Bottom,
            Attribute::Left,
        ];
        CellLook {
            font,
            size: text_size(points, self.zoom),
            color: look.get(Attribute::Color).and_then(|c| self.color(c)),
            fill: look.get(Attribute::Fill).and_then(|c| self.color(c)),
            align: match look.get(Attribute::Align) {
                Some("left") => Align::Left,
                Some("justify") => Align::Justify,
                Some("center") => Align::Center,
                Some("right") => Align::Right,
                Some("fill") => Align::Fill,
                Some("across") => Align::Across,
                _ => Align::ByKind,
            },
            vertical: match look.get(Attribute::Vertical) {
                Some("top") => 0.,
                Some("middle") => 0.5,
                _ => 1.,
            },
            turn: look.number(Attribute::Turn).unwrap_or(0.) as f32,
            indent: look.number(Attribute::Indent).unwrap_or(0.) as f32,
            wrap: look.has(Attribute::Wrap) || look.get(Attribute::Align) == Some("justify"),
            underline: look.has(Attribute::Underline),
            strike: look.has(Attribute::Strike),
            marks: look.marks() & ONLY_MARKS,
            borders: borders.map(|side| look.get(side).and_then(|value| self.border(value))),
            has_format: look.get(Attribute::Format).is_some_and(|f| f != "none")
                || look.kind().format(true, None).is_some(),
        }
    }

    pub fn style(&self, book: &Book, style: i32) -> Rc<CellLook> {
        let mut looks = self.looks.borrow_mut();
        let look = looks
            .entry(style)
            .or_insert_with(|| Rc::new(self.look_of(&book.look_of_style(style), false)));
        Rc::clone(look)
    }

    /// A cell with the look and the text it shows in this width.
    pub fn cell(
        &self,
        book: &Book,
        (id, row, column): (Id, u32, u32),
        width: Pixels,
        window: &Window,
    ) -> Rc<Painted> {
        if let Some(painted) = self.painted.borrow().get(&(id, row, column)) {
            return Rc::clone(painted);
        }
        let mut shown = book.shown(id, row, column);
        let mut look = self.look_here(book, (id, row, column), &shown);
        name_document(book, (id, row, column), &mut shown);
        let formula = self.formula(book, (id, row, column));
        let is_formula = formula.is_some();
        if let Some(formula) = formula {
            let look = Rc::make_mut(&mut look);
            (look.wrap, look.align) = (false, Align::Left);
            shown.text = formula;
            shown.kind = ShownKind::Text;
            shown.marks.clear();
            shown.is_ticked = None;
        }
        let number = match shown.kind {
            ShownKind::Number if !look.has_format => self.free(book, (id, row, column)),
            _ => None,
        };
        let chart = match is_formula {
            true => Vec::new(),
            false => self.chart_in(book, (id, row, column), &look),
        };
        if !chart.is_empty() && !is_formula {
            shown.text.clear();
        }
        let painted = self.shape(look, &shown, number, width, window);
        let painted = Rc::new(Painted { chart, ..painted });
        let mut kept = self.painted.borrow_mut();
        if kept.len() >= MOST_KEPT {
            kept.clear();
        }
        kept.insert((id, row, column), Rc::clone(&painted));
        painted
    }

    /// The color of a box to tick: that of the text, if it has one of its own.
    pub fn tick_color(&self, look: &CellLook, is_ticked: bool) -> Hsla {
        let usual = is_ticked.then(|| link_ink(self.dark));
        self.text_color(look.color.or(usual), look.fill)
    }

    /// The small chart that a cell shows. It has the color of its text, if that has one.
    pub fn chart_in(
        &self,
        book: &Book,
        (id, row, column): (Id, u32, u32),
        look: &CellLook,
    ) -> Vec<Stroke> {
        let Some(chart) = book.sparkline(id, row, column) else {
            return Vec::new();
        };
        let color = look.color.unwrap_or(link_ink(self.dark));
        sparkline::strokes(chart, self.text_color(Some(color), look.fill))
    }

    fn look_here(
        &self,
        book: &Book,
        (id, row, column): (Id, u32, u32),
        shown: &Shown,
    ) -> Rc<CellLook> {
        let has_names = book
            .section(id)
            .is_ok_and(|section| section.grid().is_none());
        if row > 1 && holds_files(book, id, column) {
            let mut look = CellLook::clone(&self.style(book, shown.style));
            look.indent += SIGN;
            return Rc::new(look);
        }
        if row > 1 || !has_names {
            let mut look = self.style(book, shown.style);
            if let Some(by_value) = &shown.by_value {
                let mut all = book.look_of_style(shown.style);
                all.extend(by_value);
                look = Rc::new(self.look_of(&all, false));
            }
            // A number at the right has its icon at the left.
            if matches!(book.sign(id, row, column), Some(Sign::Icon(..)))
                && look.align == Align::Left
            {
                Rc::make_mut(&mut look).indent += SIGN;
            }
            if book.link(id, row, column).is_some() {
                let look = Rc::make_mut(&mut look);
                look.underline = true;
                look.color.get_or_insert(link_ink(self.dark));
            }
            return look;
        }
        let mut look = self.name_look(book, id, column);
        look.wrap = false;
        if let Some(of_table) = &shown.by_value {
            let color = |attribute| of_table.get(attribute).and_then(|color| self.color(color));
            (look.fill, look.color) = (color(Attribute::Fill), color(Attribute::Color));
        }
        Rc::new(look)
    }

    /// What a cell shows on paper, a colour that its format gives, and its look.
    pub fn printed(
        &self,
        book: &Book,
        at: (Id, u32, u32),
        width: Pixels,
        window: &Window,
    ) -> (Shown, Option<Hsla>, Rc<CellLook>) {
        let mut shown = book.shown(at.0, at.1, at.2);
        let look = self.look_here(book, at, &shown);
        name_document(book, at, &mut shown);
        let color = shown.color.as_deref().and_then(|color| self.color(color));
        // Some texts depend on the room that there is.
        let is_repeated = |(_, mark): &(usize, Mark)| matches!(mark, Mark::Fill(_));
        let depends = shown.kind == ShownKind::Number && !look.has_format
            || look.align == Align::Fill
            || shown.marks.iter().any(is_repeated);
        if depends && !shown.text.is_empty() {
            let painted = self.shape(Rc::clone(&look), &shown, self.free(book, at), width, window);
            if let Text::One(line) = painted.text {
                shown.text = line.text.to_string();
            }
        }
        (shown, color, look)
    }

    /// The value of a cell whose decimals give way to its width.
    fn free(&self, book: &Book, (id, row, column): (Id, u32, u32)) -> Option<(f64, NumberFormat)> {
        match book.value(id, row, column) {
            Input::Number(number, _) => Some((number, book.numbers())),
            _ => None,
        }
    }

    /// How wide a column must be to show all of this cell in one line.
    pub fn needed_width(&self, book: &Book, at: (Id, u32, u32), window: &Window) -> Pixels {
        let mut shown = book.shown(at.0, at.1, at.2);
        name_document(book, at, &mut shown);
        // Repeated characters take what is left, and here nothing is.
        shown
            .marks
            .retain(|(_, mark)| matches!(mark, Mark::Width(_)));
        let mut look = CellLook::clone(&self.look_here(book, at, &shown));
        look.wrap = false;
        let has_icon = matches!(book.sign(at.0, at.1, at.2), Some(Sign::Icon(..)));
        let icon = if has_icon { ICON } else { 0. };
        let around = px((2. * PAD + icon + look.indent * INDENT + 1.) * self.zoom);
        let widest = px(4_000. * self.zoom);
        self.shape(Rc::new(look), &shown, None, widest, window)
            .width
            + around
    }

    /// The name of a column stands as its values do.
    fn name_look(&self, book: &Book, id: Id, column: u32) -> CellLook {
        let mut look = self.look_of(&Look::default(), true);
        look.vertical = 0.5;
        let of = book
            .section(id)
            .ok()
            .and_then(|section| section.columns().get(column as usize - 1));
        if let Some(of) = of {
            // What goes across can leave the first ones empty.
            let mut values = (2..50).map(|row| book.value(id, row, column));
            let value = values.find(|value| *value != Input::Empty);
            let value = value.unwrap_or(Input::Empty);
            let holds = of.typed().kind();
            let is_number = holds.is_number() && !holds.is_date()
                || matches!(value, Input::Number(..)) && !holds.is_date();
            look.align = match of.look.get(Attribute::Align) {
                Some("center") => Align::Center,
                Some("right") => Align::Right,
                None if is_number => Align::Right,
                None if holds == sheet_format::Kind::YesNo => Align::Center,
                None if matches!(value, Input::Boolean(_)) => Align::Center,
                None if matches!(value, Input::Number(..)) => Align::Right,
                _ => Align::Left,
            };
            // In the middle it would be under the sign.
            let has_sign =
                of.question.is_some() || crate::answers::relation(book, id, column).is_some();
            if has_sign && look.align != Align::Right {
                (look.align, look.indent) = (Align::Left, SIGN);
            }
        }
        look
    }

    /// A text that is not in the cell, but says how things are with it.
    pub fn quiet(&self, text: SharedString, color: Hsla, window: &Window) -> Painted {
        let mut look = self.look_of(&Look::default(), false);
        look.font.style = FontStyle::Italic;
        let line = self.line(&look, color, text, window);
        Painted {
            look: Rc::new(look),
            kind: ShownKind::Text,
            width: line.width(),
            text: Text::One(Box::new(line)),
            chart: Vec::new(),
        }
    }

    /// Words of a picture, where what is behind them is as on the screen.
    fn shaded(&self, mut words: Vec<(Range<usize>, TextStyle)>) -> Vec<(Range<usize>, TextStyle)> {
        for (_, style) in &mut words {
            if self.dark && style.highlight {
                style.highlight = false;
                style.look.fill = Some(TextColor::Rgb([0x53, 0x45, 0x1b]));
            }
        }
        words
    }

    fn run(&self, look: &CellLook, color: Hsla, len: usize) -> TextRun {
        let shade = |light, night| rgb(if self.dark { night } else { light }).into();
        let is_code = look.marks.has(Emphasis::CODE);
        TextRun {
            len,
            font: Font {
                family: match is_code {
                    true => CODE_FONT.into(),
                    false => look.font.family.clone(),
                },
                ..look.font.clone()
            },
            color,
            background_color: match () {
                _ if look.marks.has(Emphasis::HIGHLIGHT) => Some(shade(0xffedac, 0x53451b)),
                _ if is_code => Some(shade(0xeceff3, 0x34363a)),
                _ => None,
            },
            underline: look.underline.then_some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            }),
            strikethrough: look.strike.then_some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            }),
        }
    }

    /// Those of the words of a cell, some of which can stand out.
    fn runs(&self, look: &CellLook, color: Hsla, words: &[(&str, Emphasis)]) -> Vec<TextRun> {
        let words = words.iter();
        let runs = words.map(|(text, emphasis)| {
            if emphasis.is_none() {
                return self.run(look, color, text.len());
            }
            let mut look = look.clone();
            if emphasis.has(Emphasis::BOLD) {
                look.font.weight = FontWeight::BOLD;
            }
            if emphasis.has(Emphasis::ITALIC) {
                look.font.style = FontStyle::Italic;
            }
            look.underline |= emphasis.has(Emphasis::UNDERLINE);
            look.strike |= emphasis.has(Emphasis::STRIKE);
            look.marks = look.marks.with(*emphasis & ONLY_MARKS);
            self.run(&look, color, text.len())
        });
        runs.collect()
    }

    fn line(
        &self,
        look: &CellLook,
        color: Hsla,
        text: SharedString,
        window: &Window,
    ) -> ShapedLine {
        let run = self.run(look, color, text.len());
        window
            .text_system()
            .shape_line(text, look.size, &[run], None)
    }

    /// `number` is the value of a cell without a format, whose decimals give way
    /// to its width.
    fn shape(
        &self,
        look: Rc<CellLook>,
        shown: &Shown,
        number: Option<(f64, NumberFormat)>,
        width: Pixels,
        window: &Window,
    ) -> Painted {
        let asked = shown.color.as_deref().and_then(|color| self.color(color));
        let color = self.text_color(asked.or(look.color), look.fill);
        let indent = px(look.indent * INDENT * self.zoom);
        let room = (width - px(2. * PAD * self.zoom) - indent).max(px(1.));
        let mut painted = Painted {
            look: Rc::clone(&look),
            kind: shown.kind,
            text: Text::None,
            width: Pixels::ZERO,
            chart: Vec::new(),
        };
        if let Some(is_ticked) = shown.is_ticked {
            painted.kind = ShownKind::YesNo;
            painted.width = signs::icon_size(&look);
            painted.text = Text::Tick(is_ticked, self.tick_color(&look, is_ticked));
            return painted;
        }
        if shown.text.is_empty() && shown.marks.is_empty() {
            return painted;
        }
        // The screen has a line in one size only, and none that reaches both sides.
        let has_scripts = |one: Emphasis| !(one & Emphasis::SCRIPTS).is_none();
        if look.turn != 0.
            || has_scripts(look.marks)
            || look.align == Align::Justify && shown.kind == ShownKind::Text
            || shown.runs().iter().any(|(_, one)| has_scripts(*one))
        {
            let line = shown.text.replace("\r\n", " ").replace(['\n', '\r'], " ");
            let line = self.line(&look, color, line.into(), window);
            let wide = room;
            let room = turned::room(line.width(), look.line_height(), look.turn);
            let cell = SheetCell {
                row: 0,
                column: 0,
                rows: 1,
                columns: 1,
                text: shown.text.clone(),
                words: self.shaded(printed_words(shown, look.marks)),
                look: printed(&look, shown.kind, Some(color)),
                link: None,
                sign: None,
            };
            let turned = Turned {
                cell: Rc::new(cell),
                height: room.height,
            };
            painted.width = room.width;
            painted.text = Text::Turned(match look.turn {
                0. => turned.upright(wide, window.scale_factor()),
                _ => turned,
            });
            return painted;
        }
        if shown.kind == ShownKind::Text && look.wrap {
            let runs = self.runs(&look, color, &shown.words());
            let text = SharedString::from(shown.text.clone());
            let shaped = window
                .text_system()
                .shape_text(text, look.size, &runs, Some(room), None);
            if let Ok(lines) = shaped {
                painted.width = room;
                painted.text = Text::Several(lines.into_vec());
                return painted;
            }
        }
        let in_line = |text: &str| text.replace("\r\n", " ").replace(['\n', '\r'], " ");
        let text = if shown.text.contains(['\n', '\r']) {
            in_line(&shown.text)
        } else {
            shown.text.clone()
        };
        let mut line = if shown.runs().is_empty() {
            let text = self.filled(&look, &text, &shown.marks, room, window);
            self.line(&look, color, text, window)
        } else {
            let words = shown.words().into_iter();
            let words: Vec<_> = words.map(|(text, of)| (in_line(text), of)).collect();
            let words: Vec<_> = words.iter().map(|(text, of)| (&**text, *of)).collect();
            let text = words.iter().map(|(text, _)| *text).collect::<String>();
            let runs = self.runs(&look, color, &words);
            let system = window.text_system();
            system.shape_line(text.into(), look.size, &runs, None)
        };
        // A number may take the space at the edge before it is cut.
        let most = room + px(1.6 * PAD * self.zoom);
        if shown.kind == ShownKind::Number && line.width() > most {
            let digit = self.line(&look, color, "0".into(), window).width();
            let places = (room / digit) as usize;
            let short = number
                .and_then(|(number, numbers)| Some(numbers.write_plain(&shorter(number, places)?)));
            let short = short.unwrap_or_else(|| "#".repeat(places.max(1)));
            line = self.line(&look, color, short.into(), window);
        } else if look.align == Align::Fill && !text.is_empty() && line.width() > Pixels::ZERO {
            let times = ((room / line.width()) as usize).max(1);
            line = self.line(&look, color, text.repeat(times).into(), window);
        }
        painted.width = line.width();
        painted.text = Text::One(Box::new(line));
        painted
    }

    /// The text with the spaces and the repeated character that its format asks
    /// for, as wide as this cell.
    fn filled(
        &self,
        look: &CellLook,
        text: &str,
        marks: &[(usize, Mark)],
        room: Pixels,
        window: &Window,
    ) -> SharedString {
        let Some((at, fill)) = marks.iter().find_map(|(at, mark)| match mark {
            Mark::Fill(fill) => Some((*at, *fill)),
            Mark::Width(_) => None,
        }) else {
            return text.to_string().into();
        };
        let width = |text: String| self.line(look, self.ink, text.into(), window).width();
        let used = width(text.to_string());
        let each = width(fill.to_string().repeat(10)) / 10.;
        let free = room - used;
        if each <= Pixels::ZERO || free <= Pixels::ZERO || !text.is_char_boundary(at) {
            return text.to_string().into();
        }
        let times = (free / each) as usize;
        let (before, after) = text.split_at(at);
        format!("{before}{}{after}", fill.to_string().repeat(times)).into()
    }

    /// How tall a row must be for this cell, if it is taller than usual.
    pub fn needed_height(
        &self,
        book: &Book,
        at: (Id, u32, u32),
        width: Pixels,
        window: &Window,
    ) -> f64 {
        let cell = self.cell(book, at, width, window);
        let line = cell.look.line_height();
        f64::from(cell.height().max(line)) + 4. * f64::from(self.zoom)
    }

    /// The same for one line of its text.
    pub fn needed_for_line(&self, book: &Book, (id, row, column): (Id, u32, u32)) -> f64 {
        let look = self.style(book, book.shown(id, row, column).style);
        f64::from(look.line_height()) + 4. * f64::from(self.zoom)
    }
}

/// A colour as paper has it.
pub(crate) fn rgb_of(color: Hsla) -> [u8; 3] {
    let color = Rgba::from(color);
    [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8)
}

pub(crate) fn text_size(points: f64, zoom: f32) -> Pixels {
    px(points as f32 / USUAL_POINTS as f32 * USUAL_SIZE * zoom)
}

/// A number with fewer decimals, or as a power of ten, in this many places.
fn shorter(number: f64, places: usize) -> Option<String> {
    let whole = format!("{number:.0}");
    // Without the point there would be room for no decimal.
    if whole.len() <= places {
        let free = places - whole.len();
        for decimals in (1..free.min(15)).rev() {
            let text = format!("{number:.decimals$}");
            if text.len() <= places {
                let text = text.trim_end_matches('0').trim_end_matches('.');
                // What is left of a small number must still be near it.
                let is_near = |shown: f64| (shown - number).abs() <= number.abs() * 0.05;
                if number.abs() >= 0.001 || number == 0. || text.parse::<f64>().is_ok_and(is_near) {
                    return Some(text.into());
                }
            }
        }
        if number.abs() >= 0.5 {
            return Some(whole);
        }
    }
    (0..=5).rev().find_map(|decimals| {
        let text = format!("{number:.decimals$e}");
        let (digits, exponent) = text.split_once('e')?;
        let digits = match digits.contains('.') {
            true => digits.trim_end_matches('0').trim_end_matches('.'),
            false => digits,
        };
        let (sign, exponent) = match exponent.strip_prefix('-') {
            Some(exponent) => ('-', exponent),
            None => ('+', exponent),
        };
        let text = format!("{digits}E{sign}{exponent:0>2}");
        (text.len() <= places).then_some(text)
    })
}

/// The contrast that WCAG asks for in a text of this size.
const CONTRAST: f32 = 4.5;

/// How much light a colour gives, from 0 to 1, as WCAG measures it.
fn luminance(color: Hsla) -> f32 {
    let color = Rgba::from(color);
    let light = |part: f32| match part <= 0.04045 {
        true => part / 12.92,
        false => ((part + 0.055) / 1.055).powf(2.4),
    };
    0.2126 * light(color.r) + 0.7152 * light(color.g) + 0.0722 * light(color.b)
}

fn contrast(one: Hsla, other: Hsla) -> f32 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// The same hue, only as much lighter or darker as it needs to be read on this
/// background.
fn readable(color: Hsla, back: Hsla) -> Hsla {
    if contrast(color, back) >= CONTRAST {
        return color;
    }
    let with = |l: f32| Hsla { l, ..color };
    // White or black is always enough, and what is between grows evenly.
    let towards = |end: f32| {
        (contrast(with(end), back) >= CONTRAST).then(|| {
            let (mut short, mut enough) = (color.l, end);
            for _ in 0..12 {
                let middle = (short + enough) / 2.;
                match contrast(with(middle), back) >= CONTRAST {
                    true => enough = middle,
                    false => short = middle,
                }
            }
            enough
        })
    };
    let near = |l: &f32| (l - color.l).abs();
    [towards(0.), towards(1.)]
        .into_iter()
        .flatten()
        .min_by(|one, other| near(one).total_cmp(&near(other)))
        .map_or(color, with)
}

#[cfg(test)]
mod tests {
    use super::{CONTRAST, Painter, Palette, contrast, shorter};

    #[test]
    fn the_dark_look_keeps_colours_readable() {
        let painter = |dark| Painter::new(1., "".into(), Palette::new(dark, Default::default()));
        let (light, dark) = (painter(false), painter(true));
        let colors = [
            None,
            Some("#0000ff"),
            Some("#ff0000"),
            Some("#1f4e79"),
            Some("#888888"),
            Some("#000000"),
            Some("#ffffff"),
        ];
        let fills = [
            None,
            Some("#ffffff"),
            Some("#eef3f8"),
            Some("#fff2cc"),
            Some("#ffff00"),
            Some("#ff0000"),
            Some("#1f4e79"),
            Some("#000000"),
        ];
        for text in colors {
            for fill in fills {
                let shown = |painter: &Painter| {
                    let of = |color: Option<&str>| color.and_then(|color| painter.color(color));
                    painter.text_color(of(text), of(fill))
                };
                let asked = text.and_then(|text| light.color(text));
                assert_eq!(shown(&light), asked.unwrap_or(light.ink));

                let back = fill.and_then(|fill| dark.color(fill));
                let (color, back) = (shown(&dark), back.unwrap_or(dark.paper));
                let contrast = contrast(color, back);
                assert!(contrast >= CONTRAST, "{text:?} on {fill:?}: {contrast}");
                if let Some(asked) = asked {
                    assert_eq!(
                        (color.h, color.s),
                        (asked.h, asked.s),
                        "{text:?} on {fill:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_long_number_gives_up_decimals_first() {
        for (number, places, text) in [
            (1. / 3., 10, Some("0.33333333")),
            (1. / 3., 4, Some("0.33")),
            (12345.678, 8, Some("12345.68")),
            (12345.678, 6, Some("12346")),
            (12345.678, 5, Some("12346")),
            (12345.678, 4, None),
            (123_456_789_012., 7, Some("1.2E+11")),
            (-2.5, 4, Some("-2.5")),
            (0.000_012_3, 8, Some("0.000012")),
            (0.000_012_3, 7, Some("1.2E-05")),
        ] {
            assert_eq!(
                shorter(number, places).as_deref(),
                text,
                "{number} {places}"
            );
        }
    }
}
