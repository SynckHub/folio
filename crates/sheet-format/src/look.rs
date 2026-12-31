//! How cells look and behave: `{bold color=#1f4e79 format="£#,##0.00"}`.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use folio_format::{CellLine, Currency, DateOrder, LineStyle, TextColor};

use crate::{
    area::{Area, Cells, MAX_COLUMNS, MAX_ROWS},
    marks::Emphasis,
    section::check_name,
    value::{DATE_FORMAT, TIME_FORMAT},
};

/// The order is the one they are written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Attribute {
    /// What it holds, `number` or `money EUR`, which is written `number` and `money=EUR`.
    Type,
    /// The column that names each record of its table.
    Key,
    /// The table whose records this column names.
    In,
    Total,

    Bold,
    Italic,
    Underline,
    Strike,
    Font,
    Size,
    Color,
    Fill,
    Scale,
    Align,
    Vertical,
    Turn,
    Indent,
    Wrap,
    Border,
    Top,
    Right,
    Bottom,
    Left,
    Format,
    Choice,
    Link,
    Language,
    Lock,
    Merge,
    Width,
    Height,
    Level,
    Folded,
    Hidden,

    // Of a section or a line
    /// What is behind the names of the columns of a table.
    Head,
    /// And behind every second record.
    Bands,
    Rows,
    Columns,
    Freeze,
    Lines,
    Start,
    Across,
    Down,
    Fit,
    Paper,
    Break,
    /// Whether the letters of the columns and the numbers of the rows are on paper.
    Letters,
}

use Attribute::*;

const NAMES: &[(Attribute, &str)] = &[
    (Type, "type"),
    (Key, "key"),
    (In, "in"),
    (Total, "total"),
    (Bold, "bold"),
    (Italic, "italic"),
    (Underline, "underline"),
    (Strike, "strike"),
    (Font, "font"),
    (Size, "size"),
    (Color, "color"),
    (Fill, "fill"),
    (Scale, "scale"),
    (Align, "align"),
    (Vertical, "vertical"),
    (Turn, "turn"),
    (Indent, "indent"),
    (Wrap, "wrap"),
    (Border, "border"),
    (Top, "top"),
    (Right, "right"),
    (Bottom, "bottom"),
    (Left, "left"),
    (Format, "format"),
    (Choice, "choice"),
    (Link, "link"),
    (Language, "language"),
    (Lock, "lock"),
    (Merge, "merge"),
    (Width, "width"),
    (Height, "height"),
    (Level, "level"),
    (Folded, "folded"),
    (Hidden, "hidden"),
    (Head, "head"),
    (Bands, "bands"),
    (Rows, "rows"),
    (Columns, "columns"),
    (Freeze, "freeze"),
    (Lines, "lines"),
    (Start, "start"),
    (Across, "across"),
    (Down, "down"),
    (Fit, "fit"),
    (Paper, "paper"),
    (Break, "break"),
    (Letters, "letters"),
];

/// What a cell, a row or a column can have.
const OF_CELLS: &[Attribute] = &[
    Type, Bold, Italic, Underline, Strike, Font, Size, Color, Fill, Align, Vertical, Turn, Indent,
    Wrap, Border, Top, Right, Bottom, Left, Format, Choice, Link, Language, Lock, Merge,
];

/// What a look with a condition can say: nothing that changes the size of a
/// cell, or what is in it.
const WITH_CONDITION: &[Attribute] = &[
    Bold, Italic, Underline, Strike, Color, Fill, Border, Top, Right, Bottom, Left, Format, Hidden,
];

