//! Whether words are really in a document.

use std::collections::HashMap;

use unicode_normalization::{UnicodeNormalization as _, char::is_combining_mark};

use crate::Text;

/// Longer than a page. Nobody checks more than that as one quote.
const MAX_QUOTE: usize = 10_000;
/// How many lines at the top and at the foot of a page may stand on every page.
const RUNNING_LINES: usize = 3;

/// A hyphen between letters where a line ends: it may be a part of the word or not.
const SOFT: char = '\u{fdd0}';
/// Another dash where a line ends: there may be a space after it or not.
const HARD: char = '\u{fdd1}';
/// The end of a line in a script without spaces: there may be a space or not.
const OPEN: char = '\u{fdd2}';

/// Where a quote is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Place {
    /// Where it starts. The first page is 1.
    pub page: u32,
}

/// Where the words of `quote` are in the document: on this `page` if they are
/// there, or else on the first page that has them.
///
/// Only what copying changes may differ: white space and line ends, a hyphen
/// at the end of a line, the shape of quotes and dashes, ligatures, invisible
/// characters and how accents are written. A quote may go on over a page
/// break, without the header and the footer there. It is not found inside a
/// longer word or number.
pub fn find(text: &Text, quote: &str, page: Option<u32>) -> Option<Place> {
    let quote = Flat::new([quote]).chars;
    if quote.len() > MAX_QUOTE || !quote.iter().any(|c| c.is_alphanumeric()) {
        return None;
    }
    let whole = Flat::new(text.pages.iter().map(String::as_str));
    whole.find(&quote, page).or_else(|| {
        let bodies = bodies(&text.pages)?;
        Flat::new(bodies.iter().map(String::as_str)).find(&quote, page)
    })
}

