//! How a whole line stands on the page, and what stands apart from the lines.

use crate::{CellLine, CellSide, Document, Kind, Node, TextColor, Word, read_words};
use std::{
    fmt,
    ops::{Range, RangeInclusive},
};

/// Points or centimetres, in hundredths.
#[derive(Clone, Copy, Default, Eq, Hash, PartialEq, PartialOrd)]
pub struct Measure(i32);

impl Measure {
    pub const ZERO: Self = Self(0);

    pub fn new(value: f32) -> Self {
        Self((value * 100.).round() as i32)
    }

    /// Points, to the nearest tenth.
    pub fn of_tenths(points: f32) -> Self {
        Self((points * 10.).round() as i32 * 10)
    }

    pub fn value(self) -> f32 {
        self.0 as f32 / 100.
    }

    /// Of centimetres, in points.
    pub fn points(self) -> f32 {
        self.value() * POINTS_IN_CM
    }

    /// Centimetres for this many points.
    pub fn of_points(points: f32) -> Self {
        Self::new(points / POINTS_IN_CM)
    }

    /// Centimetres, or how many times something is: a number with at most two decimals.
    pub fn read(text: &str, range: &RangeInclusive<f32>) -> Option<Self> {
        Self::read_with(text, range, 2)
    }

    /// Points, which have at most one decimal.
    pub fn read_points(text: &str, range: &RangeInclusive<f32>) -> Option<Self> {
        Self::read_with(text, range, 1)
    }

    fn read_with(text: &str, range: &RangeInclusive<f32>, decimals: usize) -> Option<Self> {
        let digits = text.strip_prefix('-').unwrap_or(text);
        let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
        let is_number = |text: &str, most: usize| {
            (1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
        };
        let value =
            (is_number(whole, 4) && is_number(part, decimals)).then(|| text.parse().ok())??;
        range.contains(&value).then(|| Self::new(value))
    }

    /// Two of them with something between.
    pub fn read_pair(text: &str, between: char, range: &RangeInclusive<f32>) -> Option<[Self; 2]> {
        let (one, other) = text.split_once(between)?;
        Some([Self::read(one, range)?, Self::read(other, range)?])
    }
}

const POINTS_IN_CM: f32 = 72. / 2.54;

/// The size of a picture whose `box` is `said`. A side that it leaves at zero is in
/// proportion to the other.
pub fn picture_size(said: Option<[f32; 2]>, own: [f32; 2]) -> [f32; 2] {
    let of = |side: usize, by: f32| own[side] * by / own[1 - side].max(0.01);
    match said {
        Some([width, height]) if width > 0. && height > 0. => [width, height],
        Some([width, _]) if width > 0. => [width, of(1, width)],
        Some([_, height]) if height > 0. => [of(0, height), height],
        _ => own,
    }
}

/// How much of a text comes before the point of its first number, which is what a decimal
/// tab lines up. In `1,250` and `1.250.000` there is none, so the whole number does.
pub fn before_point(text: &str) -> usize {
    let Some(start) = text.find(|ch: char| ch.is_ascii_digit()) else {
        return text.len();
    };
    let number = &text[start..];
    let end = number.find(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '.' | ','));
    let number = number[..end.unwrap_or(number.len())].trim_end_matches(['.', ',']);
    let point = number.rfind(['.', ',']).filter(|&at| {
        let (whole, mark) = (&number[..at], &number[at..=at]);
        let is_thousands = mark == "," && number.len() - at == 4;
        !whole.contains(mark) && !is_thousands
    });
    start + point.unwrap_or(number.len())
}

impl fmt::Display for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", f64::from(self.0) / 100.)
    }
}

/// As it is written, which is also how the trees of the corpus show it.
impl fmt::Debug for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The room above or below a line, in points.
pub(crate) const ROOM: RangeInclusive<f32> = 0. ..=200.;
pub(crate) const LINE_SPACING: RangeInclusive<f32> = 0.5..=5.;
/// Centimetres on a page. Something can hang over its edge.
pub(crate) const PLACE: RangeInclusive<f32> = -60. ..=60.;
pub(crate) const PADDING: RangeInclusive<f32> = 0. ..=72.;
pub(crate) const HEIGHT: RangeInclusive<f32> = 0.1..=50.;
/// How far apart the places of tabs are where nothing says one, in points.
pub const TAB_STOP: f32 = 36.;

