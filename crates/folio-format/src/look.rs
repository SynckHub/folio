//! The colour, font and size that a document gives some of its own text.

use crate::{Kind, Language, LineLook, Node, PageFont, VerticalAlignment};
use std::fmt;

/// A colour by name, or any other.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub enum TextColor {
    Black,
    Grey,
    Red,
    Orange,
    Green,
    Blue,
    Purple,
    Rgb([u8; 3]),
    /// A tone of the colour of the presentation.
    Accent(Tone),
}

/// The accent where nothing gives another one, as in a document.
pub const ACCENT: [u8; 3] = [0x1f, 0x4e, 0x79];

/// The tones of an accent, from the darkest: what they are called, and how much of it is in
/// them, of 100. The first has black in it, and the others white.
const TONES: [(&str, u8); 6] = [
    ("accent-dark", 65),
    ("accent", 100),
    ("accent-60", 60),
    ("accent-40", 40),
    ("accent-20", 20),
    ("accent-10", 10),
];

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct Tone(u8);

impl Tone {
    pub const ALL: [Self; 6] = [Self(0), Self(1), Self(2), Self(3), Self(4), Self(5)];

    pub const fn name(self) -> &'static str {
        TONES[self.0 as usize].0
    }

    pub fn read(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tone| tone.name() == name)
    }

    pub fn of(self, accent: [u8; 3]) -> [u8; 3] {
        let part = f32::from(TONES[self.0 as usize].1) / 100.;
        let paper = if self.0 == 0 { 0. } else { 255. };
        accent.map(|own| (f32::from(own) * part + paper * (1. - part)).round() as u8)
    }
}

/// Whether text on this has to be white.
pub fn is_dark([r, g, b]: [u8; 3]) -> bool {
    0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) < 150.
}

impl TextColor {
    pub const NAMED: [Self; 7] = [
        Self::Black,
        Self::Grey,
        Self::Red,
        Self::Orange,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];

    /// What it prints as. The named colours are dark enough to read on paper.
    pub fn rgb(self) -> [u8; 3] {
        self.with(ACCENT)
    }

    /// What it is where this is the accent.
    pub fn with(self, accent: [u8; 3]) -> [u8; 3] {
        match self {
            Self::Black => [0x00, 0x00, 0x00],
            Self::Grey => [0x6b, 0x72, 0x80],
            Self::Red => [0xc6, 0x28, 0x28],
            Self::Orange => [0xb4, 0x53, 0x09],
            Self::Green => [0x2e, 0x7d, 0x32],
            Self::Blue => [0x1d, 0x5f, 0xbf],
            Self::Purple => [0x6f, 0x42, 0xc1],
            Self::Rgb(rgb) => rgb,
            Self::Accent(tone) => tone.of(accent),
        }
    }

    /// The colour with this value, by its name if it has one.
    pub fn from_rgb(rgb: [u8; 3]) -> Self {
        Self::NAMED
            .into_iter()
            .find(|color| color.rgb() == rgb)
            .unwrap_or(Self::Rgb(rgb))
    }

    pub const fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Black => "black",
            Self::Grey => "grey",
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Accent(tone) => tone.name(),
            Self::Rgb(_) => return None,
        })
    }

    /// A name, a tone of the accent, or `#` and three or six hexadecimal digits.
    pub fn read(text: &str) -> Option<Self> {
        if let Some(tone) = Tone::read(text) {
            return Some(Self::Accent(tone));
        }
        if let Some(digits) = text.strip_prefix('#') {
            let digits = digits.chars().map(|digit| Some(digit.to_digit(16)? as u8));
            return match digits.collect::<Option<Vec<_>>>()?[..] {
                [r, g, b] => Some(Self::Rgb([r * 17, g * 17, b * 17])),
                [a, b, c, d, e, f] => Some(Self::Rgb([a * 16 + b, c * 16 + d, e * 16 + f])),
                _ => None,
            };
        }
        match text {
            "white" => Some(Self::Rgb([0xff; 3])),
            "yellow" => Some(Self::Rgb([0xff, 0xdd, 0x57])),
            "gray" => Some(Self::Grey),
            _ => Self::NAMED
                .into_iter()
                .find(|color| color.name() == Some(text)),
        }
    }
}

