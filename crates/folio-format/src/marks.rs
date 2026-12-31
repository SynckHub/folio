//! The marks around words. Documents, slides and the cells of sheets have the same ones, in the
//! order of [`InlineStyle`] from the outside in.

use std::{
    cmp::Reverse,
    ops::{BitAnd, BitOr, BitOrAssign, Range, Sub},
};

pub use crate::{
    commands::InlineStyle,
    inline::{Mark, is_sign, marks_of_cell},
};

/// From the outside in. Nothing stands out within code, so it comes last.
pub(crate) const STYLES: [InlineStyle; 8] = [
    InlineStyle::Bold,
    InlineStyle::Italic,
    InlineStyle::Underline,
    InlineStyle::Strike,
    InlineStyle::Highlight,
    InlineStyle::Superscript,
    InlineStyle::Subscript,
    InlineStyle::Code,
];

/// How words stand out: any of the marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Emphasis(u8);

impl Emphasis {
    pub const NONE: Self = Self(0);
    pub const BOLD: Self = Self::of(InlineStyle::Bold);
    pub const ITALIC: Self = Self::of(InlineStyle::Italic);
    pub const UNDERLINE: Self = Self::of(InlineStyle::Underline);
    pub const STRIKE: Self = Self::of(InlineStyle::Strike);
    pub const HIGHLIGHT: Self = Self::of(InlineStyle::Highlight);
    pub const SUPERSCRIPT: Self = Self::of(InlineStyle::Superscript);
    pub const SUBSCRIPT: Self = Self::of(InlineStyle::Subscript);
    pub const CODE: Self = Self::of(InlineStyle::Code);
    pub const SCRIPTS: Self = Self(Self::SUPERSCRIPT.0 | Self::SUBSCRIPT.0);
    pub const ALL: Self = Self(255);
    /// Those that nobody sees on a space.
    const OF_LETTERS: Self = Self(Self::BOLD.0 | Self::ITALIC.0);
    /// Those that one sees on a space.
    const OF_SPACE: Self = Self(Self::UNDERLINE.0 | Self::STRIKE.0 | Self::HIGHLIGHT.0);

    pub const fn of(style: InlineStyle) -> Self {
        Self(1 << style as u8)
    }

    /// From the outside in.
    pub fn styles(self) -> impl DoubleEndedIterator<Item = InlineStyle> {
        let on = move |style: &InlineStyle| self.has(Self::of(*style));
        STYLES.into_iter().filter(on)
    }

    pub fn has(self, other: Self) -> bool {
        self & other == other
    }

    pub(crate) const fn minus(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }

    /// With what stands out within it. Letters are either raised or lowered.
    pub fn with(self, inner: Self) -> Self {
        match (inner & Self::SCRIPTS).is_none() {
            true => self | inner,
            false => (self - Self::SCRIPTS) | inner,
        }
    }

    /// Words with these marks around them.
    pub fn around(self, words: &str) -> String {
        self.styles().rev().fold(words.to_owned(), |words, style| {
            let sign = style.sign();
            format!("{sign}{words}{sign}")
        })
    }

    /// As a number, and back.
    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }
}

impl BitOr for Emphasis {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Emphasis {
    fn bitor_assign(&mut self, other: Self) {
        *self = *self | other;
    }
}

impl BitAnd for Emphasis {
    type Output = Self;
    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

impl Sub for Emphasis {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        self.minus(other)
    }
}

/// A part of a line, such as a letter: how it stands out, and whether it is a space.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub emphasis: Emphasis,
    pub is_space: bool,
}

/// Where the marks of a line go, those that start first and are longer before the others.
///
/// They never cross. The longer one is outside, and of those around the same words the first in
/// the order. Of two that would cross, the first in the order stays whole, unless a space between
/// words would lose its line or its color. None starts or ends at a space.
pub fn nest(parts: &[Part]) -> Vec<(Range<usize>, InlineStyle)> {
    let parts = settled(parts);
    let mut all = Vec::new();
    let mut at = 0;
    for stretch in parts.chunk_by(|a, b| a.emphasis.is_none() == b.emphasis.is_none()) {
        if !stretch[0].emphasis.is_none() {
            let (mut runs, lost) = without_crossings(stretch, STYLES);
            if lost > 0 {
                let mut order = STYLES;
                order.sort_by_key(|style| !Emphasis::OF_SPACE.has(Emphasis::of(*style)));
                let (others, less) = without_crossings(stretch, order);
                if less < lost {
                    runs = others;
                }
            }
            runs.sort_by_key(|(run, style)| (run.start, Reverse(run.end), *style as u8));
            let runs = runs.into_iter();
            all.extend(runs.map(|(run, style)| (at + run.start..at + run.end, style)));
        }
        at += stretch.len();
    }
    all
}