impl Attribute {
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(a, _)| *a == self)
            .expect("every one is named")
            .1
    }

    pub fn named(name: &str) -> Option<Self> {
        NAMES.iter().find(|(_, n)| *n == name).map(|(a, _)| *a)
    }

    /// It is written without a value when it holds.
    fn is_flag(self) -> bool {
        matches!(
            self,
            Key | Bold
                | Italic
                | Underline
                | Strike
                | Wrap
                | Lock
                | Merge
                | Folded
                | Hidden
                | Letters
                | Lines
        )
    }

    /// What a cell has when nothing is said. `None` for what a cell lacks.
    pub fn default(self) -> &'static str {
        match self {
            Lines => "yes",
            attribute if attribute.is_flag() => "no",
            Indent | Level => "0",
            Type => TEXT,
            // Without one in particular, since `none` is a text that nobody checks.
            Language => "folio",
            _ => "none",
        }
    }

    /// The value that is written, or that it has alone. `None` if it cannot be.
    fn read(self, value: Option<String>) -> Option<String> {
        match value {
            Some(value) => self.normal(&value).ok(),
            None => self.is_flag().then(|| "yes".into()),
        }
    }

    /// Whether it can have this value.
    pub fn takes(self, value: &str) -> bool {
        self.normal(value).is_ok()
    }

    /// The value in its one spelling.
    fn normal(self, value: &str) -> Result<String, String> {
        let wrong = |expected: &str| {
            Err(format!(
                "`{}` cannot be `{value}`: write {expected}",
                self.name()
            ))
        };
        if self.is_flag() {
            return match value {
                "yes" | "true" => Ok("yes".into()),
                "no" | "false" | "none" => Ok("no".into()),
                _ => wrong("it alone, or `no`"),
            };
        }
        let positive = |most: f64| {
            value
                .parse::<f64>()
                .ok()
                .filter(|n| *n > 0.0 && *n <= most)
                .map(|n| n.to_string())
        };
        let one_of = |values: &[&str]| values.contains(&value).then(|| value.to_string());
        match self {
            _ if value == self.default() => Ok(value.into()),
            Type => match value.split_once(' ') {
                Some(("money", code)) if Currency::new(code).is_some() => Ok(value.into()),
                None if PLAIN_TYPES.contains(&value) => Ok(value.into()),
                _ if value == BOX => Ok(value.into()),
                _ => wrong("a type"),
            },
            Color | Fill | Head | Bands => match color(value) {
                Some(color) => Ok(color),
                None => wrong("a colour such as `#1f4e79` or `red`, or `none`"),
            },
            Border | Top | Right | Bottom | Left => {
                // Excel has only these six.
                let line = CellLine::read(value).flatten();
                match line.filter(|line| LineStyle::ALL.contains(&line.style)) {
                    Some(line) => {
                        let rgb = line.color.map(TextColor::rgb).filter(|rgb| *rgb != [0; 3]);
                        let color = rgb.map(TextColor::Rgb);
                        Ok(CellLine::write(Some(CellLine { color, ..line })))
                    }
                    None => wrong(
                        "`thin`, `medium`, `thick`, `double`, `dotted` or `dashed`, and a colour if it is not black",
                    ),
                }
            }
            Size => match value.parse::<u32>() {
                Ok(size) if (1..=409).contains(&size) => Ok(size.to_string()),
                _ => wrong("a size in points, a whole number"),
            },
            Width | Height => positive(4000.0).map_or_else(|| wrong("a size in pixels"), Ok),
            Indent | Level | Rows | Columns => match value.parse::<u32>() {
                Ok(number) => Ok(number.to_string()),
                Err(_) => wrong("a whole number"),
            },
            Align => one_of(&["left", "center", "right", "justify", "fill", "across"]).map_or_else(
                || wrong("`left`, `center`, `right`, `justify`, `fill` or `across`"),
                Ok,
            ),
            Vertical => one_of(&["top", "middle", "bottom"])
                .map_or_else(|| wrong("`top`, `middle` or `bottom`"), Ok),
            Turn => match value.parse::<i32>() {
                Ok(degrees) if degrees != 0 && (-90..=90).contains(&degrees) => {
                    Ok(degrees.to_string())
                }
                _ => wrong("whole degrees from `-90`, which reads upwards, to `90`"),
            },
            Fit => one_of(&["width", "page"]).map_or_else(|| wrong("`width` or `page`"), Ok),
            Paper => one_of(&["portrait", "landscape"])
                .map_or_else(|| wrong("`portrait` or `landscape`"), Ok),
            Break => crate::paper::breaks(value).map_or_else(
                || wrong("the rows and columns that start a page, such as `13 25 F`"),
                Ok,
            ),
            Total => one_of(&["sum", "average", "count", "min", "max"])
                .map_or_else(|| wrong("`sum`, `average`, `count`, `min` or `max`"), Ok),
            Freeze => match Area::parse(value) {
                Some(Area::Cells(cells)) if cells.is_single() => Ok(cells.to_string()),
                _ => wrong("a cell, such as `B2`"),
            },
            Across | Down => {
                let (section, own) = match value.rsplit_once('!') {
                    Some((section, own)) => (section, own),
                    None => ("", value),
                };
                let own = match Area::parse(own) {
                    Some(Area::Cells(cells)) if cells.is_single() => Some(cells.to_string()),
                    _ => is_value_name(own).then(|| own.into()),
                };
                match own {
                    Some(own) if section.is_empty() && !value.contains('!') => Ok(own),
                    Some(own) if !section.is_empty() => Ok(format!("{section}!{own}")),
                    _ => wrong("a cell, such as `B2` or `Terms!B2`, or its name"),
                }
            }
            Start => match value.parse::<f64>() {
                Ok(number) if number.is_finite() => Ok(number.to_string()),
                _ => wrong("a number"),
            },
            Scale => crate::Scale::parse(value).map_or_else(
                || {
                    wrong(
                        "two or three colours, from the lowest to the highest value, such as `#f8696b #ffeb84 #63be7b`, or a bar, such as `bar #5b9bd5`, or signs: `arrows`, `lights`, `marks`, `triangles` or `flags`, each with a number or a percentage after it if it needs one",
                    )
                },
                |scale| Ok(scale.write()),
            ),
            Language => folio_format::Language::read(value).map_or_else(
                || wrong("a language such as `es` or `es-ES`, `none` or `folio`"),
                |language| Ok(language.to_string()),
            ),
            In => check_name(value).map(|()| value.into()),
            Link => link(value).map_or_else(
                || {
                    wrong(
                        "an address that starts with `https://`, `http://` or `mailto:`, or `#` and the name of a section",
                    )
                },
                Ok,
            ),
            _ if value.is_empty() => wrong("something"),
            _ => Ok(value.into()),
        }
    }
}

/// An address that a cell can lead to, or `#` and the name of a section.
fn link(text: &str) -> Option<String> {
    if let Some(section) = text.strip_prefix('#') {
        return check_name(section).is_ok().then(|| text.into());
    }
    is_address(text).then(|| text.into())
}

/// Whether a text is an address that can be opened, and nothing else.
pub fn is_address(text: &str) -> bool {
    let after = ["https://", "http://", "mailto:"].iter().find_map(|start| {
        let there = text.get(..start.len())?;
        there
            .eq_ignore_ascii_case(start)
            .then(|| &text[start.len()..])
    });
    after.is_some_and(|after| {
        after.starts_with(|c: char| c.is_alphanumeric() || c == '[')
            && !after.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\"".contains(c))
    })
}

/// Whether a cell or a value can have this name.
pub(crate) fn is_value_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && !matches!(Area::parse(name), Some(Area::Cells(_)))
}

/// The names are those of a document, and the accent is its one.
pub(crate) fn color(value: &str) -> Option<String> {
    Some(TextColor::Rgb(TextColor::read(value)?.rgb()).to_string())
}

/// What a line can say of words. The other marks only stand around them.
const OF_WORDS: [(Attribute, Emphasis); 4] = [
    (Attribute::Bold, Emphasis::BOLD),
    (Attribute::Italic, Emphasis::ITALIC),
    (Attribute::Underline, Emphasis::UNDERLINE),
    (Attribute::Strike, Emphasis::STRIKE),
];

