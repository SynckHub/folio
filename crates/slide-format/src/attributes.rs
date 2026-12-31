//! `{at=2,1 title="By month"}`: words in the order in which they are written.

use folio_format::{CellLine, Crop, Fade, Fill, Pattern, TextColor, read_words, write_word};

/// Each word keeps its spelling until it gets another value.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Attributes {
    words: Vec<Word>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Word {
    name: String,
    value: Option<String>,
    spelling: String,
}

impl Attributes {
    /// Reads `{…}`. `None` if it is not a group of words.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let inside = text.strip_prefix('{')?.strip_suffix('}')?;
        let words = read_words(inside)?.into_iter().map(|word| Word {
            name: word.name.into(),
            value: word.value.map(Into::into),
            spelling: inside[word.span].into(),
        });
        Some(Self {
            words: words.collect(),
        })
    }

    /// Splits a line into what stands before its last group, and the group.
    pub(crate) fn split(line: &str) -> Option<(&str, Self)> {
        let line = line.trim_end();
        if !line.ends_with('}') {
            return Some((line, Self::default()));
        }
        // A `{` can also stand between quotes.
        let mut from = 0;
        while let Some(at) = line[from..].find('{') {
            let at = from + at;
            if let Some(attributes) = Self::parse(&line[at..]) {
                return Some((line[..at].trim_end(), attributes));
            }
            from = at + 1;
        }
        None
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// What it says of `name`: the last one counts.
    pub fn get(&self, name: &str) -> Option<&str> {
        let word = self.words.iter().rev().find(|word| word.name == name)?;
        word.value.as_deref()
    }

    /// Whether the word is there, also without a value.
    pub fn has(&self, name: &str) -> bool {
        self.words.iter().any(|word| word.name == name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        let words = self.words.iter();
        words.map(|word| (word.name.as_str(), word.value.as_deref()))
    }

    pub fn set(&mut self, name: &str, value: Option<&str>) {
        if self.has(name) && self.get(name) == value {
            return;
        }
        let word = Word {
            name: name.into(),
            value: value.map(Into::into),
            spelling: value.map_or_else(|| name.into(), |value| write_word(name, value)),
        };
        let first = self.words.iter().position(|word| word.name == name);
        self.remove(name);
        self.words.insert(first.unwrap_or(self.words.len()), word);
    }

    pub fn remove(&mut self, name: &str) {
        self.words.retain(|word| word.name != name);
    }

    /// The words that `new` has and this has not, as they are written, and the names of those that
    /// it lost.
    pub(crate) fn difference(&self, new: &Self) -> (String, Vec<String>) {
        let mut seen: Vec<&str> = Vec::new();
        let mut words = Vec::new();
        for word in new.words.iter().rev() {
            if seen.contains(&&*word.name) {
                continue;
            }
            seen.push(&word.name);
            if !self.has(&word.name) || self.get(&word.name) != word.value.as_deref() {
                words.push(&*word.spelling);
            }
        }
        words.reverse();
        let mut less: Vec<String> = Vec::new();
        for word in &self.words {
            if !new.has(&word.name) && !less.contains(&word.name) {
                less.push(word.name.clone());
            }
        }
        (words.join(" "), less)
    }

    /// Takes what [`Self::difference`] gave. What cannot be read is left out.
    pub(crate) fn take(&mut self, words: &str, less: &[String]) {
        for name in less {
            self.remove(name);
        }
        for word in Self::read(words).words {
            if self.has(&word.name) && self.get(&word.name) == word.value.as_deref() {
                continue;
            }
            let first = self.words.iter().position(|own| own.name == word.name);
            self.remove(&word.name);
            self.words.insert(first.unwrap_or(self.words.len()), word);
        }
    }

    /// Words without the braces around them, all in one line.
    pub(crate) fn read(words: &str) -> Self {
        let is_line = !words.contains(['\n', '\r']);
        let words = is_line.then(|| Self::parse(&format!("{{{words}}}")));
        words.flatten().unwrap_or_default()
    }

    pub(crate) fn write(&self) -> String {
        let words: Vec<_> = self.words.iter().map(|word| &*word.spelling).collect();
        format!("{{{}}}", words.join(" "))
    }

    /// A place, from the top left corner, in squares.
    pub fn at(&self) -> Option<(f64, f64)> {
        place(self.get("at")?)
    }

    /// How wide and how high its box is, in squares.
    pub fn box_size(&self) -> Option<(f64, f64)> {
        pair(self.get("box")?, 'x').filter(|(width, height)| *width > 0. && *height > 0.)
    }

    /// Where a line ends that starts at `at`.
    pub fn to(&self) -> Option<(f64, f64)> {
        place(self.get("to")?)
    }

    /// What is on top of what, which is zero without it. Below zero it is behind the layout.
    pub fn layer(&self) -> i32 {
        self.get("layer").and_then(layer).unwrap_or(0)
    }

    /// A colour, where `accent` is the one of the presentation.
    pub fn color(&self, name: &str, accent: [u8; 3]) -> Option<[u8; 3]> {
        Some(TextColor::read(self.get(name)?)?.with(accent))
    }

    /// What is behind it, with the colour that it goes into.
    pub fn fill(&self, accent: [u8; 3]) -> Option<Fill> {
        let fade = self.get("fade").and_then(Fade::read);
        Some(Fill {
            color: self.color("fill", accent)?,
            opacity: self.opacity(),
            fade: fade.map(|fade| (fade.color.with(accent), fade.way)),
        })
    }

    /// Without a colour there is none that it goes into.
    pub fn set_fill(&mut self, color: &str, fade: Option<Fade>) {
        self.set("fill", Some(color));
        match fade {
            Some(fade) => self.set("fade", Some(&fade.to_string())),
            None => self.remove("fade"),
        }
    }

    /// How much of the colour behind it, or of a picture, is there. `transparency` is the rest.
    pub fn opacity(&self) -> f32 {
        1. - self.share("transparency").unwrap_or(0.) as f32 / 100.
    }

    /// The line around it, or that there is none.
    pub fn border(&self) -> Option<Option<CellLine>> {
        CellLine::read(self.get("border")?).filter(is_drawn)
    }

    /// What is cut away from a picture.
    pub fn crop(&self) -> Crop {
        self.get("crop").and_then(Crop::read).unwrap_or_default()
    }

    /// Whether a picture fills its room, and what is too much is not shown.
    pub fn covers(&self) -> bool {
        self.get("fit") == Some("cover")
    }

    /// The size of rounded corners in points.
    pub fn corner(&self) -> Option<f32> {
        points(self.get("corner")?, &SPACE)
    }

    /// What the words leave free around them.
    pub fn margin(&self) -> Option<Margin> {
        margin(self.get("margin")?)
    }

    /// From one line to the next, where 1 is the distance that lines have by themselves.
    pub fn line_spacing(&self) -> Option<f32> {
        points(self.get("line-spacing")?, &LINES)
    }

    /// What is free between two lines that somebody ended, in points.
    pub fn paragraph_spacing(&self) -> Option<f32> {
        points(self.get("paragraph-spacing")?, &SPACE)
    }

    /// How far it is turned to the right, in degrees.
    pub fn turn(&self) -> Option<f32> {
        points(self.get("turn")?, &TURN)
    }

    /// Whether it is mirrored from left to right, and from top to bottom.
    pub fn flips(&self) -> (bool, bool) {
        match self.get("flip") {
            Some("horizontal") => (true, false),
            Some("vertical") => (false, true),
            Some("both") => (true, true),
            _ => (false, false),
        }
    }

    pub fn set_flips(&mut self, flips: (bool, bool)) {
        match flips {
            (false, false) => self.remove("flip"),
            (true, false) => self.set("flip", Some("horizontal")),
            (false, true) => self.set("flip", Some("vertical")),
            (true, true) => self.set("flip", Some("both")),
        }
    }

    /// The size of the text in points.
    pub fn text_size(&self) -> Option<f64> {
        number(self.get("size")?).filter(|size| TEXT_SIZES.contains(size))
    }

    /// `width` or `height`, of 100.
    pub fn share(&self, name: &str) -> Option<f64> {
        let share = number(self.get(name)?.strip_suffix('%')?)?;
        (share > 0. && share <= 100.).then_some(share)
    }
}

/// Two lines side by side are for the cells of a table.
pub(crate) fn is_drawn(line: &Option<CellLine>) -> bool {
    line.is_none_or(|line| line.style.pattern != Pattern::Double)
}

/// What the words leave free around them, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Margin {
    /// On each side of the room that the form of the thing gives them.
    Around(f32),
    /// Between them and the edges of the box: above, on the right, below and on the left.
    Sides([f32; 4]),
}

