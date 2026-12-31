use super::{Evaluation, Fields, FormulaResult};
use crate::{
    BlockAlignment, Kind, LevelLook, LineLook, Measure, Node, NumberingPattern, NumberingStyle,
    TextColor, TextLook, inline::field_name,
};
use std::{
    collections::HashSet,
    sync::{Mutex, PoisonError},
};

/// The typeface of the printed document, or one with the same widths.
#[derive(Clone, Copy, Default, Eq, PartialEq, Hash)]
pub enum PageFont {
    #[default]
    Arial,
    TimesNewRoman,
    Calibri,
    Cambria,
    CourierNew,
    Garamond,
    Georgia,
    SourceSerif,
    /// The one of the sheets.
    Inter,
    /// One of the computer, by its name.
    Named(&'static str),
}

/// The names of the fonts that documents ask for. There are few of them, and they stay.
static NAMES: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

fn kept(name: &str) -> &'static str {
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let names = names.get_or_insert_default();
    names.get(name).copied().unwrap_or_else(|| {
        let name: &'static str = Box::leak(name.into());
        names.insert(name);
        name
    })
}

impl std::fmt::Debug for PageFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl PageFont {
    pub const ALL: [Self; 9] = [
        Self::Arial,
        Self::TimesNewRoman,
        Self::Calibri,
        Self::Cambria,
        Self::CourierNew,
        Self::Garamond,
        Self::Georgia,
        Self::SourceSerif,
        Self::Inter,
    ];

    /// The one of ours that looks most like it.
    pub fn stand_in(self) -> Self {
        let Self::Named(name) = self else {
            return self;
        };
        let name = name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        let starts = |font: &Self| name.starts_with(&font.name().to_ascii_lowercase());
        if let Some(font) = Self::ALL.into_iter().find(starts) {
            font
        } else if has(&["carlito", "gill", "corbel", "candara"]) {
            Self::Calibri
        } else if has(&["caladea", "constantia"]) {
            Self::Cambria
        } else if has(&["courier", "mono", "consolas", "menlo", "monaco", "code"]) {
            Self::CourierNew
        } else if has(&["garamond", "goudy", "caslon"]) {
            Self::Garamond
        } else if has(&["gelasio"]) {
            Self::Georgia
        } else if has(&["source serif"]) {
            Self::SourceSerif
        } else if !has(&["sans"])
            && has(&[
                "serif",
                "times",
                "roman",
                "book",
                "baskerville",
                "bodoni",
                "century",
                "didot",
                "minion",
                "palatino",
                "cochin",
                "hoefler",
                "charter",
                "sitka",
                "perpetua",
                "rockwell",
                "iowan",
            ])
        {
            Self::TimesNewRoman
        } else {
            Self::Arial
        }
    }

    /// The value of the `font` field, and the name other apps know it by.
    pub const fn name(self) -> &'static str {
        match self {
            Self::TimesNewRoman => "Times New Roman",
            Self::Arial => "Arial",
            Self::Calibri => "Calibri",
            Self::Cambria => "Cambria",
            Self::CourierNew => "Courier New",
            Self::Garamond => "Garamond",
            Self::Georgia => "Georgia",
            Self::SourceSerif => "Source Serif 4",
            Self::Inter => "Inter",
            Self::Named(name) => name,
        }
    }

    /// Any name can be that of a font of the computer.
    pub fn from_name(name: &str) -> Option<Self> {
        let is_name = (1..=64).contains(&name.chars().count())
            && name.trim() == name
            && !name.contains(|c: char| c.is_control() || matches!(c, '"' | '\\' | '{' | '}'));
        let known = Self::ALL.into_iter().find(|font| font.name() == name);
        known.or_else(|| is_name.then(|| Self::Named(kept(name))))
    }

    /// The bundled font that stands for it, which is free and just as wide.
    pub fn family(self) -> &'static str {
        match self.stand_in() {
            Self::TimesNewRoman => "Liberation Serif",
            Self::Arial => "Liberation Sans",
            Self::Calibri => "Carlito",
            Self::Cambria => "Caladea",
            Self::CourierNew => "Liberation Mono",
            Self::Garamond => "EB Garamond",
            Self::Georgia => "Gelasio",
            Self::SourceSerif => "Source Serif 4",
            Self::Inter => "Inter",
            Self::Named(name) => name,
        }
    }
}