/// The passage with most of the words of a quote that is not in the document,
/// for whoever wrote it to correct it. `None` if nothing is near.
pub fn closest(text: &Text, quote: &str) -> Option<(Place, String)> {
    let plain = |word: &str| -> String {
        let letters = word.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let mut wanted: HashMap<String, i64> = HashMap::new();
    let mut length = 0;
    let words = quote.split_whitespace().take(MAX_QUOTE).map(plain);
    for word in words.filter(|word| !word.is_empty()) {
        *wanted.entry(word).or_default() += 1;
        length += 1;
    }
    if length == 0 {
        return None;
    }
    let mut best = (0, 0, 0, 0);
    for (page, of_page) in text.pages.iter().enumerate() {
        let words: Vec<(usize, &str)> = of_page
            .split_whitespace()
            .map(|word| (word.as_ptr() as usize - of_page.as_ptr() as usize, word))
            .collect();
        let known: Vec<String> = words.iter().map(|(_, word)| plain(word)).collect();
        // The words of the quote that are not in the passage, as it moves on.
        let mut left = wanted.clone();
        let mut same = 0;
        for (index, word) in known.iter().enumerate() {
            if let Some(count) = left.get_mut(word) {
                same += i64::from(*count > 0);
                *count -= 1;
            }
            if index >= length
                && let Some(count) = left.get_mut(&known[index - length])
            {
                *count += 1;
                same -= i64::from(*count > 0);
            }
            // The last of the same is the one that begins with a word of the quote.
            if same >= best.0 {
                let first = words[(index + 1).saturating_sub(length)].0;
                best = (same, page, first, words[index].0 + words[index].1.len());
            }
        }
    }
    let (same, page, first, last) = best;
    let is_near = same >= 2 && same * 2 >= length as i64;
    is_near.then(|| {
        let passage = text.pages[page][first..last].split_whitespace();
        let page = page as u32 + 1;
        (Place { page }, passage.collect::<Vec<_>>().join(" "))
    })
}

/// Text in one line, in the form in which it is compared.
struct Flat {
    chars: Vec<char>,
    /// Where each page starts.
    starts: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Gap {
    None,
    Space,
    Line,
}

impl Flat {
    fn new<'a>(pages: impl IntoIterator<Item = &'a str>) -> Self {
        let mut flat = Self {
            chars: Vec::new(),
            starts: Vec::new(),
        };
        // Whether the last character may only show that its word goes on.
        let mut hyphen = false;
        let mut invisible_hyphen = false;
        for page in pages {
            let mut gap = if flat.starts.is_empty() {
                Gap::None
            } else {
                Gap::Line
            };
            let mut started = false;
            for c in page.nfc() {
                if is_line_end(c) {
                    gap = Gap::Line;
                    continue;
                }
                if c.is_whitespace() {
                    gap = if gap == Gap::Line { gap } else { Gap::Space };
                    continue;
                }
                if c == '\u{ad}' {
                    invisible_hyphen = true;
                    continue;
                }
                if is_invisible(c) {
                    continue;
                }
                flat.gap(gap, c, hyphen, invisible_hyphen);
                if !started {
                    started = true;
                    flat.starts.push(flat.chars.len());
                }
                match ligature(c) {
                    Some(letters) => flat.chars.extend(letters.chars()),
                    None => flat.chars.push(same_shape(c)),
                }
                gap = Gap::None;
                hyphen = matches!(c, '-' | '\u{2010}');
                invisible_hyphen = false;
            }
            if !started {
                flat.starts.push(flat.chars.len());
            }
        }
        flat
    }

    /// Writes what stands between the last character and the `next`.
    fn gap(&mut self, gap: Gap, next: char, hyphen: bool, invisible_hyphen: bool) {
        let Some(&last) = self.chars.last() else {
            return;
        };
        let line = gap == Gap::Line;
        if line && last == '-' {
            let before = self.chars.iter().rev().nth(1).copied().unwrap_or(' ');
            let divides = hyphen && divides_word(before, next);
            *self.chars.last_mut().unwrap() = if divides { SOFT } else { HARD };
        } else if line && invisible_hyphen {
            self.chars.push(SOFT);
        } else if line && has_no_spaces(last) && has_no_spaces(next) {
            self.chars.push(OPEN);
        } else if gap != Gap::None {
            self.chars.push(' ');
        }
    }

    fn page(&self, at: usize) -> usize {
        self.starts.partition_point(|start| *start <= at).max(1)
    }

    fn find(&self, quote: &[char], page: Option<u32>) -> Option<Place> {
        let mut first = None;
        for start in 0..self.chars.len() {
            let Some(end) = self.matches(start, quote) else {
                continue;
            };
            let place = Place {
                page: self.page(start) as u32,
            };
            let last = self.page(end - 1) as u32;
            if page.is_none_or(|page| (place.page..=last).contains(&page)) {
                return Some(place);
            }
            first = first.or(Some(place));
        }
        first
    }

    /// Where the quote ends if it starts here.
    fn matches(&self, start: usize, quote: &[char]) -> Option<usize> {
        let text = &self.chars;
        if matches!(text[start], SOFT | OPEN) {
            return None;
        }
        let (mut at, mut of) = (start, 0);
        while let Some(&asked) = quote.get(of) {
            let there = *text.get(at)?;
            // A space after a dash that ends a line in the other one.
            let after = |chars: &[char], at: usize| at + usize::from(chars.get(at) == Some(&' '));
            match (there, asked) {
                _ if there == asked => (at, of) = (at + 1, of + 1),
                (SOFT | HARD, '-') => (at, of) = (at + 1, after(quote, of + 1)),
                ('-', SOFT | HARD) => (at, of) = (after(text, at + 1), of + 1),
                (SOFT, HARD) | (HARD, SOFT) | (OPEN, ' ') | (' ', OPEN) => {
                    (at, of) = (at + 1, of + 1);
                }
                (SOFT | OPEN, _) => at += 1,
                (_, SOFT | OPEN) => of += 1,
                _ => return None,
            }
        }
        let before = |back: usize| Some(text[start.checked_sub(back)?]);
        let after = |on: usize| text.get(at + on).copied();
        let is_whole = !goes_on(quote[0], before(1), before(2))
            && !goes_on(quote[quote.len() - 1], after(0), after(1));
        is_whole.then_some(at)
    }
}

/// Whether a word or a number at the edge of a quote is longer in the text,
/// where `next` and then `second` stand outside of it.
fn goes_on(edge: char, next: Option<char>, second: Option<char>) -> bool {
    let Some(next) = next else {
        return false;
    };
    if is_combining_mark(next) {
        return true;
    }
    let is_letter = |c: char| c.is_alphabetic() && !has_no_spaces(c);
    if edge.is_numeric() {
        let is_digit = |c: Option<char>| c.is_some_and(char::is_numeric);
        return next.is_numeric() || matches!(next, '.' | ',' | '\'') && is_digit(second);
    }
    is_letter(edge) && (is_letter(next) || next == SOFT)
}

fn divides_word(before: char, next: char) -> bool {
    before.is_alphabetic()
        && next.is_alphabetic()
        && !(before.is_lowercase() && next.is_uppercase())
}

fn is_line_end(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Characters that take no space and say nothing about the words.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'
    )
}

