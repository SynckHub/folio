//! The texts of a tab, and how a text is kept between two `:::` lines.

use crate::{look::Look, section::start_of};

/// Words of a tab, between `::: text Name` and `:::`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub name: String,
    /// Folio Text.
    pub text: String,
    pub unknown: Vec<String>,
}

impl Text {
    pub(crate) fn parse(name: &str, options: &Look, lines: &[&str]) -> Self {
        Self {
            name: name.into(),
            text: read_lines(lines),
            unknown: options.unknown().to_vec(),
        }
    }

    pub(crate) fn write(&self) -> Vec<String> {
        let mut lines = vec![start_of(
            "text",
            &self.name,
            &Look::default(),
            &self.unknown,
        )];
        lines.extend(written_lines(&self.text));
        lines.push(":::".into());
        lines
    }
}

/// The text that some lines of a section are.
pub(crate) fn read_lines(lines: &[&str]) -> String {
    let lines: Vec<String> = lines.iter().map(|line| unescaped(line)).collect();
    lines.join("\n")
}

/// The lines of a text in a section. An empty one has none.
pub(crate) fn written_lines(text: &str) -> impl Iterator<Item = String> {
    let lines = (!text.is_empty()).then(|| text.split('\n').map(escaped));
    lines.into_iter().flatten()
}

/// Where the `:::` of a line starts that has nothing but backslashes before it.
fn colons(line: &str) -> Option<usize> {
    let start = line.len() - line.trim_start().len();
    let rest = line[start..].trim_start_matches('\\');
    rest.starts_with(":::").then_some(start)
}

/// `:::` would end the section, so it has one more backslash in the file. Also
/// in code: a section has to end without knowing what Folio Text is.
fn escaped(line: &str) -> String {
    match colons(line) {
        Some(at) => format!("{}\\{}", &line[..at], &line[at..]),
        None => line.into(),
    }
}

fn unescaped(line: &str) -> String {
    match colons(line) {
        Some(at) if line[at..].starts_with('\\') => format!("{}{}", &line[..at], &line[at + 1..]),
        _ => line.into(),
    }
}

/// Where the characters of a text are in the file.
pub struct Written {
    /// Where each line starts in the text and in the file, how long it is, and where it has a
    /// backslash that the text does not have.
    lines: Vec<(usize, usize, usize, Option<usize>)>,
}

impl Written {
    /// `section` is what the file has for the section that says these words, from `start` on.
    pub fn new(section: &str, start: usize, words: &str) -> Self {
        let count = section.split_inclusive('\n').count();
        let words = words.split('\n').collect::<Vec<_>>();
        // They are the last lines before the end of the section.
        let first = count.saturating_sub(1 + words.len());
        let mut at = start;
        let starts = section.split_inclusive('\n').map(|line| {
            at += line.len();
            at - line.len()
        });
        let mut there = 0;
        let lines = starts.skip(first).zip(words).map(|(start, line)| {
            let from = there;
            there += line.len() + 1;
            (from, start, line.len(), colons(line))
        });
        Self {
            lines: lines.collect(),
        }
    }

    pub fn to_file(&self, at: usize) -> Option<usize> {
        let line = self.lines.iter().rev().find(|line| line.0 <= at)?;
        let (from, start, len, more) = *line;
        let within = at - from;
        let more = more.is_some_and(|more| within > more);
        (within <= len).then(|| start + within + usize::from(more))
    }

    pub fn from_file(&self, at: usize) -> Option<usize> {
        let line = self.lines.iter().rev().find(|line| line.1 <= at)?;
        let (from, start, len, more) = *line;
        let within = at - start;
        let within = within - usize::from(more.is_some_and(|more| within > more));
        (within <= len).then(|| from + within)
    }
}

