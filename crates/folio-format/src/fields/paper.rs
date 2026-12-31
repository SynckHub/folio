//! The paper a document prints on, and its margins.

use std::fmt;

use super::{Fields, Length, LengthUnit};

/// The papers with a name: their short and long sides in points.
const NAMED: [(&str, (f32, f32)); 5] = [
    ("a4", (595.2756, 841.8898)),
    ("letter", (612., 792.)),
    ("legal", (612., 1008.)),
    ("a3", (841.8898, 1190.5512)),
    ("a5", (419.5276, 595.2756)),
];
/// How long a side of any other paper can be, in points: from 5 to 55 cm.
const SIDES: std::ops::RangeInclusive<f32> = 141.7..=1560.;
/// The room that wide margins leave on small paper, in points.
const LEAST_TEXT: f32 = 72.;

/// A paper, whichever way it lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paper {
    Named(&'static str, (f32, f32)),
    Own(Length, Length),
}

impl Paper {
    /// Reads a name, or two lengths such as `21 cm x 29.7 cm`. A number alone
    /// takes the unit of the other one, or else `unit`.
    pub fn read(text: &str, unit: Option<LengthUnit>) -> Option<Self> {
        let text = text.trim();
        if let Some((name, size)) = NAMED.into_iter().find(|(name, _)| *name == text) {
            return Some(Self::Named(name, size));
        }
        let (one, other) = text.split_once(['x', 'X', '×'])?;
        let named = Length::read(one, None).map(Length::unit);
        let other = Length::read(other, named.or(unit))?;
        let one = Length::read(one, Some(other.unit()))?;
        let sides = [one, other].map(Length::points);
        sides
            .iter()
            .all(|side| SIDES.contains(side))
            .then_some(if sides[0] <= sides[1] {
                Self::Own(one, other)
            } else {
                Self::Own(other, one)
            })
    }

    /// The paper of these sides in points, by name if it has one.
    pub fn of_size(short: f32, long: f32, unit: LengthUnit) -> Option<Self> {
        let near = |one: f32, other: f32| (one - other).abs() <= 3.2;
        let named = NAMED
            .into_iter()
            .find(|(_, size)| near(size.0, short) && near(size.1, long));
        if let Some((name, size)) = named {
            return Some(Self::Named(name, size));
        }
        (SIDES.contains(&short) && SIDES.contains(&long)).then(|| {
            Self::Own(
                Length::from_points(short, unit),
                Length::from_points(long, unit),
            )
        })
    }

    /// The short and the long side, in points.
    pub fn size(self) -> (f32, f32) {
        match self {
            Self::Named(_, size) => size,
            Self::Own(short, long) => (short.points(), long.points()),
        }
    }

    pub fn unit(self) -> LengthUnit {
        match self {
            Self::Named("letter" | "legal", _) => LengthUnit::Inches,
            Self::Named(..) => LengthUnit::Centimeters,
            Self::Own(short, _) => short.unit(),
        }
    }
}

impl Default for Paper {
    fn default() -> Self {
        Self::Named(NAMED[0].0, NAMED[0].1)
    }
}

impl fmt::Display for Paper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(name, _) => f.write_str(name),
            Self::Own(short, long) => write!(f, "{short} x {long}"),
        }
    }
}

/// A side of the page. On paper printed on both sides, left stands for the
/// inside, where the pages are bound, and right for the outside.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Margin {
    Named(&'static str, f32),
    Own(Length),
}

const MARGINS: [Margin; 3] = [
    Margin::Named("normal", 72.),
    Margin::Named("compact", 36.),
    Margin::Named("wide", 108.),
];

impl Margin {
    fn read(text: &str, unit: Option<LengthUnit>) -> Option<Self> {
        let text = text.trim();
        MARGINS
            .into_iter()
            .find(|margin| matches!(margin, Self::Named(name, _) if *name == text))
            .or_else(|| {
                let length = Length::read(text, unit)?;
                Fields::MARGINS
                    .contains(&length.points())
                    .then_some(Self::Own(length))
            })
    }

    fn points(self) -> f32 {
        match self {
            Self::Named(_, points) => points,
            Self::Own(length) => length.points(),
        }
    }
}

/// The margins as they are written: one for every side, and the sides that
/// differ from it, such as `normal, left 4 cm`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margins {
    every: Margin,
    sides: [Option<Length>; 4],
    /// How far from the edge of the paper a header and a footer stand.
    running: [Option<Length>; 2],
}

/// Half an inch, as in Word.
const RUNNING: f32 = 36.;