fn ligature(c: char) -> Option<&'static str> {
    Some(match c {
        'ﬀ' => "ff",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬅ' | 'ﬆ' => "st",
        _ => return None,
    })
}

fn same_shape(c: char) -> char {
    match c {
        '‘' | '’' | '‚' | '‛' => '\'',
        '“' | '”' | '„' | '‟' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        SOFT | HARD | OPEN => char::REPLACEMENT_CHARACTER,
        c => c,
    }
}

/// Chinese, Japanese, Thai, Lao, Burmese and Khmer do not divide words.
fn has_no_spaces(c: char) -> bool {
    matches!(
        c,
        '\u{0e00}'..='\u{0eff}'
            | '\u{1000}'..='\u{109f}'
            | '\u{1780}'..='\u{17ff}'
            | '\u{3000}'..='\u{30ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ff9f}'
            | '\u{20000}'..='\u{323af}'
    )
}

/// The pages without their headers and footers, if they have any: the lines at
/// an edge that a page near it has too, but for a number that counts the pages.
fn bodies(pages: &[String]) -> Option<Vec<String>> {
    let pages: Vec<Vec<&str>> = pages
        .iter()
        .map(|page| {
            page.split(is_line_end)
                .filter(|line| !line.trim().is_empty())
                .collect()
        })
        .collect();
    let edge = |page: usize, foot: bool| {
        let lines = &pages[page];
        let line = move |index: usize| {
            let index = if foot { lines.len() - 1 - index } else { index };
            lines[index]
        };
        (0..lines.len().min(RUNNING_LINES)).map(line)
    };
    let running = |page: usize, foot: bool| {
        edge(page, foot)
            .take_while(|line| {
                let near = page.saturating_sub(2)..pages.len().min(page + 3);
                near.filter(|other| *other != page).any(|other| {
                    let on = other as i64 - page as i64;
                    edge(other, foot).any(|there| counts_on(line, there, on))
                })
            })
            .count()
    };
    let mut any = false;
    let bodies = (0..pages.len())
        .map(|page| {
            let lines = &pages[page];
            let top = running(page, false);
            let foot = running(page, true).min(lines.len() - top);
            any |= top + foot > 0;
            lines[top..lines.len() - foot].join("\n")
        })
        .collect();
    any.then_some(bodies)
}

/// Whether two lines are the same, but for numbers that are `on` more in the
/// second.
fn counts_on(first: &str, second: &str, on: i64) -> bool {
    let mut parts = [first, second].map(|line| {
        line.split_whitespace()
            .flat_map(|word| word.split_inclusive(|c: char| !c.is_ascii_digit()))
    });
    let [first, second] = &mut parts;
    loop {
        let (a, b) = match (first.next(), second.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) => (a, b),
            _ => return false,
        };
        let number = |part: &str| {
            let digits = part.trim_end_matches(|c: char| !c.is_ascii_digit());
            Some((digits.parse::<i64>().ok()?, part[digits.len()..].to_owned()))
        };
        let counts = || {
            let ((a, after_a), (b, after_b)) = (number(a)?, number(b)?);
            Some(b - a == on && after_a == after_b)
        };
        if a != b && counts() != Some(true) {
            return false;
        }
    }
}