/// As it is written, which is also how the trees of the corpus show it.
impl fmt::Debug for TextColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for TextColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.name(), self.rgb()) {
            (Some(name), _) => f.write_str(name),
            (None, [red, green, blue]) => write!(f, "#{red:02x}{green:02x}{blue:02x}"),
        }
    }
}

/// Which way one colour goes into another.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FadeWay {
    #[default]
    Down,
    Right,
    DownRight,
    DownLeft,
    /// From the middle to all sides.
    Out,
}

impl FadeWay {
    pub const ALL: [Self; 5] = [
        Self::Down,
        Self::Right,
        Self::DownRight,
        Self::DownLeft,
        Self::Out,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Right => "right",
            Self::DownRight => "down-right",
            Self::DownLeft => "down-left",
            Self::Out => "out",
        }
    }

    /// In degrees to the right from the way to the right. None from the middle.
    pub const fn angle(self) -> Option<f32> {
        match self {
            Self::Right => Some(0.),
            Self::DownRight => Some(45.),
            Self::Down => Some(90.),
            Self::DownLeft => Some(135.),
            Self::Out => None,
        }
    }
}

/// The colour that a fill goes into, as `fade="white right"` says it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fade {
    pub color: TextColor,
    pub way: FadeWay,
}

impl Fade {
    pub fn read(text: &str) -> Option<Self> {
        let (color, way) = match text.split_once(' ') {
            Some((color, way)) => {
                let mut ways = FadeWay::ALL.into_iter();
                (color, ways.find(|own| own.name() == way)?)
            }
            None => (text, FadeWay::default()),
        };
        Some(Self {
            color: TextColor::read(color)?,
            way,
        })
    }
}

impl fmt::Display for Fade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.way {
            FadeWay::Down => write!(f, "{}", self.color),
            way => write!(f, "{} {}", self.color, way.name()),
        }
    }
}

/// What is behind something: a colour, how much of it is there, and the one that it goes into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub color: [u8; 3],
    pub opacity: f32,
    pub fade: Option<([u8; 3], FadeWay)>,
}

impl Fill {
    pub const fn plain(color: [u8; 3], opacity: f32) -> Self {
        Self {
            color,
            opacity,
            fade: None,
        }
    }

    /// The one colour that it is most like.
    pub fn mean(&self) -> [u8; 3] {
        let (other, _) = self.fade.unwrap_or((self.color, FadeWay::Down));
        std::array::from_fn(|at| self.color[at].midpoint(other[at]))
    }

    /// What is most like these colours, each with its place from 0 to 1 and how much of it is
    /// there. They go this way, in degrees from the way to the right, or from the middle.
    pub fn of_stops(stops: &[(f32, [u8; 3], f32)], angle: Option<f32>) -> Option<Self> {
        /// How far a colour between the two may be from where it would be by itself.
        const NEAR: f32 = 40.;
        let (first, last) = (stops.first()?, stops.last()?);
        let count = stops.len() as f32;
        let opacity = stops.iter().map(|stop| stop.2).sum::<f32>() / count;
        let far = |a: [f32; 3], b: [u8; 3]| {
            let parts = a.iter().zip(b).map(|(a, b)| (a - f32::from(b)).abs());
            parts.fold(0., f32::max)
        };
        let is_even = stops.iter().all(|(at, color, _)| {
            let part = (at - first.0) / (last.0 - first.0).max(f32::EPSILON);
            let between = std::array::from_fn(|at| {
                let (from, to) = (f32::from(first.1[at]), f32::from(last.1[at]));
                from + (to - from) * part.clamp(0., 1.)
            });
            far(between, *color) <= NEAR
        });
        if !is_even || far(first.1.map(f32::from), last.1) < 3. {
            let mean = |at: usize| {
                let sum: f32 = stops.iter().map(|stop| f32::from(stop.1[at])).sum();
                (sum / count).round() as u8
            };
            return Some(Self::plain([mean(0), mean(1), mean(2)], opacity));
        }
        let (mut color, mut other) = (first.1, last.1);
        let way = match angle {
            None => FadeWay::Out,
            Some(angle) => {
                let part = (angle / 45.).round().rem_euclid(8.) as usize;
                // The other way is the same with the colours the other way round.
                if part >= 4 {
                    std::mem::swap(&mut color, &mut other);
                }
                use FadeWay::*;
                [Right, DownRight, Down, DownLeft][part % 4]
            }
        };
        Some(Self {
            color,
            opacity,
            fade: Some((other, way)),
        })
    }
}