impl Margins {
    /// A length without a unit is in `unit`, when there is one.
    pub fn read(text: &str, unit: Option<LengthUnit>) -> Option<Self> {
        let mut margins = Self::default();
        for (index, part) in parts(text).enumerate() {
            let part = part.trim();
            let running = ["header", "footer"].iter().zip(&mut margins.running);
            let own = running
                .into_iter()
                .find_map(|(name, place)| Some((part.strip_prefix(name)?, place)));
            if let Some((length, place)) = own {
                let length = Length::read(length, unit)?;
                let is_there = (0.0..=300.).contains(&length.points());
                if !is_there || place.replace(length).is_some() {
                    return None;
                }
                continue;
            }
            let side = Side::ALL
                .into_iter()
                .find_map(|side| Some((side, part.strip_prefix(side.name())?)));
            match side {
                Some((side, length)) => {
                    let Margin::Own(length) = Margin::read(length, unit)? else {
                        return None;
                    };
                    let place = &mut margins.sides[side as usize];
                    if place.replace(length).is_some() {
                        return None;
                    }
                }
                None if index == 0 => margins.every = Margin::read(part, unit)?,
                None => return None,
            }
        }
        Some(margins)
    }

    /// Margins of these lengths in points, as short as they can be written.
    pub fn of_sides(sides: [f32; 4], unit: LengthUnit) -> Self {
        let near = |one: f32, other: f32| (one - other).abs() < 0.5;
        let sides = sides.map(|side| side.clamp(14.2, 198.4));
        // The one that most sides have, and the left one where they all differ.
        let count = |side: f32| sides.iter().filter(|other| near(**other, side)).count();
        let most =
            [sides[2], sides[3], sides[0], sides[1]]
                .into_iter()
                .fold(sides[2], |most, side| {
                    if count(side) > count(most) {
                        side
                    } else {
                        most
                    }
                });
        let every = MARGINS
            .into_iter()
            .find(|margin| near(margin.points(), most))
            .unwrap_or(Margin::Own(Length::from_points(most, unit)));
        Self {
            every,
            sides: sides.map(|side| (!near(side, most)).then(|| Length::from_points(side, unit))),
            running: [None; 2],
        }
    }

    /// The same margins with a header and a footer this far from the edge of the paper.
    pub fn with_running(mut self, places: [f32; 2], unit: LengthUnit) -> Self {
        self.running = places.map(|place| {
            let place = place.clamp(0., 300.);
            ((place - RUNNING).abs() >= 0.5).then(|| Length::from_points(place, unit))
        });
        self
    }

    /// How far from the edge of the paper a header and a footer stand, in points.
    pub fn running(&self) -> [f32; 2] {
        self.running.map(|own| own.map_or(RUNNING, Length::points))
    }

    /// The same margins with another length at one side.
    pub fn with(mut self, side: Side, length: Length) -> Self {
        let same = (length.points() - self.every.points()).abs() < 0.05;
        self.sides[side as usize] = (!same).then_some(length);
        self
    }

    /// What a side says of its own.
    pub fn own(&self, side: Side) -> Option<Length> {
        self.sides[side as usize]
    }

    pub fn points(&self, side: Side) -> f32 {
        self.own(side).map_or(self.every.points(), Length::points)
    }
}

impl Default for Margins {
    fn default() -> Self {
        Self {
            every: MARGINS[0],
            sides: [None; 4],
            running: [None; 2],
        }
    }
}

impl fmt::Display for Margins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.every {
            Margin::Named(name, _) => f.write_str(name)?,
            Margin::Own(length) => write!(f, "{length}")?,
        }
        for side in Side::ALL {
            if let Some(length) = self.own(side) {
                write!(f, ", {} {length}", side.name())?;
            }
        }
        for (name, length) in ["header", "footer"].into_iter().zip(self.running) {
            if let Some(length) = length {
                write!(f, ", {name} {length}")?;
            }
        }
        Ok(())
    }
}

/// What stands between commas. A comma before a digit is a decimal one.
fn parts(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        let comma = text
            .match_indices(',')
            .map(|(at, _)| at)
            .find(|&at| !text[at + 1..].starts_with(|next: char| next.is_ascii_digit()));
        rest = comma.map(|at| &text[at + 1..]);
        Some(&text[..comma.unwrap_or(text.len())])
    })
}

/// A page and the room around its text, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
    /// How far from the edge a header starts and a footer ends.
    pub header: f32,
    pub footer: f32,
    pub columns: Columns,
}

/// How many columns the text of a page has beside one another.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Columns {
    #[default]
    One = 1,
    Two,
    Three,
}