/// How a line stands: the box around it and the room it takes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LineLook {
    pub fill: Option<TextColor>,
    /// For each side of [`CellSide::EACH`].
    pub lines: [Option<CellLine>; 4],
    /// In points.
    pub above: Option<Measure>,
    pub below: Option<Measure>,
    pub line_spacing: Option<Measure>,
    /// From the left and from the right, in centimetres.
    pub indent: Option<[Measure; 2]>,
    pub first_line: Option<Measure>,
}

impl LineLook {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    pub fn has_box(self) -> bool {
        self.fill.is_some() || self.lines.iter().any(Option::is_some)
    }

    /// Whether a line below with that look is in the same box.
    pub fn joins(self, below: Self) -> bool {
        self.has_box()
            && (self.fill, self.lines, self.indent) == (below.fill, below.lines, below.indent)
    }

    /// This look, with what `inner` says instead where it says something.
    pub fn with(self, inner: Self) -> Self {
        let lines = std::array::from_fn(|side| inner.lines[side].or(self.lines[side]));
        Self {
            fill: inner.fill.or(self.fill),
            lines,
            above: inner.above.or(self.above),
            below: inner.below.or(self.below),
            line_spacing: inner.line_spacing.or(self.line_spacing),
            indent: inner.indent.or(self.indent),
            first_line: inner.first_line.or(self.first_line),
        }
    }

    pub(crate) fn of_tokens(kinds: impl Iterator<Item = Kind>) -> Self {
        let mut look = Self::default();
        let mut all = None;
        let mut sides = [None; 4];
        for kind in kinds {
            match kind {
                Kind::Fill(color) => look.fill = color,
                Kind::Border(CellSide::All, line) => all = line,
                Kind::Border(side, line) => {
                    let at = CellSide::EACH.iter().position(|each| *each == side);
                    sides[at.expect("one side")] = Some(line);
                }
                Kind::Above(points) => look.above = Some(points),
                Kind::Below(points) => look.below = Some(points),
                Kind::LineSpacing(times) => look.line_spacing = Some(times),
                Kind::Indent(left, right) => look.indent = Some([left, right]),
                Kind::FirstLine(more) => look.first_line = Some(more),
                _ => {}
            }
        }
        look.lines = sides.map(|side| side.unwrap_or(all));
        look
    }
}

/// As it is written between the braces of a group.
impl fmt::Display for LineLook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut words = Vec::new();
        let mut word = |name: &str, value: String| words.push(crate::write_word(name, &value));
        if let Some(fill) = self.fill {
            word("fill", fill.to_string());
        }
        match self.lines {
            [Some(line), a, b, c] if [a, b, c] == [Some(line); 3] => {
                word("border", CellLine::write(Some(line)));
            }
            lines => {
                for (side, line) in CellSide::EACH.into_iter().zip(lines) {
                    if line.is_some() {
                        word(side.name(), CellLine::write(line));
                    }
                }
            }
        }
        if let Some(above) = self.above {
            word("above", above.to_string());
        }
        if let Some(below) = self.below {
            word("below", below.to_string());
        }
        if let Some(times) = self.line_spacing {
            word("line-spacing", times.to_string());
        }
        if let Some([left, right]) = self.indent {
            word(
                "indent",
                match right {
                    Measure::ZERO => left.to_string(),
                    _ => format!("{left},{right}"),
                },
            );
        }
        if let Some(more) = self.first_line {
            word("first-line", more.to_string());
        }
        f.write_str(&words.join(" "))
    }
}

/// Where the text before the next tab stands at a place.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TabAlignment {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

/// What fills the way to a place.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabFill {
    Dots,
    Dashes,
    Underline,
}

/// A place where a tab goes, in centimetres from the left edge of the line.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TabStop {
    pub at: Measure,
    pub alignment: TabAlignment,
    pub fill: Option<TabFill>,
}

impl TabStop {
    /// `8 center, 16 right dots`. None if one of them cannot be read.
    pub fn read_all(text: &str) -> Option<Vec<Self>> {
        let mut stops = Vec::new();
        for text in text.split(',') {
            let mut words = text.split_whitespace();
            let mut stop = Self {
                at: Measure::read(words.next()?, &PLACE)?,
                ..Self::default()
            };
            for word in words {
                match word {
                    "center" => stop.alignment = TabAlignment::Center,
                    "right" => stop.alignment = TabAlignment::Right,
                    "decimal" => stop.alignment = TabAlignment::Decimal,
                    "dots" => stop.fill = Some(TabFill::Dots),
                    "dashes" => stop.fill = Some(TabFill::Dashes),
                    "underline" => stop.fill = Some(TabFill::Underline),
                    _ => return None,
                }
            }
            stops.push(stop);
        }
        stops.sort_by_key(|stop| stop.at.0);
        Some(stops)
    }