/// The marks that no line says: they are only around words.
pub const ONLY_MARKS: Emphasis = Emphasis::from_bits(
    Emphasis::HIGHLIGHT.bits() | Emphasis::SCRIPTS.bits() | Emphasis::CODE.bits(),
);

impl Attribute {
    /// The marks that say the same.
    pub fn emphasis(self) -> Emphasis {
        let one = OF_WORDS.iter().find(|(attribute, _)| *attribute == self);
        one.map_or(Emphasis::NONE, |(_, emphasis)| *emphasis)
    }

    /// Those that say the same as these marks, for the marks that have one.
    pub fn of_words(marks: Emphasis) -> impl Iterator<Item = Self> {
        let on = OF_WORDS.into_iter().filter(move |(_, one)| marks.has(*one));
        on.map(|(attribute, _)| attribute)
    }
}

/// What a column holds that says no other type.
const TEXT: &str = "text";
/// A yes or no that shows as a box to tick.
const BOX: &str = "yesno box";
const PLAIN_TYPES: [&str; 7] = [TEXT, "number", "percent", "date", "time", "yesno", "file"];

/// The type that a word of a look says, `yesno=box`. Nothing for a word that is not one, and
/// an error for one that says it wrong.
fn type_of(name: &str, value: Option<&str>) -> Option<Result<String, String>> {
    let wrong = |expected: &str| {
        let value = value.unwrap_or_default();
        Some(Err(format!(
            "`{name}` cannot be `{value}`: write {expected}"
        )))
    };
    if name == "money" {
        let Some(value) = value else {
            return Some(Err(
                "`money` does nothing without its currency: write it as `money=EUR`".into(),
            ));
        };
        let code = value.to_ascii_uppercase();
        return match Currency::new(&code) {
            Some(_) => Some(Ok(format!("money {code}"))),
            None => wrong("the code of a currency, such as `money=EUR`"),
        };
    }
    if !PLAIN_TYPES.contains(&name) {
        return None;
    }
    match value {
        None | Some("yes" | "true") => Some(Ok(name.into())),
        Some("no" | "false") => Some(Ok(TEXT.into())),
        Some("box") if name == "yesno" => Some(Ok(BOX.into())),
        Some(_) if name == "yesno" => wrong("it alone, or `box`"),
        Some(_) => wrong("it alone"),
    }
}

/// What a cell or a column holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Anything in a cell of a grid. The paths of files are text too.
    Text,
    Number,
    Money(Currency),
    Percent,
    Date,
    Time,
    YesNo,
}

impl Kind {
    /// As [`Attribute::Type`] has it.
    pub fn name(self) -> String {
        match self {
            Self::Text => TEXT.into(),
            Self::Number => "number".into(),
            Self::Money(currency) => format!("money {}", currency.code()),
            Self::Percent => "percent".into(),
            Self::Date => "date".into(),
            Self::Time => "time".into(),
            Self::YesNo => "yesno".into(),
        }
    }

    /// The same as it is written in a look.
    pub fn word(self) -> String {
        self.name().replace(' ', "=")
    }

    /// Whether its values are numbers, dates or times.
    pub fn is_number(self) -> bool {
        !matches!(self, Self::Text | Self::YesNo)
    }

    /// Whether its values are days or hours.
    pub fn is_date(self) -> bool {
        matches!(self, Self::Date | Self::Time)
    }

    /// The number format that it has when nothing gives it another one.
    pub fn format(self, is_sign_first: bool, order: Option<DateOrder>) -> Option<String> {
        Some(match self {
            Self::Text | Self::Number | Self::YesNo => return None,
            Self::Money(currency) => money_format(currency, currency.digits(), is_sign_first),
            Self::Percent => "0.00%".into(),
            Self::Date => order.map_or(DATE_FORMAT, DateOrder::format).into(),
            Self::Time => TIME_FORMAT.into(),
        })
    }

    /// Whether a number that is written in this way is not one of these: dollars where the
    /// amounts are in euros, or an hour where there are days.
    pub fn is_other(self, spelled: &str) -> bool {
        match (self, Self::of_format(spelled)) {
            (Self::Money(own), Self::Money(other)) => own != other,
            (Self::Text | Self::YesNo, _) | (_, Self::Text) => false,
            (own, other) => own.is_date() != other.is_date() || own.is_date() && own != other,
        }
    }

    /// Whether a format only writes what its values have without one.
    pub fn has_format(self, format: &str) -> bool {
        // `[$£]#,##0` and `"£"#,##0;-"£"#,##0` are `£#,##0`.
        let plain = |format: &str| {
            let format = format.replace("[$", "").replace([']', '"', '\\'], "");
            match format.split_once(';') {
                Some((first, below)) if below.strip_prefix('-') == Some(first) => first.into(),
                _ => format,
            }
        };
        let own = self.format(true, None);
        own.is_some_and(|own| plain(&own) == plain(format))
    }

    /// The one whose values look as this format writes them.
    pub fn of_format(format: &str) -> Self {
        // `[$-409]` and `[Red]` say nothing about money, and `[$EUR ]` does.
        let mut words = String::new();
        for (index, part) in format.split('[').enumerate() {
            let (inner, rest) = match index {
                0 => ("", part),
                _ => part.split_once(']').unwrap_or((part, "")),
            };
            let sign = inner.strip_prefix('$').unwrap_or_default();
            words += sign.split('-').next().unwrap_or_default();
            words.push(' ');
            words += rest;
        }
        let codes = words.split(|c: char| !c.is_ascii_uppercase());
        let mut codes = codes.filter(|code| code.len() == 3);
        let currency = Currency::shown_in(&words).or_else(|| codes.find_map(Currency::new));
        match currency {
            _ if format == "@" || format.eq_ignore_ascii_case("general") => Self::Text,
            _ if crate::value::is_time_format(format) => Self::Time,
            _ if crate::is_date_format(format) => Self::Date,
            _ if format.contains('%') => Self::Percent,
            Some(currency) => Self::Money(currency),
            None => Self::Number,
        }
    }