impl Columns {
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Three];
    /// The room between two of them, in points.
    pub const GAP: f32 = 36.;

    pub fn count(self) -> usize {
        self as usize
    }
}

impl From<Columns> for u8 {
    fn from(columns: Columns) -> Self {
        columns as u8
    }
}

impl TryFrom<u8> for Columns {
    type Error = &'static str;

    fn try_from(count: u8) -> Result<Self, Self::Error> {
        let mut all = Self::ALL.into_iter();
        all.find(|columns| *columns as u8 == count)
            .ok_or("a page has one, two or three columns")
    }
}

/// Where the footnotes of a document are printed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NotePlace {
    /// At the foot of the page with their sentence.
    #[default]
    Page,
    /// After the text of the document, as endnotes.
    End,
}

impl Page {
    pub fn column_width(&self) -> f32 {
        let count = self.columns.count() as f32;
        (self.text_width() - (count - 1.) * Columns::GAP) / count
    }

    /// Where a column starts.
    pub fn column_left(&self, column: usize) -> f32 {
        self.left + column as f32 * (self.column_width() + Columns::GAP)
    }

    pub fn text_width(&self) -> f32 {
        self.width - self.left - self.right
    }

    pub fn text_height(&self) -> f32 {
        self.height - self.top - self.bottom
    }

    /// The other side of the sheet, bound at its right.
    pub fn back(self) -> Self {
        Self {
            left: self.right,
            right: self.left,
            ..self
        }
    }
}

/// What a document says of its pages itself. The page setup of the folio says the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OwnPages {
    pub paper: Option<Paper>,
    pub margins: Option<Margins>,
    pub landscape: bool,
    pub columns: Columns,
    pub notes: NotePlace,
}

/// What the pages of a document are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageSetup {
    pub paper: Paper,
    pub margins: Margins,
    pub landscape: bool,
    pub columns: Columns,
}

impl PageSetup {
    /// A page, which always has room for some text.
    pub fn page(&self) -> Page {
        let (short, long) = self.paper.size();
        let (width, height) = if self.landscape {
            (long, short)
        } else {
            (short, long)
        };
        let margins = &self.margins;
        let fit = |one: Side, other: Side, length: f32| {
            let (one, other) = (margins.points(one), margins.points(other));
            let scale = ((length - LEAST_TEXT) / (one + other)).min(1.);
            (one * scale, other * scale)
        };
        let (left, right) = fit(Side::Left, Side::Right, width);
        let (top, bottom) = fit(Side::Top, Side::Bottom, height);
        let [header, footer] = margins.running();
        Page {
            width,
            height,
            top,
            bottom,
            left,
            right,
            header: header.min(height / 3.),
            footer: footer.min(height / 3.),
            columns: self.columns,
        }
    }
}

impl Fields {
    /// The margins a page can have, in points: from 0.5 to 7 cm, however the
    /// length is rounded.
    pub const MARGINS: std::ops::RangeInclusive<f32> = 14. ..=198.6;

    /// The paper, or none when the value is not one.
    pub fn paper(&self) -> Option<Paper> {
        match self.setup("paper") {
            None => Some(Paper::default()),
            Some(text) => Paper::read(text, None),
        }
    }

    /// The margins, or none when the value says none.
    pub fn margins(&self) -> Option<Margins> {
        match self.setup("margins") {
            None => Some(Margins::default()),
            Some(text) => Margins::read(text, None),
        }
    }

    /// The unit people measure this paper with.
    pub fn length_unit(&self) -> LengthUnit {
        self.paper().unwrap_or_default().unit()
    }

    pub fn page_setup(&self, own: OwnPages) -> PageSetup {
        PageSetup {
            paper: own.paper.or(self.paper()).unwrap_or_default(),
            margins: own.margins.or(self.margins()).unwrap_or_default(),
            landscape: own.landscape,
            columns: own.columns,
        }
    }

    /// An upright or a sideways page.
    pub fn page(&self, landscape: bool) -> Page {
        let own = OwnPages {
            landscape,
            ..OwnPages::default()
        };
        self.page_setup(own).page()
    }

    /// Whether the lines of a justified text can end inside a word.
    pub fn hyphenates(&self) -> bool {
        self.setup("hyphenation") != Some("none")
    }

    /// Whether the sheets and the presentations are printed with the documents.
    pub fn prints_everything(&self) -> bool {
        self.setup("print") == Some("everything")
    }

    /// Whether the folio comes out for a screen, and not on paper.
    pub fn is_for_screen(&self) -> bool {
        self.setup("output") == Some("screen")
    }