    pub fn write_all(stops: &[Self]) -> String {
        stops
            .iter()
            .map(Self::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl fmt::Display for TabStop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.at)?;
        f.write_str(match self.alignment {
            TabAlignment::Left => "",
            TabAlignment::Center => " center",
            TabAlignment::Right => " right",
            TabAlignment::Decimal => " decimal",
        })?;
        f.write_str(match self.fill {
            None => "",
            Some(TabFill::Dots) => " dots",
            Some(TabFill::Dashes) => " dashes",
            Some(TabFill::Underline) => " underline",
        })
    }
}

/// The lines that a table has where nothing is said of one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TableLines {
    #[default]
    All,
    /// Only between the rows.
    Rows,
    None,
}

impl TableLines {
    pub const ALL: [Self; 3] = [Self::All, Self::Rows, Self::None];

    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Rows => "rows",
            Self::None => "none",
        }
    }

    pub(crate) fn read(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|lines| lines.name() == name)
    }
}

/// Where a text stands in a room that is higher.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VerticalAlignment {
    #[default]
    Top,
    Middle,
    Bottom,
}

impl VerticalAlignment {
    pub const ALL: [Self; 3] = [Self::Top, Self::Middle, Self::Bottom];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Middle => "middle",
            Self::Bottom => "bottom",
        }
    }

    pub(crate) fn read(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.name() == name)
    }
}

/// What a whole table says in its first cell.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TableLook {
    pub lines: TableLines,
    /// How those lines are, where that is not as usual.
    pub line: Option<CellLine>,
    /// The font and size of all its text.
    pub font: Option<crate::PageFont>,
    pub size: Option<crate::TextSize>,
    /// Above and below the text of a cell, and at its sides, in points.
    pub padding: Option<[Measure; 2]>,
    /// None at the left.
    pub place: Option<crate::BlockAlignment>,
}

/// The pages that a header or a footer is for.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum RunningPages {
    #[default]
    All,
    First,
    Even,
}

impl RunningPages {
    pub(crate) fn read(name: &str) -> Option<Self> {
        match name {
            "first" => Some(Self::First),
            "even" => Some(Self::Even),
            _ => None,
        }
    }

    /// The words of its group.
    fn words(self) -> &'static str {
        match self {
            Self::All => "",
            Self::First => " {pages=first}",
            Self::Even => " {pages=even}",
        }
    }

    /// The first line of a header or a footer for these pages.
    pub(crate) fn head(self, is_header: bool) -> String {
        let name = if is_header { "header" } else { "footer" };
        format!("[{name}]{}", self.words())
    }
}

/// The forms that a text can have, as on slides.
pub const SHAPES: [&str; 24] = [
    "rectangle",
    "rounded",
    "oval",
    "triangle",
    "diamond",
    "hexagon",
    "pentagon",
    "chevron",
    "arrow",
    "arrow-left",
    "arrow-up",
    "arrow-down",
    "arrow-both",
    "right-triangle",
    "parallelogram",
    "trapezoid",
    "octagon",
    "plus",
    "star",
    "callout",
    "brace-left",
    "brace-right",
    "bracket-left",
    "bracket-right",
];

/// What says where something stands that is not in the text, and how it looks there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Apart {
    Text,
    Line,
    Figure,
    /// Of a `::: box`, which is in the text.
    Box,
}

impl Apart {
    /// Whether one of them can have this word with that value.
    pub fn allows(self, name: &str, value: &str) -> bool {
        use Apart::*;
        let measure = |range: RangeInclusive<f32>| Measure::read(value, &range).is_some();
        let color = || value == "none" || TextColor::read(value).is_some();
        if self == Box {
            return match name {
                "fill" => TextColor::read(value).is_some(),
                "border" => Figure.allows(name, value),
                "corner" => Measure::read_points(value, &(0. ..=500.)).is_some(),
                "padding" => crate::boxed::read_padding(value).is_some(),
                _ => false,
            };
        }
        match name {
            "at" => Measure::read_pair(value, ',', &PLACE).is_some(),
            "to" => self == Line && Measure::read_pair(value, ',', &PLACE).is_some(),
            "box" => self != Line && Measure::read_pair(value, 'x', &(0.0..=60.)).is_some(),
            "place" => value == "page",
            "wrap" => self != Line && value == "around",
            "layer" => value.parse::<i32>().is_ok(),
            "border" => CellLine::read(value).is_some_and(|line| {
                line.is_none_or(|line| line.style.pattern != crate::Pattern::Double)
            }),
            "arrow" => self == Line && matches!(value, "start" | "end" | "both"),
            "shape" => self != Line && SHAPES.contains(&value),
            "corner" => self != Line && measure(0. ..=500.),
            "turn" => self != Line && measure(-360. ..=360.),
            "transparency" => {
                let part = value
                    .strip_suffix('%')
                    .and_then(|part| part.parse::<u8>().ok());
                self != Line && part.is_some_and(|part| part <= 100)
            }
            "fill" | "color" => self == Text && color(),
            "fade" => self == Text && crate::Fade::read(value).is_some(),
            "font" => self == Text && crate::PageFont::from_name(value).is_some(),
            "size" => self == Text && crate::TextSize::read(value).is_some(),
            "align" => self == Text && matches!(value, "left" | "center" | "right" | "justify"),
            "vertical" => self == Text && VerticalAlignment::read(value).is_some(),
            "margin" => {
                let all: Vec<_> = value
                    .split(',')
                    .map(|part| Measure::read(part, &(0. ..=500.)))
                    .collect();
                self == Text && matches!(all.len(), 1 | 4) && all.iter().all(Option::is_some)
            }
            _ => false,
        }
    }
}