    /// What its values can be, for an agent that gave another one.
    pub fn takes(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number | Self::Money(_) => "a number alone, such as 4000 or 12.5",
            Self::Percent => "a percentage, such as 7.5%",
            Self::Date => "a date, such as 2026-12-31",
            Self::Time => "a time, such as 14:30",
            Self::YesNo => "yes or no",
        }
    }
}

/// The number format of an amount of money, with its sign before it or after it.
pub fn money_format(currency: Currency, digits: usize, is_sign_first: bool) -> String {
    let decimals = match digits {
        0 => String::new(),
        places => format!(".{}", "0".repeat(places)),
    };
    let number = match (is_sign_first, currency.symbol()) {
        (true, Some("$")) => format!("$#,##0{decimals}"),
        (true, Some(sign)) => format!("[${sign}]#,##0{decimals}"),
        (true, None) => format!("[${} ]#,##0{decimals}", currency.code()),
        (false, sign) => format!("#,##0{decimals} [${}]", sign.unwrap_or(currency.code())),
    };
    // The sign would else stand before the minus.
    format!("{number};-{number}")
}

/// Attributes with their values, each in its one spelling.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Look {
    /// Many cells share them, since most look like others.
    values: Arc<BTreeMap<Attribute, String>>,
    /// The format is only the one that a number shows by how it is written.
    spelled: bool,
    /// What of it the marks around a cell say, and not a line about it.
    marks: Emphasis,
    /// Words that say nothing, as they are written.
    unknown: Vec<String>,
}

impl Look {
    pub fn get(&self, attribute: Attribute) -> Option<&str> {
        self.values.get(&attribute).map(String::as_str)
    }

    /// What it says that is held there.
    pub fn kind(&self) -> Kind {
        match self.get(Type) {
            Some("number") => Kind::Number,
            Some("percent") => Kind::Percent,
            Some("date") => Kind::Date,
            Some("time") => Kind::Time,
            Some("yesno" | BOX) => Kind::YesNo,
            Some(other) => {
                let code = other.strip_prefix("money ").and_then(Currency::new);
                code.map_or(Kind::Text, Kind::Money)
            }
            None => Kind::Text,
        }
    }

    pub fn set_kind(&mut self, kind: Kind) {
        self.set(Type, &kind.name());
    }

    /// Whether a yes or no shows as a box to tick.
    pub fn is_box(&self) -> bool {
        self.get(Type) == Some(BOX)
    }

    pub fn set_box(&mut self) {
        self.set(Type, BOX);
    }

    /// Whether it holds the paths of files.
    pub fn is_file(&self) -> bool {
        self.get(Type) == Some("file")
    }

    pub fn set_file(&mut self) {
        self.set(Type, "file");
    }

    /// The format that a number brings by how it is written, such as `10%`.
    pub fn set_spelled_format(&mut self, format: &str) {
        self.set(Format, format);
        self.spelled = true;
    }

    pub fn has_spelled_format(&self) -> bool {
        self.spelled
    }

    /// What the marks around the words of the cell say of it.
    pub fn marks(&self) -> Emphasis {
        self.marks
    }

    /// Puts marks around the words, over what it says.
    pub fn mark(&mut self, marks: Emphasis) {
        for attribute in Attribute::of_words(marks) {
            self.put(attribute, "yes".into());
        }
        self.marks = self.marks.with(marks);
    }

    /// Takes it away again, whether marks or a line say it.
    pub fn unmark(&mut self, marks: Emphasis) {
        for attribute in Attribute::of_words(marks) {
            self.remove(attribute);
        }
        self.marks = self.marks - marks;
    }

    /// How the words of the whole cell stand out.
    pub fn emphasis(&self) -> Emphasis {
        let all = Attribute::of_words(Emphasis::ALL);
        let on = all.filter(|attribute| self.has(*attribute));
        on.fold(self.marks, |on, attribute| on | attribute.emphasis())
    }

    /// What it says of how the words stand out, on or off.
    pub fn says_of_words(&self) -> Emphasis {
        let all = self.values.keys();
        all.fold(self.marks, |all, attribute| all | attribute.emphasis())
    }

    fn put(&mut self, attribute: Attribute, value: String) {
        self.spelled &= attribute != Format;
        self.marks = self.marks - attribute.emphasis();
        Arc::make_mut(&mut self.values).insert(attribute, value);
    }

    /// The list to choose from, to be written in other words.
    pub fn choice_mut(&mut self) -> Option<&mut String> {
        Arc::make_mut(&mut self.values).get_mut(&Choice)
    }

    pub fn has(&self, attribute: Attribute) -> bool {
        self.get(attribute) == Some("yes")
    }

    pub fn number(&self, attribute: Attribute) -> Option<f64> {
        self.get(attribute)?.parse().ok()
    }

    /// Panics if the value is not one that can be read.
    pub fn set(&mut self, attribute: Attribute, value: &str) {
        match attribute.normal(value) {
            Ok(value) => self.put(attribute, value),
            Err(error) => panic!("{error}"),
        }
    }

    pub fn try_set(&mut self, attribute: Attribute, value: &str) -> Result<(), String> {
        self.put(attribute, attribute.normal(value)?);
        Ok(())
    }

    pub fn remove(&mut self, attribute: Attribute) -> Option<String> {
        self.spelled &= attribute != Format;
        self.marks = self.marks - attribute.emphasis();
        if !self.values.contains_key(&attribute) {
            return None;
        }
        Arc::make_mut(&mut self.values).remove(&attribute)
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.unknown.is_empty() && self.marks.is_none()
    }

    /// Words that mean nothing here. They stay in the file.
    pub fn unknown(&self) -> &[String] {
        &self.unknown
    }

    pub fn add_unknown(&mut self, words: &[String]) {
        for word in words {
            if !self.unknown.contains(word) {
                self.unknown.push(word.clone());
            }
        }
    }

    pub fn take_unknown(&mut self) -> Vec<String> {
        std::mem::take(&mut self.unknown)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Attribute, &str)> {
        self.values
            .iter()
            .map(|(attribute, value)| (*attribute, value.as_str()))
    }