/// How the printed document looks, from the folio's page setup fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HouseStyle {
    pub font: PageFont,
    /// Body text size in points. Other sizes keep their proportion to it.
    pub size: f32,
    /// Of the text that has no other one. A link and a quote keep their own.
    pub color: TextColor,
    /// A multiple of single line spacing.
    pub line_spacing: f32,
    /// The font and colour of headings, where they differ from the text.
    pub headings: TextLook,
    /// The room under every line, also an empty one, in points.
    pub paragraph_spacing: f32,
    /// The room under an item that another one follows, where it is not that of the text.
    pub list_spacing: Option<f32>,
    /// How the headings of each level differ from the others.
    pub heading_levels: [LevelLook; 6],
    /// The same for the items of lists.
    pub item_levels: [LevelLook; 6],
    /// How the other lines look.
    pub paragraphs: LevelLook,
}

impl HouseStyle {
    /// The sizes the body text can have, in points.
    pub const SIZES: std::ops::RangeInclusive<f32> = 6. ..=72.;

    pub const LINE_SPACINGS: std::ops::RangeInclusive<f32> = 0.5..=5.;

    /// The room there can be under a line of text, in points.
    pub const PARAGRAPH_SPACINGS: std::ops::RangeInclusive<f32> = 0. ..=72.;

    /// The sizes of headings by level, beside text of 12 points.
    pub const HEADINGS: [f32; 6] = [18., 16., 14., 13., 12., 12.];

    /// How far a level of a list stands from the one above, in points.
    pub const INDENT: f32 = 24.;
    /// How high a line is, beside the size of its text.
    pub const LINE_HEIGHT: f32 = 1.25;

    /// What the document says of lines of a kind. The level of an item is how many it stands in.
    pub fn level(&self, kind: Kind, level: usize) -> LevelLook {
        match kind {
            Kind::Heading(level) => {
                let own = self.heading_levels[usize::from(level - 1)];
                LevelLook {
                    text: self.headings.with(own.text),
                    ..own
                }
            }
            Kind::Bullet | Kind::Clause => self.item_levels[level.min(5)],
            Kind::Paragraph => self.paragraphs,
            _ => LevelLook::default(),
        }
    }

    /// The size of a line in points, unless the line gives its own.
    pub fn line_size(&self, kind: Kind) -> f32 {
        match kind {
            Kind::Heading(level) => {
                let own = self.heading_levels[usize::from(level - 1)].text.size;
                own.map_or(
                    Self::HEADINGS[usize::from(level - 1)] * self.size / 12.,
                    |size| size.points(),
                )
            }
            _ => self.size,
        }
    }

    /// The look of a line, before what its pieces say.
    pub fn look(&self, line: Node<'_>, level: usize) -> TextLook {
        self.level(line.kind(), level).text.with(line.look())
    }

    /// The box of a line and the room around it.
    pub fn line_look(&self, line: Node<'_>, level: usize) -> LineLook {
        self.level(line.kind(), level).line.with(line.line_look())
    }

    pub fn alignment(&self, line: Node<'_>, level: usize) -> Option<BlockAlignment> {
        match line.has_alignment() {
            true => line.alignment(),
            false => self.level(line.kind(), level).alignment,
        }
    }

    /// Whether a line is bold where nothing in it says so.
    pub fn is_bold(&self, line: Node<'_>, level: usize) -> bool {
        let own = self.look(line, level).bold;
        own.unwrap_or(matches!(line.kind(), Kind::Heading(_)))
    }

    /// How far from the left a line starts and from the right it ends, and how much further its
    /// first printed line starts, in points.
    pub fn stand(&self, line: Node<'_>, level: usize) -> [f32; 3] {
        self.stand_with(line.kind(), level, self.line_look(line, level))
    }

    /// The same for a line of this kind with this look.
    pub(crate) fn stand_with(&self, kind: Kind, level: usize, look: LineLook) -> [f32; 3] {
        let is_item = matches!(kind, Kind::Bullet | Kind::Clause);
        // A line of its own in an item stands under the words of the item.
        let above = level
            .checked_sub(1)
            .filter(|_| !is_item)
            .and_then(|above| self.item_levels[above.min(5)].line.indent)
            .map(|[left, _]| [left, Measure::ZERO]);
        let [left, right] = match look.indent.or(above) {
            Some(indent) => indent.map(Measure::points),
            None => [level as f32 * Self::INDENT, 0.],
        };
        [left, right, look.first_line.map_or(0., Measure::points)]
    }