/// Where something stands that is not in the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// In centimetres, from the paper or from the line that follows.
    pub at: [Measure; 2],
    pub on_page: bool,
    pub size: Option<[Measure; 2]>,
    pub around: bool,
    pub layer: i32,
}

impl<'a> Node<'a> {
    fn group(self) -> impl Iterator<Item = Node<'a>> {
        self.child(Kind::Attributes)
            .into_iter()
            .flat_map(Node::children)
    }

    /// What a line says about its box and its room.
    pub fn line_look(self) -> LineLook {
        match self.kind() {
            Kind::Heading(_) | Kind::Paragraph | Kind::Clause | Kind::Bullet => {
                LineLook::of_tokens(self.group().map(Node::kind))
            }
            _ => LineLook::default(),
        }
    }

    pub fn tabs(self) -> Vec<TabStop> {
        let word = self.group().find(|node| node.kind() == Kind::Tabs);
        let text = word.map(|word| word.text().trim_matches('"'));
        text.and_then(TabStop::read_all).unwrap_or_default()
    }

    /// The words that say where something stands and how it looks: of a `[text]`, a `[line]`,
    /// a `::: box` and a picture.
    pub fn apart(self) -> Vec<Word<'a>> {
        let is_apart = matches!(
            self.kind(),
            Kind::TextBox | Kind::Box | Kind::HorizontalLine | Kind::Figure | Kind::Picture
        );
        let Some(group) = self.child(Kind::Attributes).filter(|_| is_apart) else {
            return Vec::new();
        };
        let start = group.text().find('{').map_or(0, |open| open + 1);
        let words = read_words(&group.text()[start..group.text().len() - 1]);
        // One that does nothing is not among them.
        let known: Vec<_> = group
            .children()
            .filter(|node| node.kind() == Kind::Look)
            .map(|node| node.span().end - group.span().start - start)
            .collect();
        let words = words.into_iter().flatten();
        words
            .filter(|word| known.contains(&word.span.end))
            .collect()
    }

    /// None for what stands in the text.
    pub fn placed(self) -> Option<Placed> {
        let words = self.apart();
        let value = |name: &str| {
            words
                .iter()
                .find(|word| word.name == name)?
                .value
                .as_deref()
        };
        let at = Measure::read_pair(value("at")?, ',', &PLACE)?;
        Some(Placed {
            at,
            on_page: value("place").is_some(),
            size: value("box").and_then(|size| Measure::read_pair(size, 'x', &(0.0..=60.))),
            around: value("wrap").is_some(),
            layer: value("layer")
                .and_then(|layer| layer.parse().ok())
                .unwrap_or(0),
        })
    }

    /// The pages that a header or a footer is for.
    pub fn running_pages(self) -> RunningPages {
        self.group()
            .find_map(|node| match node.kind() {
                Kind::Pages(pages) => Some(pages),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Whether it holds lines below its head: a header, a footer or a text that stands apart.
    pub fn is_apart(self) -> bool {
        matches!(self.kind(), Kind::Header | Kind::Footer | Kind::TextBox)
    }
}

/// The numbers of the lines of a document. A header or a footer belongs to the
/// page and stands outside the text, so its lines have none. Text that repeats is one block, whose
/// first line has the number of all.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NumberedLines(Vec<Unnumbered>);

/// Lines without a number of their own.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Unnumbered {
    lines: Range<usize>,
    /// Whether they belong to the line above, as those of a repeat do.
    is_block: bool,
}

impl NumberedLines {
    pub fn of(document: &Document) -> Self {
        let source = document.source();
        let (mut line, mut counted) = (0, 0);
        let mut line_at = |at: usize| {
            line += source[counted..at].matches('\n').count();
            counted = at;
            line
        };
        let mut left = Vec::new();
        let mut blocks = document.blocks().peekable();
        // The lines of each repeat, from the start of the first one to that of the last one.
        let repeats = document.repeats().into_iter();
        let repeats = repeats.map(|repeat| (repeat.start.span().start, repeat.end.span().start));
        let mut inside = repeats.peekable();
        while let Some(head) = blocks.next() {
            let is_running = matches!(head.kind(), Kind::Header | Kind::Footer);
            while let Some((first, last)) = inside.next_if(|(first, _)| *first < head.span().end) {
                if !is_running {
                    let (first, last) = (line_at(first), line_at(last));
                    left.push(Unnumbered {
                        lines: first + 1..last + 1,
                        is_block: true,
                    });
                }
            }
            if !is_running {
                continue;
            }
            let mut end = head.span().end;
            // An indented empty line below it is still in its frame.
            let is_held =
                |next: &Node<'_>| next.kind() == Kind::Blank && next.text().starts_with("  ");
            while let Some(held) = blocks.next_if(is_held) {
                end = held.span().end;
            }
            let first = line_at(head.span().start);
            let last = line_at(end) + usize::from(!source[..end].ends_with('\n'));
            left.push(Unnumbered {
                lines: first..last,
                is_block: false,
            });
        }
        Self(left)
    }

    /// The number of a line of the source, which is counted from 0.
    pub fn at(&self, line: usize) -> Option<usize> {
        let mut number = line + 1;
        for left in self.0.iter().take_while(|left| left.lines.start <= line) {
            if left.lines.contains(&line) {
                return None;
            }
            number -= left.lines.len();
        }
        Some(number)
    }

    /// How many lines before this one have a number.
    pub fn before(&self, line: usize) -> usize {
        let left = self.0.iter().map(|left| &left.lines);
        let left = left.take_while(|lines| lines.start < line);
        line - left
            .map(|lines| lines.end.min(line) - lines.start)
            .sum::<usize>()
    }

    /// The number that says where a line is: its own, or that of the block it is in.
    pub fn place(&self, line: usize) -> Option<usize> {
        let mut blocks = self.0.iter().filter(|left| left.is_block);
        let around = blocks.find(|left| left.lines.contains(&line));
        self.at(around.map_or(line, |left| left.lines.start - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_headers_and_footers_have_no_number() {
        let numbers = |source: &str| {
            let lines = NumberedLines::of(&crate::parse(source));
            let count = source.lines().count();
            (0..count).map(|line| lines.at(line)).collect::<Vec<_>>()
        };
        assert_eq!(
            numbers("[header]\r\n  Logo\r\n  \r\nOne\r\n\r\n[footer]\r\n  Page\r\nThree"),
            [None, None, None, Some(1), Some(2), None, None, Some(3)]
        );
        assert_eq!(numbers("One\n[footer]\n  Page"), [Some(1), None, None]);
        // The edges of a box and of code are lines as any other.
        let edges = "A\n::: box\nB\n:::\n```\nC\n```\nD";
        assert_eq!(numbers(edges), (1..=8).map(Some).collect::<Vec<_>>());
        // Lines that repeat are one block.
        let repeat = "A\n::: for each s in S\n#. B\n   C\n:::\nD\n:::\n- E\n  ::: for each s in S\n  F\n  :::\n  G";
        let expected = [1, 2, 0, 0, 0, 3, 4, 5, 6, 0, 0, 7].map(|n| (n > 0).then_some(n));
        assert_eq!(numbers(repeat), expected);
        let lines = NumberedLines::of(&crate::parse(repeat));
        assert_eq!(
            [2, 4, 5, 9].map(|line| lines.place(line)),
            [2, 2, 3, 6].map(Some)
        );
    }

    #[test]
    fn a_decimal_tab_finds_the_point_of_a_number() {
        for (text, before) in [
            ("1,250.00", "1,250"),
            ("1.250,00", "1.250"),
            ("12.5 per cent", "12"),
            ("£0.125", "£0"),
            ("1,250", "1,250"),
            ("1.250.000", "1.250.000"),
            ("42.", "42"),
            ("(7.50)", "(7"),
            ("none", "none"),
        ] {
            assert_eq!(&text[..before_point(text)], before);
        }
    }
}