    /// Everything `other` says takes the place of what this one says.
    pub fn extend(&mut self, other: &Look) {
        if other.values.contains_key(&Format) {
            self.spelled = other.spelled;
        }
        self.marks = (self.marks - other.says_of_words()).with(other.marks);
        Arc::make_mut(&mut self.values).extend(other.values.iter().map(|(a, v)| (*a, v.clone())));
        self.add_unknown(&other.unknown);
    }

    /// Reads `{…}`, that `allowed` limits. A word that is not known here is
    /// kept, and does nothing.
    pub(crate) fn parse(text: &str, allowed: impl Fn(Attribute) -> bool) -> Result<Self, String> {
        let inner = text
            .strip_prefix('{')
            .and_then(|text| text.strip_suffix('}'))
            .ok_or_else(|| format!("`{text}` must be between `{{` and `}}`"))?;
        if inner.contains("} {") && inner.split('"').step_by(2).any(|part| part.contains("} {")) {
            return Err(format!(
                "`{text}` has two looks: put them in one pair of braces, and a look with a condition on a line of its own"
            ));
        }
        let mut look = Look::default();
        let mut rest = inner.trim();
        while !rest.is_empty() {
            let (name, value, after) = read_word(rest)?;
            let word = &rest[..rest.len() - after.len()];
            if !after.is_empty() && !after.starts_with(char::is_whitespace) {
                return Err(format!("leave a space after `{word}`"));
            }
            rest = after.trim_start();
            if let Some(kind) = type_of(name, value.as_deref()) {
                match kind.ok().filter(|_| allowed(Type)) {
                    Some(kind) => look.put(Type, kind),
                    None => look.add_unknown(&[word.into()]),
                }
                continue;
            }
            let known = Attribute::named(name).filter(|attribute| *attribute != Type);
            let known = known.filter(|attribute| allowed(*attribute));
            let known = known.and_then(|attribute| Some((attribute, attribute.read(value)?)));
            match known {
                Some((Border, value)) => {
                    for side in [Top, Right, Bottom, Left] {
                        look.put(side, value.clone());
                    }
                }
                Some((attribute, value)) => look.put(attribute, value),
                None => look.add_unknown(&[word.into()]),
            }
        }
        Ok(look)
    }

    pub fn write(&self) -> String {
        let mut look = self.clone();
        let sides: Vec<_> = [Top, Right, Bottom, Left]
            .iter()
            .map(|side| look.get(*side))
            .collect();
        if let Some(border) = sides[0]
            && sides.iter().all(|side| *side == Some(border))
        {
            let border = border.to_string();
            Arc::make_mut(&mut look.values)
                .retain(|attribute, _| !matches!(attribute, Top | Right | Bottom | Left));
            Arc::make_mut(&mut look.values).insert(Border, border);
        }
        let mut parts = Vec::new();
        for (attribute, value) in look.iter() {
            if attribute == Type {
                parts.push(value.replace(' ', "="));
                continue;
            }
            let name = attribute.name();
            parts.push(if attribute.is_flag() && value == "yes" {
                name.to_string()
            } else if matches!(attribute, Format | Choice | Link)
                || value.contains(|c: char| c.is_whitespace() || "{}\"\\".contains(c))
            {
                format!(
                    "{name}=\"{}\"",
                    value.replace('\\', "\\\\").replace('"', "\\\"")
                )
            } else {
                format!("{name}={value}")
            });
        }
        parts.append(&mut look.unknown);
        format!("{{{}}}", parts.join(" "))
    }
}

/// The next word of a look: its name, its value if it has one, and what follows.
fn read_word(text: &str) -> Result<(&str, Option<String>, &str), String> {
    let end = text.find(|c: char| c.is_whitespace() || c == '=');
    let (name, after) = text.split_at(end.unwrap_or(text.len()));
    if name.contains('"') {
        return Err(format!(
            "a quote `\"` goes right after a `=`, and not in `{name}`"
        ));
    }
    Ok(match after.strip_prefix('=') {
        None => (name, None, after),
        Some(value) => {
            let (value, after) = read_value(value)?;
            (name, Some(value), after)
        }
    })
}

/// Why a word of a look does nothing, and what to write instead.
pub fn why_unknown(word: &str) -> String {
    let nothing = format!("`{word}` is not known here and does nothing");
    let (Ok((name, value, _)), false) = (read_word(word), word.is_empty()) else {
        return nothing;
    };
    let kind = type_of(name, value.as_deref());
    if let Some(Err(wrong)) = &kind {
        return format!("{wrong}; now it does nothing");
    }
    let attribute = match kind {
        Some(_) => Some(Type),
        None => Attribute::named(name).filter(|attribute| *attribute != Type),
    };
    let Some(attribute) = attribute else {
        return format!(
            "{nothing}: take it out, or write what is known, such as `bold` or `fill=#fff2cc`"
        );
    };
    match value {
        _ if attribute == Type => {}
        None if !attribute.is_flag() => {
            return format!("`{name}` does nothing without a value: write `{name}=…`");
        }
        Some(value) => {
            if let Err(wrong) = attribute.normal(&value) {
                return format!("{wrong}; now it does nothing");
            }
        }
        None => {}
    }
    let place = match attribute {
        Type if name != "file" => "on cells or a column, as `B2:B9 {number}`",
        Type | Total => "in a column of a table",
        Key => "in the column of a table that names each record, as `Name {key}`",
        In => {
            "in a column of a table, with the table whose records it names, as `Client {in=Clients}`"
        }
        Width => "on whole columns, as `B {width=90}`",
        Height => "on whole rows, as `2 {height=30}`",
        Level | Folded | Hidden => "on whole rows or columns, as `2:5 {hidden}`",
        Merge => "on cells of a grid, as `B2:C2 {merge}`",
        Link => "on cells, as `B2 {link=\"https://example.org\"}`",
        Scale => "on cells or a column, without a condition, as `B2:B9 {scale=\"red green\"}`",
        Head | Bands => "after the name of a table, as `::: table Name {head=blue bands=#eef3f8}`",
        Rows | Columns | Freeze | Lines => "after the name of a grid, as `::: grid Name {rows=9}`",
        Start => "in a line `loop B2 {start=1}`",
        Fit | Paper | Break | Letters => "in a line `print {fit=width}` of a grid",
        Across | Down => "in a line `vary B2:C9 {across=A1}`",
        _ => "on cells, as `B2:C5 {bold}`",
    };
    format!("`{word}` does nothing here: write it {place}")
}