    /// The room under a line, in points. An item has the one of lists before another item or a
    /// line of its own.
    pub fn below(&self, line: Node<'_>, level: usize, is_before_item: bool) -> f32 {
        let is_item = matches!(line.kind(), Kind::Bullet | Kind::Clause) && is_before_item;
        let usual = self.list_spacing.filter(|_| is_item);
        let own = self.line_look(line, level).below.map(Measure::value);
        own.or(usual).unwrap_or(self.paragraph_spacing)
    }

    /// The size of headers and footers in points. They stand in the margin,
    /// which does not grow with the text.
    pub fn running_size(&self) -> f32 {
        (self.size * 0.75).min(18.)
    }
}

impl Default for HouseStyle {
    fn default() -> Self {
        Self {
            font: PageFont::default(),
            size: 12.,
            color: TextColor::Black,
            line_spacing: 1.,
            headings: TextLook::default(),
            paragraph_spacing: 0.,
            list_spacing: None,
            heading_levels: Default::default(),
            item_levels: Default::default(),
            paragraphs: LevelLook::default(),
        }
    }
}

/// What the numbers beside the printed lines count.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineCount {
    /// The lines of the document, which keep their numbers however it prints.
    Written,
    /// The printed lines of each page.
    Page,
    /// The printed lines from the first page to the last.
    Document,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineNumbers {
    pub count: LineCount,
    /// In points.
    pub size: f32,
    /// Black instead of grey.
    pub black: bool,
    /// Every how many lines a number shows.
    pub every: usize,
}

/// One piece of a header or footer, with its field values filled in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RunningText {
    Text(String),
    Page,
    Pages,
}

/// A header or footer: what stands at the left, in the centre and at the right.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RunningLine {
    pub parts: [Vec<RunningText>; 3],
}

impl RunningLine {
    /// The same line on the back of a sheet, where outside is left.
    pub fn mirrored(mut self) -> Self {
        self.parts.swap(0, 2);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.parts.iter().all(Vec::is_empty)
    }
}

impl Fields {
    pub fn house_style(&self) -> HouseStyle {
        let default = HouseStyle::default();
        HouseStyle {
            font: self
                .value("font")
                .and_then(PageFont::from_name)
                .unwrap_or_default(),
            size: self
                .points("font_size", HouseStyle::SIZES)
                .unwrap_or(default.size),
            color: self
                .value("font_color")
                .and_then(TextColor::read)
                .unwrap_or(default.color),
            line_spacing: self
                .value("line_spacing")
                .and_then(|times| Measure::read(times.trim(), &HouseStyle::LINE_SPACINGS))
                .map_or(default.line_spacing, Measure::value),
            paragraph_spacing: self
                .number("paragraph_spacing", HouseStyle::PARAGRAPH_SPACINGS)
                .unwrap_or_default(),
            headings: TextLook {
                color: self.value("heading_color").and_then(TextColor::read),
                font: self.value("heading_font").and_then(PageFont::from_name),
                ..TextLook::default()
            },
            list_spacing: self.points("list_spacing", HouseStyle::PARAGRAPH_SPACINGS),
            heading_levels: self.levels("heading"),
            item_levels: self.levels("item"),
            paragraphs: self
                .value("paragraph")
                .map(LevelLook::read)
                .unwrap_or_default(),
        }
    }

    fn levels(&self, of: &str) -> [LevelLook; 6] {
        std::array::from_fn(|level| {
            let words = self.value(&format!("{of}_{}", level + 1));
            words.map(LevelLook::read).unwrap_or_default()
        })
    }

    /// The numbers beside the printed lines. None by default.
    pub fn line_numbers(&self) -> Option<LineNumbers> {
        Some(LineNumbers {
            count: match self.value("line_numbers")? {
                "written" => LineCount::Written,
                "page" => LineCount::Page,
                "document" => LineCount::Document,
                _ => return None,
            },
            size: self.points("line_number_size", 5. ..=12.).unwrap_or(8.),
            black: self.value("line_number_ink") == Some("black"),
            every: self.number("line_number_step", 1..=100).unwrap_or(1),
        })
    }

    fn points(&self, name: &str, range: std::ops::RangeInclusive<f32>) -> Option<f32> {
        Measure::read_points(self.value(name)?.trim(), &range).map(Measure::value)
    }

    fn number<T: std::str::FromStr + PartialOrd>(
        &self,
        name: &str,
        range: std::ops::RangeInclusive<T>,
    ) -> Option<T> {
        let value = self.value(name)?.trim().parse().ok()?;
        range.contains(&value).then_some(value)
    }