    /// Whether the document prints on both sides of the paper.
    pub fn two_sided(&self) -> bool {
        !self.is_for_screen() && self.setup("sides") == Some("two")
    }
}

#[cfg(test)]
mod tests {
    use super::{LengthUnit::*, *};

    #[test]
    fn papers_have_a_name_or_two_sides() {
        for (text, unit, expected) in [
            ("a4", None, Some("a4")),
            ("legal", None, Some("legal")),
            ("21 cm x 29.7 cm", None, Some("21 cm x 29.7 cm")),
            ("29,7 × 21 cm", None, Some("21 cm x 29.7 cm")),
            ("5.5 x 8.5 in", Some(Centimeters), Some("5.5 in x 8.5 in")),
            ("14 cm x 20", None, Some("14 cm x 20 cm")),
            ("5.5 x 8.5 in", None, Some("5.5 in x 8.5 in")),
            ("10 X 15", Some(Centimeters), Some("10 cm x 15 cm")),
            ("10 x 15", None, None),
            ("1 cm x 15 cm", None, None),
            ("20 cm x 90 cm", None, None),
            ("A4", None, None),
            ("", None, None),
        ] {
            let read = Paper::read(text, unit).map(|paper| paper.to_string());
            assert_eq!(read.as_deref(), expected, "{text}");
        }
        let of = |short, long| Paper::of_size(short, long, Inches).map(|paper| paper.to_string());
        assert_eq!(of(595.3, 841.9).as_deref(), Some("a4"));
        assert_eq!(of(396., 612.).as_deref(), Some("5.5 in x 8.5 in"));
        assert_eq!(of(10., 612.), None);
    }

    #[test]
    fn margins_name_the_sides_that_differ() {
        for (text, unit, expected) in [
            ("normal", None, Some("normal")),
            ("25 mm", None, Some("2.5 cm")),
            ("2,5", Some(Centimeters), Some("2.5 cm")),
            ("wide, left 4 cm", None, Some("wide, left 4 cm")),
            ("left 4 cm", None, Some("normal, left 4 cm")),
            (
                "2,5 cm, right 1,5 cm,top 3 cm",
                None,
                Some("2.5 cm, top 3 cm, right 1.5 cm"),
            ),
            ("normal, left 4", Some(Inches), None),
            (
                "normal, left 1.5",
                Some(Inches),
                Some("normal, left 1.5 in"),
            ),
            ("left 4 cm, left 3 cm", None, None),
            ("2 cm, 3 cm", None, None),
            ("normal, left wide", None, None),
            ("normal, middle 3 cm", None, None),
            ("9 cm", None, None),
            ("", None, None),
        ] {
            let read = Margins::read(text, unit).map(|margins| margins.to_string());
            assert_eq!(read.as_deref(), expected, "{text}");
        }
        let of = |sides| Margins::of_sides(sides, Centimeters).to_string();
        assert_eq!(of([72.; 4]), "normal");
        assert_eq!(of([72., 72., 113.4, 72.]), "normal, left 4 cm");
        assert_eq!(
            of([36., 36., 56.7, 56.7]),
            "2 cm, top 1.27 cm, bottom 1.27 cm"
        );
        for unit in [Centimeters, Inches] {
            for side in [0., 14., 198.4, 500.] {
                let margins = Margins::of_sides([side, 72., side, 72.], unit);
                assert_eq!(Margins::read(&margins.to_string(), None), Some(margins));
            }
        }
        let four = Length::read("4 cm", None).unwrap();
        let margins = Margins::default().with(Side::Left, four);
        assert_eq!(margins.to_string(), "normal, left 4 cm");
        let inch = Length::read("1 in", None).unwrap();
        assert_eq!(margins.with(Side::Left, inch), Margins::default());
    }

    #[test]
    fn a_page_always_has_room_for_text() {
        let fields = |json: &str| Fields::from_json(json.as_bytes()).unwrap();
        let page = fields(r#"{"paper": "legal", "margins": "normal, left 2 in"}"#).page(true);
        assert_eq!((page.width, page.height), (1008., 612.));
        assert_eq!((page.text_width(), page.text_height()), (792., 468.));
        assert_eq!(page.back().right, 144.);
        let tight = fields(r#"{"paper": "5 cm x 10 cm", "margins": "7 cm"}"#).page(false);
        assert!((tight.text_width() - 72.).abs() < 0.01);
        assert_eq!(tight.left, tight.right);
        // A value that is no paper or margin counts as none.
        assert_eq!(
            fields(r#"{"paper": "b9", "margins": "none"}"#).page(false),
            fields("{}").page(false)
        );
    }
}