/// The same for a word of a look with a condition.
pub fn why_unknown_when(word: &str) -> String {
    let attribute = read_word(word).ok().and_then(|(name, value, _)| {
        if type_of(name, value.as_deref()).is_some_and(|kind| kind.is_ok()) {
            return Some(Type);
        }
        let attribute = Attribute::named(name).filter(|attribute| *attribute != Type)?;
        match value {
            Some(value) => attribute.normal(&value).is_ok(),
            None => attribute.is_flag(),
        }
        .then_some(attribute)
    });
    match attribute {
        Some(attribute) if !is_with_condition(attribute) => format!(
            "`{word}` does nothing with a condition: write `bold`, `italic`, `underline`, `strike`, `color=…`, `fill=…`, `format=…`, `border=…` or `hidden`"
        ),
        _ => why_unknown(word),
    }
}

fn read_value(text: &str) -> Result<(String, &str), String> {
    let Some(quoted) = text.strip_prefix('"') else {
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        return Ok((text[..end].into(), &text[end..]));
    };
    let mut value = String::new();
    let mut chars = quoted.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Ok((value, &quoted[index + 1..])),
            '\\' => value.extend(chars.next().map(|(_, c)| c)),
            c => value.push(c),
        }
    }
    Err("a quote `\"` is not closed".into())
}

pub(crate) fn is_of_cells(attribute: Attribute) -> bool {
    OF_CELLS.contains(&attribute)
}

pub fn is_with_condition(attribute: Attribute) -> bool {
    WITH_CONDITION.contains(&attribute)
}

/// The looks of a grid as they are in each column, row and cell.
pub struct Looks<'a> {
    pub rows: u32,
    pub columns: u32,
    /// What a whole column or row has, also where nothing is written yet. A row
    /// wins over a column.
    pub of_columns: &'a [Look],
    pub of_rows: &'a BTreeMap<u32, Look>,
    /// What each cell has in the end, for the cells where it is not simply what
    /// its row or its column has, in order.
    pub of_cells: &'a BTreeMap<(u32, u32), Look>,
}

impl Looks<'_> {
    /// The fewest lines that say the same: whole columns first, then whole rows,
    /// then cells. A later line wins.
    pub fn lines(&self) -> Vec<(Area, Look)> {
        let mut lines: BTreeMap<(u8, Area), Look> = BTreeMap::new();
        let mut add = |order: u8, area: Area, attribute: Attribute, value: &str| {
            let look = lines.entry((order, area)).or_default();
            Arc::make_mut(&mut look.values).insert(attribute, value.into());
        };
        // Most cells look like many others, so each look is asked once.
        let mut numbers: HashMap<&Look, usize> = HashMap::new();
        let mut kinds: Vec<&Look> = Vec::new();
        let mut last = None;
        let cells: Vec<(u32, u32, usize)> = self
            .of_cells
            .iter()
            .map(|(&(row, column), look)| {
                let kind = match last {
                    Some((before, kind)) if before == look => kind,
                    _ => *numbers.entry(look).or_insert_with(|| {
                        kinds.push(look);
                        kinds.len() - 1
                    }),
                };
                last = Some((look, kind));
                (row, column, kind)
            })
            .collect();
        for (attribute, _) in NAMES {
            let of =
                |look: Option<&Look>| -> Option<String> { look?.get(*attribute).map(Into::into) };
            let mut columns: Vec<Option<String>> =
                self.of_columns.iter().map(|look| of(Some(look))).collect();
            columns.resize(self.columns as usize, None);
            for (first, last, value) in runs(columns.iter().cloned().zip(1..)) {
                add(0, Area::Columns { first, last }, *attribute, &value);
            }
            let rows: BTreeMap<u32, String> = self
                .of_rows
                .iter()
                .filter_map(|(row, look)| Some((*row, of(Some(look))?)))
                .collect();
            for (first, last, value) in
                runs(rows.iter().map(|(row, value)| (Some(value.clone()), *row)))
            {
                add(1, Area::Rows { first, last }, *attribute, &value);
            }
            if !is_of_cells(*attribute) {
                continue;
            }
            // Where a cell has something else than those lines say.
            let usual = attribute.default();
            let values: Vec<&str> = kinds
                .iter()
                .map(|look| look.get(*attribute).unwrap_or(usual))
                .collect();
            let is_plain = rows.is_empty() && columns.iter().all(Option::is_none);
            if is_plain && values.iter().all(|value| *value == usual) {
                continue;
            }
            let mut of_row = None;
            let mut different: BTreeMap<(u32, u32), &str> = BTreeMap::new();
            for &(row, column, kind) in &cells {
                let said = match of_row {
                    Some((of, said)) if of == row => said,
                    _ => {
                        let said = rows.get(&row);
                        of_row = Some((row, said));
                        said
                    }
                };
                let said = said
                    .or_else(|| columns.get(column as usize - 1)?.as_ref())
                    .map_or(usual, String::as_str);
                if values[kind] != said {
                    different.insert((row, column), values[kind]);
                }
            }
            for (cells, value) in rectangles(different) {
                add(2, Area::Cells(cells), *attribute, value);
            }
        }
        let mut lines: Vec<_> = lines.into_iter().collect();
        lines.sort_by_key(|((order, area), _)| {
            (
                *order,
                match area {
                    Area::Columns { first, last } => (*first, *last, 0, 0),
                    Area::Rows { first, last } => (*first, *last, 0, 0),
                    Area::Cells(c) => (c.row, c.column, c.last_row, c.last_column),
                },
            )
        });
        lines
            .into_iter()
            .map(|((_, area), look)| (area, look))
            .collect()
    }
}