/// A text size in tenths of a point, from 6 to 72 points.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct TextSize(u16);

impl TextSize {
    /// The nearest tenth of a point, for a size that text can have.
    pub fn new(points: f32) -> Option<Self> {
        crate::HouseStyle::SIZES
            .contains(&points)
            .then(|| Self((points * 10.).round() as u16))
    }

    pub fn points(self) -> f32 {
        f32::from(self.0) / 10.
    }

    /// Whole points, and one more digit after a point.
    pub fn read(text: &str) -> Option<Self> {
        let (whole, tenth) = text.split_once('.').unwrap_or((text, "0"));
        let is_number = |text: &str, most: usize| {
            text.len() <= most && text.bytes().all(|byte| byte.is_ascii_digit())
        };
        (is_number(whole, 2) && is_number(tenth, 1))
            .then(|| text.parse().ok().and_then(Self::new))
            .flatten()
    }
}

/// As it is written, which is also how the trees of the corpus show it.
impl fmt::Debug for TextSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for TextSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.points())
    }
}

/// What a group says about the text it stands for. The rest is as the folio's
/// page setup has it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TextLook {
    pub color: Option<TextColor>,
    pub font: Option<PageFont>,
    pub size: Option<TextSize>,
    /// The colour behind a piece. That of a line is in its [`LineLook`].
    pub fill: Option<TextColor>,
    pub small_caps: bool,
    /// That of the folio, if nothing says it.
    pub language: Option<Language>,
    /// Whether a line is bold where nothing in it says so. A group can only say that a heading
    /// is not: other text is bold by its marks.
    pub bold: Option<bool>,
}

impl TextLook {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// This look, with what `inner` says instead where it says something.
    pub fn with(self, inner: Self) -> Self {
        Self {
            color: inner.color.or(self.color),
            font: inner.font.or(self.font),
            size: inner.size.or(self.size),
            fill: inner.fill.or(self.fill),
            small_caps: inner.small_caps || self.small_caps,
            language: inner.language.or(self.language),
            bold: inner.bold.or(self.bold),
        }
    }

    /// What `outer` does not say already.
    pub fn beyond(self, outer: Self) -> Self {
        Self {
            color: self.color.filter(|_| self.color != outer.color),
            font: self.font.filter(|_| self.font != outer.font),
            size: self.size.filter(|_| self.size != outer.size),
            fill: self.fill.filter(|_| self.fill != outer.fill),
            small_caps: self.small_caps && !outer.small_caps,
            language: self.language.filter(|_| self.language != outer.language),
            bold: self.bold.filter(|_| self.bold != outer.bold),
        }
    }
}

/// As it is written between the braces of a group.
impl fmt::Display for TextLook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut words = Vec::new();
        let mut word = |name: &str, value: &str| words.push(crate::write_word(name, value));
        if let Some(color) = self.color {
            word("color", &color.to_string());
        }
        if let Some(font) = self.font {
            word("font", font.name());
        }
        if let Some(size) = self.size {
            word("size", &size.to_string());
        }
        if self.bold == Some(false) {
            word("bold", "no");
        }
        if self.small_caps {
            word("caps", "small");
        }
        if let Some(fill) = self.fill {
            word("fill", &fill.to_string());
        }
        if let Some(language) = self.language {
            word("language", language.as_str());
        }
        f.write_str(&words.join(" "))
    }
}