/// A space has what goes on over it. Bold and italic go on if both sides have them.
fn settled(parts: &[Part]) -> Vec<Part> {
    let mut parts = parts.to_vec();
    let mut before = Emphasis::NONE;
    let mut at = 0;
    while at < parts.len() {
        if !parts[at].is_space {
            before = parts[at].emphasis;
            at += 1;
            continue;
        }
        let spaces = parts[at..].iter().take_while(|part| part.is_space);
        let own = spaces
            .clone()
            .fold(Emphasis::ALL, |all, part| all & part.emphasis);
        let end = at + spaces.count();
        let after = parts.get(end).map_or(Emphasis::NONE, |part| part.emphasis);
        let emphasis = (own | Emphasis::OF_LETTERS) & before & after;
        for part in &mut parts[at..end] {
            part.emphasis = emphasis;
        }
        at = end;
    }
    parts
}

/// The runs of each style, where those that come first in `order` stay whole, and how many spaces
/// lose something that one sees.
fn without_crossings(
    parts: &[Part],
    order: [InlineStyle; 8],
) -> (Vec<(Range<usize>, InlineStyle)>, usize) {
    let mut runs: Vec<(Range<usize>, InlineStyle)> = Vec::new();
    let mut lost = 0;
    for style in order {
        let one = Emphasis::of(style);
        let whole = runs.len();
        let mut start = 0;
        for same in parts.chunk_by(|a, b| a.emphasis.has(one) == b.emphasis.has(one)) {
            let run = start..start + same.len();
            start = run.end;
            if !same[0].emphasis.has(one) {
                continue;
            }
            let is_inside = |at: usize| run.start < at && at < run.end;
            let mut cuts = vec![run.start, run.end];
            for (other, _) in &runs[..whole] {
                // Code holds no marks.
                let is_code = style == InlineStyle::Code;
                let from = is_inside(other.start) && (is_code || run.end < other.end);
                let to = is_inside(other.end) && (is_code || other.start < run.start);
                cuts.extend(from.then_some(other.start));
                cuts.extend(to.then_some(other.end));
            }
            cuts.sort_unstable();
            cuts.dedup();
            for piece in cuts.windows(2) {
                let is_word = |at: &usize| !parts[*at].is_space;
                let first = (piece[0]..piece[1]).find(is_word);
                let last = (piece[0]..piece[1]).rfind(is_word);
                let kept = match (first, last) {
                    (Some(first), Some(last)) => first..last + 1,
                    _ => piece[0]..piece[0],
                };
                if Emphasis::OF_SPACE.has(one) {
                    lost += piece[1] - piece[0] - kept.len();
                }
                if !kept.is_empty() {
                    runs.push((kept, style));
                }
            }
        }
    }
    (runs, lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters with their marks: `b` for bold, `i`, `u`, `s`, `h` and `c` for the others.
    fn written(line: &[(&str, &str)]) -> String {
        let mut letters = Vec::new();
        for (words, has) in line {
            let emphasis = has.chars().fold(Emphasis::NONE, |all, c| {
                all | match c {
                    'b' => Emphasis::BOLD,
                    'i' => Emphasis::ITALIC,
                    'u' => Emphasis::UNDERLINE,
                    's' => Emphasis::STRIKE,
                    'h' => Emphasis::HIGHLIGHT,
                    'c' => Emphasis::CODE,
                    _ => unreachable!(),
                }
            });
            letters.extend(words.chars().map(|c| (c, emphasis)));
        }
        let parts: Vec<_> = letters
            .iter()
            .map(|(c, emphasis)| Part {
                emphasis: *emphasis,
                is_space: c.is_whitespace(),
            })
            .collect();
        let runs = nest(&parts);
        let mut out = String::new();
        for at in 0..=letters.len() {
            let ends = runs.iter().rev().filter(|(run, _)| run.end == at);
            out.extend(ends.map(|(_, style)| style.sign()));
            let starts = runs.iter().filter(|(run, _)| run.start == at);
            out.extend(starts.map(|(_, style)| style.sign()));
            out.extend(letters.get(at).map(|(c, _)| *c));
        }
        out
    }

    #[test]
    fn marks_have_one_order_and_never_cross() {
        for (line, expected) in [
            (&[("x", "hsuib")][..], "***__~~==x==~~__***"),
            (
                &[("This is ", "i"), ("very", "bi"), (" important", "i")],
                "*This is **very** important*",
            ),
            (
                &[("very", "bi"), (" important", "i")],
                "***very** important*",
            ),
            (
                &[("one ", "b"), ("two", "bi"), (" three", "i")],
                "**one *two*** *three*",
            ),
            (
                &[("one ", "i"), ("two", "bi"), (" three", "b")],
                "*one* ***two* three**",
            ),
            // The space between keeps its line.
            (
                &[("one ", "b"), ("two", "bu"), (" three", "u")],
                "**one** __**two** three__",
            ),
            (&[("word ", "b"), ("next", "")], "**word** next"),
            (&[("one", "b"), (" ", ""), ("two", "b")], "**one two**"),
            (&[("one", "u"), (" ", ""), ("two", "u")], "__one__ __two__"),
            (&[("a", "bc"), ("b", "c")], "**`a`**`b`"),
        ] {
            assert_eq!(written(line), expected);
        }
    }
}