/// Neighbours with the same value.
fn runs<T: PartialEq>(values: impl Iterator<Item = (Option<T>, u32)>) -> Vec<(u32, u32, T)> {
    let mut runs: Vec<(u32, u32, T)> = Vec::new();
    for (value, at) in values {
        let Some(value) = value else { continue };
        match runs.last_mut() {
            Some((_, last, same)) if *last + 1 == at && *same == value => *last = at,
            _ => runs.push((at, at, value)),
        }
    }
    runs
}

/// Covers the cells with rectangles of one value: each starts at the first cell
/// left, goes as far to the right as it can and then down.
pub fn rectangles<T: Copy + PartialEq>(mut cells: BTreeMap<(u32, u32), T>) -> Vec<(Cells, T)> {
    let mut rectangles = Vec::new();
    while let Some(((row, column), value)) = cells.pop_first() {
        let mut last_column = column;
        while cells.get(&(row, last_column + 1)) == Some(&value) {
            last_column += 1;
            cells.remove(&(row, last_column));
        }
        let mut last_row = row;
        while (column..=last_column).all(|c| cells.get(&(last_row + 1, c)) == Some(&value)) {
            last_row += 1;
            for column in column..=last_column {
                cells.remove(&(last_row, column));
            }
        }
        rectangles.push((
            Cells {
                row,
                column,
                last_row,
                last_column,
            },
            value,
        ));
    }
    rectangles
}