    pub fn numbering_style(&self) -> NumberingStyle {
        use NumberingPattern::*;
        match self.value("numbering") {
            Some("decimal") => NumberingStyle::new(Decimal, vec![DottedDecimal]),
            _ => NumberingStyle::default(),
        }
    }

    /// The text at the top of the pages whose document says none. None by default.
    pub fn header(&self) -> RunningLine {
        self.running(self.setup("header").unwrap_or_default())
    }

    /// The text at the foot of the pages whose document says none. The page number by default.
    pub fn footer(&self) -> RunningLine {
        match self.setup("footer") {
            Some("none") => RunningLine::default(),
            text => self.running(text.unwrap_or("{{page}}")),
        }
    }

    /// What the header or the footer field says, as a line of text to go on from. `width` is
    /// that of the text on the page, in points.
    pub fn running_source(&self, name: &str, width: f32) -> String {
        let usual = if name == "footer" { "{{page}}" } else { "" };
        let said = self.setup(name).unwrap_or(usual);
        if matches!(said, "" | "none") {
            return String::new();
        }
        let parts: Vec<String> = said
            .splitn(3, '|')
            .map(|part| {
                let written = pieces(part.trim()).map(|piece| match piece {
                    Piece::Text(text) => crate::commands::literal(text),
                    Piece::Field(name) => format!("{{{{{name}}}}}"),
                });
                written.collect()
            })
            .collect();
        let cm = |points: f32| (points / 72. * 25.4).round() / 10.;
        let words = match parts.len() {
            1 => "{align=center}".to_owned(),
            2 => format!("{{tabs=\"{} right\"}}", cm(width)),
            _ => format!(
                "{{tabs=\"{} center, {} right\"}}",
                cm(width / 2.),
                cm(width)
            ),
        };
        format!("{} {words}", parts.join("\t"))
    }

    /// Large pale text across every page, such as DRAFT.
    pub fn watermark(&self) -> Option<&str> {
        self.setup("watermark")
    }

    /// The field names a header or footer uses, apart from the page numbers.
    pub fn running_fields(&self) -> impl Iterator<Item = &str> {
        ["header", "footer"]
            .into_iter()
            .filter_map(|name| self.setup(name))
            .flat_map(pieces)
            .filter_map(|piece| match piece {
                Piece::Field(name) if !matches!(name, "page" | "pages") => Some(name),
                _ => None,
            })
    }

    pub(super) fn setup(&self, name: &str) -> Option<&str> {
        self.value(name)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// `text` is centred, `left | right` stands at the sides, and
    /// `left | centre | right` fills all three places.
    fn running(&self, text: &str) -> RunningLine {
        let mut evaluation = Evaluation::new(self);
        let mut line = RunningLine::default();
        let texts: Vec<_> = text.splitn(3, '|').map(str::trim).collect();
        let places: &[usize] = match texts.len() {
            1 => &[1],
            2 => &[0, 2],
            _ => &[0, 1, 2],
        };
        for (text, &place) in texts.iter().zip(places) {
            let part = &mut line.parts[place];
            for piece in pieces(text) {
                let text = match piece {
                    Piece::Text(text) => text.to_owned(),
                    Piece::Field("page") => {
                        part.push(RunningText::Page);
                        continue;
                    }
                    Piece::Field("pages") => {
                        part.push(RunningText::Pages);
                        continue;
                    }
                    Piece::Field(name) => match evaluation.field(name) {
                        FormulaResult::Filled(text) => text,
                        FormulaResult::Unfilled => format!("[{name}]"),
                        FormulaResult::Error(_) => FormulaResult::error_label(),
                    },
                };
                if let Some(RunningText::Text(last)) = part.last_mut() {
                    last.push_str(&text);
                } else {
                    part.push(RunningText::Text(text));
                }
            }
        }
        line
    }
}

enum Piece<'a> {
    Text(&'a str),
    Field(&'a str),
}

fn pieces(text: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let field = |at: usize| {
            let body = rest.get(at..)?.strip_prefix("{{")?;
            let name = &body[..body.find("}}")?];
            field_name(name).then_some(name)
        };
        if let Some(name) = field(0) {
            rest = &rest[name.len() + 4..];
            return Some(Piece::Field(name));
        }
        let end = rest
            .match_indices("{{")
            .map(|(at, _)| at)
            .find(|&at| field(at).is_some())
            .unwrap_or(rest.len());
        let (text, after) = rest.split_at(end);
        rest = after;
        Some(Piece::Text(text))
    })
}