impl Node<'_> {
    /// What this line or piece of text says about its own look. A cell has a
    /// [`CellLook`] instead.
    pub fn look(self) -> TextLook {
        if matches!(self.kind(), Kind::Cell | Kind::HeaderCell) {
            return TextLook::default();
        }
        let group = self.child(Kind::Attributes);
        let mut look =
            TextLook::of_tokens(group.into_iter().flat_map(Node::children).map(Node::kind));
        look.fill = look.fill.filter(|_| self.kind() == Kind::Styled);
        look
    }
}

impl TextLook {
    fn of_tokens(kinds: impl Iterator<Item = Kind>) -> Self {
        let mut look = Self::default();
        for kind in kinds {
            match kind {
                Kind::Color(color) => look.color = color,
                Kind::Font(font) => look.font = Some(font),
                Kind::Size(size) => look.size = Some(size),
                Kind::Fill(color) => look.fill = color,
                Kind::SmallCaps => look.small_caps = true,
                Kind::Language(language) => look.language = Some(language),
                Kind::NotBold => look.bold = Some(false),
                _ => {}
            }
        }
        look
    }
}

/// How the headings or the items of a level look, before what one says itself.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LevelLook {
    pub text: TextLook,
    pub line: LineLook,
    pub alignment: Option<crate::BlockAlignment>,
}

impl LevelLook {
    /// The words of a group, without its braces. Those that mean nothing are left out.
    pub fn read(words: &str) -> Self {
        let kinds = || crate::blocks::line_words(words).into_iter();
        Self {
            text: TextLook {
                fill: None,
                language: None,
                ..TextLook::of_tokens(kinds())
            },
            line: LineLook::of_tokens(kinds()),
            alignment: kinds().find_map(|kind| match kind {
                Kind::Alignment(alignment) => alignment,
                _ => None,
            }),
        }
    }

    /// The same, if each of the words means something.
    pub fn whole(words: &str) -> Option<Self> {
        let count = |words: &str| crate::read_words(words).map(|words| words.len());
        let look = Self::read(words);
        (count(words)? == count(&look.to_string())?).then_some(look)
    }

    /// Whether it is what a field of the page says.
    pub fn is_field(name: &str) -> bool {
        let level = ["heading_", "item_"]
            .iter()
            .find_map(|kind| name.strip_prefix(kind));
        name == "paragraph" || level.is_some_and(|level| matches!(level.as_bytes(), [b'1'..=b'6']))
    }
}

impl fmt::Display for LevelLook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let align = self
            .alignment
            .map(|alignment| format!("align={}", alignment.name()));
        let parts = [
            self.text.to_string(),
            align.unwrap_or_default(),
            self.line.to_string(),
        ];
        let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        f.write_str(&parts.join(" "))
    }
}

/// Whether a line is whole, and how it is broken if not.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Pattern {
    #[default]
    Solid,
    Double,
    Dotted,
    Dashed,
}

impl Pattern {
    /// The solid one has no name: a line is solid when nothing is said.
    const NAMED: [(Self, &str); 3] = [
        (Self::Double, "double"),
        (Self::Dotted, "dotted"),
        (Self::Dashed, "dashed"),
    ];

    /// How it is written, unless it is solid.
    pub fn name(self) -> Option<&'static str> {
        let named = Self::NAMED.iter().find(|(own, _)| *own == self);
        named.map(|(_, name)| *name)
    }

    /// The lengths of what is drawn and of what is left free, for a line of this width.
    pub fn lengths(self, width: f32) -> Option<[f32; 2]> {
        match self {
            Self::Solid | Self::Double => None,
            Self::Dashed => Some([(width * 3.).max(4.), (width * 2.).max(3.)]),
            Self::Dotted => Some([width, (width * 1.5).max(2.)]),
        }
    }
}