/// The fewest areas that say the same as these, of which a later one wins:
/// whole columns, then whole rows, then cells. `none` is only written where it
/// takes away what is under it.
pub fn without_covered<'a>(areas: &[(Area, &'a str)]) -> Vec<(Area, &'a str)> {
    let cells = |area: &Area| {
        area.within(MAX_ROWS, MAX_COLUMNS)
            .expect("an area is on the sheet")
    };
    // The sheet in as few places as they need.
    let (mut rows, mut columns) = (vec![1, MAX_ROWS + 1], vec![1, MAX_COLUMNS + 1]);
    for (area, _) in areas {
        let cells = cells(area);
        rows.extend([cells.row, cells.last_row + 1]);
        columns.extend([cells.column, cells.last_column + 1]);
    }
    for starts in [&mut rows, &mut columns] {
        starts.sort_unstable();
        starts.dedup();
    }
    let place = |starts: &[u32], at: u32| starts.partition_point(|start| *start < at) as u32;
    let mut painted: BTreeMap<(u32, u32), &str> = BTreeMap::new();
    for (area, value) in areas {
        let cells = cells(area);
        for row in place(&rows, cells.row)..place(&rows, cells.last_row + 1) {
            for column in place(&columns, cells.column)..place(&columns, cells.last_column + 1) {
                painted.insert((row, column), value);
            }
        }
    }
    let (height, width) = (rows.len() as u32 - 1, columns.len() as u32 - 1);
    // One that is full has the value at its end.
    let at = |row, column| painted.get(&(row, column)).copied();
    let some = |value: &&str| *value != "none";
    let of_columns: Vec<Option<&str>> = (0..width)
        .map(|column| {
            let value = (0..height).try_fold("", |_, row| at(row, column));
            value.filter(some)
        })
        .collect();
    let of_rows: Vec<Option<&str>> = (0..height)
        .map(|row| {
            let value = (0..width).try_fold("", |_, column| at(row, column));
            value.filter(|_| (0..width).any(|c| at(row, c).filter(some) != of_columns[c as usize]))
        })
        .collect();
    let mut different = painted.clone();
    different.retain(|(row, column), value| {
        let under = of_rows[*row as usize].or(of_columns[*column as usize]);
        under.filter(some) != Some(*value).filter(some)
    });
    let start = |starts: &[u32], place: u32| starts[place as usize];
    let end = |starts: &[u32], place: u32| starts[place as usize + 1] - 1;
    let mut lines = Vec::new();
    for (first, last, value) in runs(of_columns.into_iter().zip(0..)) {
        let (first, last) = (start(&columns, first), end(&columns, last));
        lines.push((Area::Columns { first, last }, value));
    }
    for (first, last, value) in runs(of_rows.into_iter().zip(0..)) {
        let (first, last) = (start(&rows, first), end(&rows, last));
        lines.push((Area::Rows { first, last }, value));
    }
    for (cells, value) in rectangles(different) {
        let cells = Cells {
            row: start(&rows, cells.row),
            column: start(&columns, cells.column),
            last_row: end(&rows, cells.last_row),
            last_column: end(&columns, cells.last_column),
        };
        lines.push((Area::Cells(cells), value));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(text: &str) -> Look {
        Look::parse(text, |_| true).unwrap()
    }

    #[test]
    fn a_format_says_what_its_numbers_are() {
        let money = |code| Kind::Money(Currency::new(code).unwrap());
        for (format, kind) in [
            ("General", Kind::Text),
            ("0.00", Kind::Number),
            ("[Red]#,##0;[Blue]-#,##0", Kind::Number),
            ("0.0%", Kind::Percent),
            ("$#,##0.00", money("USD")),
            ("#,##0.00\\ [$€-40A]", money("EUR")),
            ("[$CHF ]#,##0", money("CHF")),
            ("[$-409]d mmm yyyy;@", Kind::Date),
            ("dd/mm/yyyy hh:mm", Kind::Date),
            ("h:mm AM/PM", Kind::Time),
            ("[h]:mm", Kind::Number),
        ] {
            assert_eq!(Kind::of_format(format), kind, "{format}");
        }
    }

    #[test]
    fn a_look_has_one_spelling() {
        for (text, written) in [
            ("{}", "{}"),
            ("{ fill=#ABC  bold }", "{bold fill=#aabbcc}"),
            ("{bold=no color=red}", "{bold=no color=#c62828}"),
            ("{format=0%}", "{format=\"0%\"}"),
            (
                "{format=\"\\\"£\\\"#,##0\" font=Georgia}",
                "{font=Georgia format=\"\\\"£\\\"#,##0\"}",
            ),
            (
                "{top=thin right=thin bottom=thin left=thin}",
                "{border=thin}",
            ),
            (
                "{border=\"double #000\" top=none}",
                "{top=none right=double bottom=double left=double}",
            ),
            (
                "{top=\"red dashed\" left=\"accent-20 thin\"}",
                "{top=\"dashed #c62828\" left=\"thin #d2dce4\"}",
            ),
            ("{choice=\"Base, Upside\"}", "{choice=\"Base, Upside\"}"),
            ("{size=011}", "{size=11}"),
            ("{format=0.0\\x}", "{format=\"0.0\\\\x\"}"),
            (
                "{scale=\"red 07%  #ABC green 1e2\" link=https://a.b/?c=d}",
                "{scale=\"#c62828 7% #aabbcc #2e7d32 100\" link=\"https://a.b/?c=d\"}",
            ),
        ] {
            assert_eq!(look(text).write(), written);
            assert_eq!(look(written).write(), written);
        }
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (text, part) in [
            ("bold", "between"),
            ("{format=\"0}", "not closed"),
            ("{format=\"0\"bold}", "space"),
            ("{blo\"d e\"}", "quote"),
        ] {
            let error = Look::parse(text, |_| true).unwrap_err();
            assert!(error.contains(part), "{text}: {error}");
        }
    }

    #[test]
    fn a_word_that_is_not_known_stays_and_does_nothing() {
        for (word, part) in [
            ("blod", "`fill=#fff2cc`"),
            ("glow=3", "`glow=3` is not known here and does nothing"),
            ("x-1=\"a } b\\\"\"", "not known"),
            ("color", "write `color=…`"),
            ("color=fuchsiaish", "colour"),
            ("width=-4", "pixels"),
            ("bold=maybe", "`no`"),
            ("rows=5", "`::: grid Name {rows=9}`"),
            ("scale=red", "two or three colours"),
            ("scale=\"1 red green\"", "two or three colours"),
            ("link=\"javascript:alert(1)\"", "`https://`"),
            ("link=https://", "`https://`"),
            ("link=\"https://a b\"", "`https://`"),
            ("link=#", "section"),
            ("top=\"2 dashed\"", "`dotted`"),
        ] {
            let text = format!("{{fill=#ABC {word}   bold {word}}}");
            let look = Look::parse(&text, is_of_cells).unwrap();
            assert_eq!(look.unknown(), [word]);
            assert_eq!(look.write(), format!("{{bold fill=#aabbcc {word}}}"));
            assert_eq!(Look::parse(&look.write(), is_of_cells).unwrap(), look);
            assert!(why_unknown(word).contains(part), "{}", why_unknown(word));
        }
    }

    #[test]
    fn a_covered_area_is_left_out() {
        for (areas, expected) in [
            ("A1:A2 x, A1 y", "A1 y, A2 x"),
            ("A1 x, A1:B2 y", "A1:B2 y"),
            ("A1 x, A2 x, B1:B2 x", "A1:B2 x"),
            ("2:2 y, B x, B3 z", "B x, 2:2 y, B2 x, B3 z"),
            ("A1:A9 x, A y, C y, B y", "A:C y"),
            ("A1:A2 x, A1 none, C none, 5:5 none", "A2 x"),
            ("A x, A1 none", "A x, A1 none"),
        ] {
            let areas = areas.split(", ").map(|area| {
                let (area, value) = area.split_once(' ').unwrap();
                (Area::parse(area).unwrap(), value)
            });
            let left = without_covered(&areas.collect::<Vec<_>>()).into_iter();
            let left: Vec<_> = left
                .map(|(area, value)| format!("{area} {value}"))
                .collect();
            assert_eq!(left.join(", "), expected);
        }
    }

    proptest::proptest! {
        /// The lines written for a grid give every cell the look that it had.
        #[test]
        fn lines_say_what_the_cells_have(
            of_columns in proptest::collection::vec(0..4u8, 4),
            of_rows in proptest::collection::btree_map(1..6u32, 0..4u8, 0..4),
            cells in proptest::collection::btree_map((1..6u32, 1..5u32), 0..4u8, 0..20),
        ) {
            let looks = ["{}", "{bold}", "{bold color=#112233}", "{bold=no italic}"].map(look);
            let of = |index: u8| looks[index as usize].clone();
            let of_columns: Vec<_> = of_columns.into_iter().map(of).collect();
            let of_rows: BTreeMap<_, _> = of_rows.into_iter().map(|(r, i)| (r, of(i))).collect();
            let of_cells: BTreeMap<_, _> = cells.into_iter().map(|(c, i)| (c, of(i))).collect();
            let grid = Looks { rows: 5, columns: 4, of_columns: &of_columns, of_rows: &of_rows, of_cells: &of_cells };
            let lines = grid.lines();
            for row in 1..=5 {
                for column in 1..=4 {
                    let mut said = Look::default();
                    for (area, look) in &lines {
                        if area.within(5, 4).is_some_and(|cells| cells.contains(row, column)) {
                            said.extend(look);
                        }
                    }
                    let has = of_cells.get(&(row, column)).cloned().unwrap_or_else(|| {
                        let mut look = of_columns[column as usize - 1].clone();
                        look.extend(&of_rows.get(&row).cloned().unwrap_or_default());
                        look
                    });
                    for attribute in [Bold, Italic, Color] {
                        proptest::prop_assert_eq!(
                            said.get(attribute).unwrap_or(attribute.default()),
                            has.get(attribute).unwrap_or(attribute.default())
                        );
                    }
                }
            }
        }
    }
}