/// The new lines of a text and of the end of its section, with the bytes of those
/// that say the same at the start and at the end.
pub(crate) fn respell<'a>(earlier: &[&'a str], new: &[&'a str]) -> Vec<&'a str> {
    // The ends of lines are the ones that were there, and the last can have none.
    let says = |line: &str| match line.trim() {
        ":::" => ":::".to_owned(),
        "---" => "---".into(),
        _ => line.trim_end_matches(['\r', '\n']).into(),
    };
    let same = |(old, new): (&&str, &&str)| says(old) == says(new);
    let start = earlier.iter().zip(new).take_while(|p| same(*p)).count();
    let left = earlier.len().min(new.len()) - start;
    let ends = earlier.iter().rev().zip(new.iter().rev());
    let end = ends.take(left).take_while(|p| same(*p)).count();
    [
        &earlier[..start],
        &new[start..new.len() - end],
        &earlier[earlier.len() - end..],
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::Written;
    use crate::{Part, Section, Tab, Text, respell};

    #[test]
    fn a_text_is_kept_as_it_is() {
        let text = "::: text Notes\n# Alder  \n\n  - £1,500 ---\n---\n? Why\n```\n\\::: grid X\n  \\\\:::\n\n:::\n";
        for text in [text.to_owned(), text.replace('\n', "\r\n")] {
            let tab = Tab::parse(&text);
            assert_eq!(tab.text(), text);
            let section = tab.sections().next().unwrap();
            let Section::Text(read) = section else {
                panic!("{tab:?}")
            };
            assert_eq!(read.name, "Notes");
            assert_eq!(
                read.text,
                "# Alder  \n\n  - £1,500 ---\n---\n? Why\n```\n::: grid X\n  \\:::\n"
            );
            let newline = if text.contains('\r') { "\r\n" } else { "\n" };
            assert_eq!(section.write(newline), text);
        }
    }

    #[test]
    fn a_text_keeps_the_bytes_that_did_not_change() {
        let earlier = "::: text  Notes\r\none\ntwo\r\nthree\r\n:::";
        let new = "::: text Notes\r\none\r\n2\r\n2b\r\nthree\r\n:::\r\n";
        let kept = earlier.replace("two\r\n", "2\r\n2b\r\n");
        assert_eq!(respell(earlier, new, false), kept);
        let renamed = new.replace("Notes", "Terms");
        assert_eq!(
            respell(earlier, &renamed, false),
            kept.replace("text  Notes", "text Terms")
        );
    }

    #[test]
    fn each_character_has_its_place_in_the_file() {
        let words = "One\n::: two\n\nthree";
        for newline in ["\n", "\r\n"] {
            let section = Section::Text(Text {
                name: "T".into(),
                text: words.into(),
                ..Default::default()
            });
            let whole = "before\n".to_owned() + &section.write(newline);
            let places = Written::new(&whole[7..], 7, words);
            for (at, c) in words.char_indices().filter(|(_, c)| *c != '\n') {
                let there = places.to_file(at).unwrap();
                let there = if at == 4 { there + 1 } else { there };
                assert!(whole[there..].starts_with(c), "{at}");
                assert_eq!(places.from_file(there), Some(at));
            }
            assert_eq!(places.from_file(3), None);
            assert_eq!(
                places.to_file(words.len()),
                Some(whole.len() - 3 - 2 * newline.len())
            );
        }
    }

    #[test]
    fn words_outside_of_the_sections_stay_as_they_are() {
        let text = "\n\n# Loose\n\n- one\n\n::: text A\n:::\nmore\n:::\n\n";
        let tab = Tab::parse(text);
        assert_eq!(tab.text(), text);
        let parts: Vec<(char, &str)> = tab
            .parts
            .iter()
            .map(|part| match part {
                Part::Space(text) => ('s', &**text),
                Part::Section(_, text) => ('x', &**text),
                Part::Broken(text, _) => ('b', &**text),
            })
            .collect();
        assert_eq!(
            parts,
            [
                ('s', "\n\n"),
                ('b', "# Loose\n\n- one\n"),
                ('s', "\n"),
                ('x', "::: text A\n:::\n"),
                ('b', "more\n:::\n"),
                ('s', "\n")
            ]
        );
        let lines: Vec<usize> = tab.problems().map(|problem| problem.line).collect();
        assert_eq!(lines, [3, 9]);
    }

    proptest::proptest! {
        #[test]
        fn any_text_is_read_as_it_was_written(text in "([:\\\\`?# \t|a-]{0,6}\n){0,5}[:\\\\`?# a-]{0,5}") {
            let section = Section::Text(Text { name: "T".into(), text, ..Default::default() });
            let written = section.write("\n") + "::: text After\n:::\n";
            let tab = Tab::parse(&written);
            proptest::prop_assert_eq!(tab.sections().next(), Some(&section));
            proptest::prop_assert_eq!(tab.parts.len(), 2);
        }
    }
}