/// How thick a line is, in hundredths of a point.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Weight(u16);

impl Weight {
    pub const POINTS: std::ops::RangeInclusive<f32> = 0.25..=50.;
    pub const THIN: Self = Self(75);
    const NAMED: [(Self, &str); 3] = [
        (Self::THIN, "thin"),
        (Self(150), "medium"),
        (Self(225), "thick"),
    ];

    pub fn new(points: f32) -> Option<Self> {
        Self::POINTS
            .contains(&points)
            .then(|| Self((points * 100.).round() as u16))
    }

    pub fn points(self) -> f32 {
        f32::from(self.0) / 100.
    }

    pub fn read(text: &str) -> Option<Self> {
        let is_number = |c: char| c.is_ascii_digit() || c == '.';
        match Self::NAMED.iter().find(|(_, name)| *name == text) {
            Some((weight, _)) => Some(*weight),
            None if text.chars().all(is_number) => Self::new(text.parse().ok()?),
            None => None,
        }
    }
}

/// How a line is drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LineStyle {
    pub weight: Weight,
    pub pattern: Pattern,
}

impl LineStyle {
    pub const THIN: Self = Self::of(75, Pattern::Solid);
    pub const MEDIUM: Self = Self::of(150, Pattern::Solid);
    pub const THICK: Self = Self::of(225, Pattern::Solid);
    pub const DOUBLE: Self = Self::of(225, Pattern::Double);
    pub const DOTTED: Self = Self::of(75, Pattern::Dotted);
    pub const DASHED: Self = Self::of(75, Pattern::Dashed);
    /// Those that a cell of a sheet can have.
    pub const ALL: [Self; 6] = [
        Self::THIN,
        Self::MEDIUM,
        Self::THICK,
        Self::DOUBLE,
        Self::DOTTED,
        Self::DASHED,
    ];

    const fn of(weight: u16, pattern: Pattern) -> Self {
        Self {
            weight: Weight(weight),
            pattern,
        }
    }

    /// What a pattern has when nothing says how thick it is.
    pub const fn plain(pattern: Pattern) -> Self {
        match pattern {
            Pattern::Solid => Self::THIN,
            Pattern::Double => Self::DOUBLE,
            Pattern::Dotted => Self::DOTTED,
            Pattern::Dashed => Self::DASHED,
        }
    }

    /// In points, with the room between two lines.
    pub fn width(self) -> f32 {
        self.weight.points()
    }
}

/// `thin`, `dashed` or `2.5 dotted`.
impl fmt::Display for LineStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pattern = self.pattern.name();
        if let Some(name) = pattern
            && *self == Self::plain(self.pattern)
        {
            return f.write_str(name);
        }
        match Weight::NAMED.iter().find(|(own, _)| *own == self.weight) {
            Some((_, name)) => f.write_str(name)?,
            None => write!(f, "{}", self.width())?,
        }
        match pattern {
            Some(name) => write!(f, " {name}"),
            None => Ok(()),
        }
    }
}

/// The line of a cell, or of something on a slide. Without a colour it is black.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct CellLine {
    pub style: LineStyle,
    pub color: Option<TextColor>,
}

/// As it is written, which is also how the trees of the corpus show it.
impl fmt::Debug for CellLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&Self::write(Some(*self)))
    }
}

impl CellLine {
    /// How thick it is, its pattern and its colour, each at most once and only if it is needed:
    /// `thin`, `2 dashed accent`. `Some(None)` for `none`, which is no line.
    pub fn read(text: &str) -> Option<Option<Self>> {
        if text == "none" {
            return Some(None);
        }
        let (mut weight, mut pattern, mut color) = (None, None, None);
        for word in text.split_whitespace() {
            let named = Pattern::NAMED.iter().find(|(_, name)| *name == word);
            let is_first = if let Some((own, _)) = named {
                pattern.replace(*own).is_none()
            } else if let Some(own) = Weight::read(word) {
                weight.replace(own).is_none()
            } else {
                color.replace(TextColor::read(word)?).is_none()
            };
            if !is_first {
                return None;
            }
        }
        if (weight, pattern, color) == (None, None, None) {
            return None;
        }
        let mut style = LineStyle::plain(pattern.unwrap_or_default());
        style.weight = weight.unwrap_or(style.weight);
        Some(Some(Self { style, color }))
    }