#[cfg(test)]
mod tests {
    use super::{RunningText::*, *};

    fn fields(json: &str) -> Fields {
        Fields::from_json(json.as_bytes()).unwrap()
    }

    #[test]
    fn line_numbers_are_off_until_asked_for_and_ignore_bad_values() {
        assert_eq!(fields("{}").line_numbers(), None);
        assert_eq!(fields(r#"{"line_numbers": "yes"}"#).line_numbers(), None);
        assert_eq!(
            fields(r#"{"line_numbers": "written"}"#).line_numbers(),
            Some(LineNumbers {
                count: LineCount::Written,
                size: 8.,
                black: false,
                every: 1
            })
        );
        let chosen = r#"{"line_numbers": "page", "line_number_size": "6.5", "line_number_ink": "black", "line_number_step": "5"}"#;
        assert_eq!(
            fields(chosen).line_numbers(),
            Some(LineNumbers {
                count: LineCount::Page,
                size: 6.5,
                black: true,
                every: 5
            })
        );
        let bad =
            r#"{"line_numbers": "document", "line_number_size": "40", "line_number_step": "0"}"#;
        let bad = fields(bad).line_numbers().unwrap();
        assert_eq!((bad.size, bad.every), (8., 1));
    }

    fn text(text: &str) -> RunningText {
        Text(text.into())
    }

    #[test]
    fn running_text_has_three_places_and_fills_fields() {
        let fields = fields(
            r#"{"ref": "AB/12", "header": "{{ref}} | {{client}}",
                "footer": "Draft {{ref}} {{bad | {{page}} of {{pages}} | "}"#,
        );
        assert_eq!(
            fields.header().parts,
            [vec![text("AB/12")], vec![], vec![text("[client]")]]
        );
        assert_eq!(
            fields.footer().parts,
            [
                vec![text("Draft AB/12 {{bad")],
                vec![Page, text(" of "), Pages],
                vec![]
            ]
        );
        assert_eq!(
            fields.running_fields().collect::<Vec<_>>(),
            ["ref", "client", "ref"]
        );
    }

    #[test]
    fn a_running_field_becomes_a_line_of_text() {
        let line = |json: &str| fields(json).running_source("footer", 453.6);
        assert_eq!(line("{}"), "{{page}} {align=center}");
        assert_eq!(line(r#"{"footer": "none"}"#), "");
        assert_eq!(
            line(r#"{"footer": "A*B | {{page}}"}"#),
            "A\\*B\t{{page}} {tabs=\"16 right\"}"
        );
        assert_eq!(
            line(r#"{"footer": "A | B | C"}"#),
            "A\tB\tC {tabs=\"8 center, 16 right\"}"
        );
    }

    #[test]
    fn page_numbers_are_the_default_and_none_removes_them() {
        let empty = fields("{}");
        assert!(empty.header().is_empty());
        assert_eq!(empty.footer().parts[1], [Page]);
        assert_eq!(empty.watermark(), None);
        assert_eq!(empty.house_style(), HouseStyle::default());
        assert!(fields(r#"{"footer": "none"}"#).footer().is_empty());
        assert_eq!(fields(r#"{"footer": " "}"#).footer().parts[1], [Page]);
    }

    #[test]
    fn style_fields_fall_back_when_they_are_not_usable() {
        let style = fields(
            r#"{"font": "Arial", "font_size": "10.5", "font_color": "blue", "line_spacing": "1.5"}"#,
        );
        assert_eq!(
            style.house_style(),
            HouseStyle {
                font: PageFont::Arial,
                size: 10.5,
                color: TextColor::Blue,
                line_spacing: 1.5,
                ..HouseStyle::default()
            }
        );
        for bad in ["0", "NaN", "inf", "-1", "900", "big", "6.125"] {
            let style = fields(&format!(
                r#"{{"font": " ", "font_size": "{bad}", "font_color": "{bad}", "line_spacing": "{bad}"}}"#
            ));
            assert_eq!(style.house_style(), HouseStyle::default(), "{bad}");
        }
    }

    #[test]
    fn decimal_numbering_joins_every_level() {
        let source = "#. One\n   #. Two\n      #. Three\n";
        let document = crate::parse(source);
        let shown = |json| {
            document
                .clause_numbers(&fields(json).numbering_style())
                .into_iter()
                .map(|number| number.display.into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(shown("{}"), ["1.", "1.1", "(a)"]);
        assert_eq!(shown(r#"{"numbering": "decimal"}"#), ["1.", "1.1", "1.1.1"]);
    }
}