pub(crate) fn margin(value: &str) -> Option<Margin> {
    let sides: Option<Vec<_>> = value.split(',').map(|side| points(side, &SPACE)).collect();
    match sides?[..] {
        [all] => Some(Margin::Around(all)),
        [top, right, bottom, left] => Some(Margin::Sides([top, right, bottom, left])),
        _ => None,
    }
}

type Range = std::ops::RangeInclusive<f64>;
pub(crate) const TEXT_SIZES: Range = 4. ..=200.;
pub(crate) const SPACE: Range = 0. ..=200.;
pub(crate) const LINES: Range = 0.5..=3.;
pub(crate) const TURN: Range = -360. ..=360.;

pub(crate) fn points(value: &str, range: &Range) -> Option<f32> {
    let value = number(value).filter(|value| range.contains(value))?;
    Some(value as f32)
}

pub(crate) fn number(text: &str) -> Option<f64> {
    let is_number = |c: char| c.is_ascii_digit() || c == '.' || c == '-';
    let number: f64 = text.chars().all(is_number).then(|| text.parse().ok())??;
    number.is_finite().then_some(number)
}

pub(crate) fn layer(value: &str) -> Option<i32> {
    value
        .parse()
        .ok()
        .filter(|layer| (-999..=999).contains(layer))
}

pub(crate) fn place(value: &str) -> Option<(f64, f64)> {
    pair(value, ',')
}

fn pair(text: &str, between: char) -> Option<(f64, f64)> {
    let (first, second) = text.split_once(between)?;
    Some((number(first)?, number(second)?))
}