    /// What to fill for a line that starts at a place and goes to the right or down: the left,
    /// the top, the width and the height of each part.
    pub fn parts(self, (x, y): (f32, f32), length: f32, down: bool) -> Vec<[f32; 4]> {
        let width = self.style.width();
        let part = |from: f32, length: f32, off: f32, width: f32| {
            let across = off - width / 2.;
            if down {
                [x + across, y + from, width, length]
            } else {
                [x + from, y + across, length, width]
            }
        };
        // Two lines that meet have a whole corner.
        let whole = length + width;
        if self.style.pattern == Pattern::Double {
            let third = width / 3.;
            let each = [-third, third].map(|off| part(-width / 2., whole, off, third));
            return each.into();
        }
        let Some([on, off]) = self.style.pattern.lengths(width) else {
            return vec![part(-width / 2., whole, 0., width)];
        };
        // It starts and ends with a whole part.
        let count = ((length + off) / (on + off)).round().max(1.);
        let step = (length - on) / (count - 1.).max(1.);
        (0..count as usize)
            .map(|at| part(at as f32 * step, on.min(length), 0., width))
            .collect()
    }

    /// Its value in a group, without quotes.
    pub fn write(line: Option<Self>) -> String {
        match line {
            None => "none".into(),
            Some(Self { style, color: None }) => style.to_string(),
            Some(Self {
                style,
                color: Some(color),
            }) => format!("{style} {color}"),
        }
    }
}

/// The sides of a cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CellSide {
    All,
    Top,
    Right,
    Bottom,
    Left,
}

impl CellSide {
    pub const EACH: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "border",
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
        }
    }
}

/// How a cell looks, by what its row and the cell itself say.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellLook {
    /// What is said of its colour, which can be none. A header has one if nothing is said.
    pub fill: Option<Option<TextColor>>,
    pub color: Option<TextColor>,
    /// Whether its text is bold where nothing in it says so. That of a header is.
    pub bold: Option<bool>,
    /// For each side of [`CellSide::EACH`] what is said of it, which can be no line.
    pub lines: [Option<Option<CellLine>>; 4],
    pub vertical: Option<VerticalAlignment>,
}

impl CellLook {
    /// The colour of its words, which can be read on what is behind them. `dark` is the one for
    /// a light ground.
    pub fn ink(self, accent: [u8; 3], dark: [u8; 3]) -> Option<[u8; 3]> {
        let own = self.color.map(|color| color.with(accent));
        let on = self.fill.flatten().map(|fill| fill.with(accent));
        own.or(on.map(|on| if is_dark(on) { [0xff; 3] } else { dark }))
    }
}

impl CellLook {
    /// This look, with what the group of a cell or of a row says instead where it says something.
    pub(crate) fn with(mut self, group: Option<Node<'_>>) -> Self {
        let mut all = None;
        let mut lines = [None; 4];
        for token in group.into_iter().flat_map(Node::children) {
            match token.kind() {
                Kind::Fill(color) => self.fill = Some(color),
                Kind::Color(color) => self.color = color,
                Kind::Vertical(place) => self.vertical = Some(place),
                Kind::NotBold => self.bold = Some(false),
                Kind::Border(CellSide::All, line) => all = Some(line),
                Kind::Border(side, line) => {
                    let at = CellSide::EACH.iter().position(|each| *each == side);
                    lines[at.expect("one side")] = Some(line);
                }
                _ => {}
            }
        }
        for (own, line) in self.lines.iter_mut().zip(lines) {
            *own = line.or(all).or(*own);
        }
        self
    }
}
