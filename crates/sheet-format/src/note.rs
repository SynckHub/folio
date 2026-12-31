//! The text that an AI writes from sections: a question that starts with `?`,
//! and under a line `---` what was answered.

use crate::text::{self, read_lines, written_lines};

/// The line between the question and its text.
const DIVIDER: &str = "---";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    /// It can have several lines.
    pub question: String,
    /// Folio Text. Empty until somebody writes it.
    pub text: String,
}

impl Note {
    /// Whether the text of a report starts here.
    pub(crate) fn starts(line: &str) -> bool {
        line.trim_start().starts_with('?')
    }

    /// Reads the lines from the one with `?`, without the end of the section.
    pub(crate) fn parse(lines: &[&str]) -> Result<Self, String> {
        let is_divider = |line: &&str| line.trim() == DIVIDER;
        let end = lines.iter().position(is_divider);
        let asked: Vec<&str> = lines[..end.unwrap_or(lines.len())]
            .iter()
            .map(|line| line.trim_end())
            .collect();
        let asked = asked.join("\n");
        let asked = asked.trim_start();
        let asked = asked.strip_prefix('?').unwrap_or(asked);
        let text = end.map_or(&[][..], |end| &lines[end + 1..]);
        Ok(Self {
            question: check_note_question(asked)?,
            text: read_lines(text),
        })
    }

    pub(crate) fn write(&self) -> Vec<String> {
        let mut lines: Vec<String> = format!("? {}", self.question)
            .split('\n')
            .map(Into::into)
            .collect();
        if !self.text.is_empty() {
            lines.push(DIVIDER.into());
            lines.extend(written_lines(&self.text));
        }
        lines
    }
}

/// The question of a text, in its one spelling.
pub fn check_note_question(question: &str) -> Result<String, String> {
    let lines: Vec<&str> = question.trim().lines().map(str::trim_end).collect();
    let question = lines.join("\n");
    if question.is_empty() {
        return Err("a question is missing after the `?`".into());
    }
    if lines.iter().any(|line| line.trim() == DIVIDER) {
        return Err("a line `---` ends the question, and cannot be in it".into());
    }
    if lines
        .iter()
        .any(|line| line.trim_start().starts_with(":::"))
    {
        return Err("`:::` ends a section, and cannot be in it".into());
    }
    Ok(question)
}

/// The new lines of a report from its question on, with the bytes of those that
/// say the same at the start and at the end.
pub(crate) fn respell(earlier: &[&str], new: &[&str]) -> String {
    let is_divider = |line: &&str| line.trim() == DIVIDER;
    let split = |lines: &[&str]| {
        let divider = lines.iter().position(is_divider);
        let end = lines.iter().rposition(|line| line.trim() == ":::");
        divider.or(end).unwrap_or(lines.len())
    };
    let (old_question, old_rest) = earlier.split_at(split(earlier));
    let (question, rest) = new.split_at(split(new));
    let asked = |lines: &[&str]| {
        let lines: Vec<&str> = lines.iter().map(|line| line.trim_end()).collect();
        let asked = lines.join("\n");
        let asked = asked.trim().trim_start_matches('?').trim_start();
        asked.to_owned()
    };
    let question = match asked(old_question) == asked(question) {
        true => old_question,
        false => question,
    };
    [question, &text::respell(old_rest, rest)].concat().concat()
}

#[cfg(test)]
mod tests {
    use crate::{Note, Section, Tab, respell};

    fn note(text: &str) -> Note {
        let tab = Tab::parse(text);
        match tab.sections().next() {
            Some(Section::Report(report)) => report.note.clone().expect("a note"),
            _ => panic!("{tab:?}"),
        }
    }

    #[test]
    fn a_text_is_kept_as_it_is() {
        let text = "::: report Note\n? Who owes?\nSay it, from [Open].\n---\n\
                    # Alder  \n\n  - £1,500 ---\n---\n```\n\\::: grid X\n  \\\\:::\n\n:::\nafter";
        for text in [text.to_owned(), text.replace('\n', "\r\n")] {
            let tab = Tab::parse(&text);
            assert_eq!(tab.text(), text);
            let note = note(&text);
            assert_eq!(note.question, "Who owes?\nSay it, from [Open].");
            assert_eq!(
                note.text,
                "# Alder  \n\n  - £1,500 ---\n---\n```\n::: grid X\n  \\:::\n"
            );
            let newline = if text.contains('\r') { "\r\n" } else { "\n" };
            let section = tab.sections().next().unwrap();
            assert_eq!(section.write(newline) + "after", text);
        }
        let empty = "::: report Note\n?Who owes?\n\n---\n:::\n";
        let section = Tab::parse(empty).sections().next().cloned().unwrap();
        assert_eq!(section.write("\n"), "::: report Note\n? Who owes?\n:::\n");
    }

    #[test]
    fn a_text_keeps_the_bytes_that_did_not_change() {
        let earlier =
            "::: report  Note\r\n\r\n?Who  owes?  \r\n\r\n --- \r\none\ntwo\r\nthree\r\n:::";
        let new = "::: report Note\r\n? Who  owes?\r\n---\r\none\r\n2\r\n2b\r\nthree\r\n:::\r\n";
        assert_eq!(
            respell(earlier, new, false),
            earlier.replace("two\r\n", "2\r\n2b\r\n")
        );
        let asked = new.replace("owes?", "paid?");
        assert_eq!(
            respell(earlier, &asked, false),
            earlier
                .replace("two\r\n", "2\r\n2b\r\n")
                .replace("?Who  owes?  \r\n\r\n", "? Who  paid?\r\n")
        );
        let none = "::: report Note\r\n? Who  owes?\r\n:::\r\n";
        assert_eq!(
            respell(earlier, none, false),
            "::: report  Note\r\n\r\n?Who  owes?  \r\n\r\n:::"
        );
    }

    proptest::proptest! {
        #[test]
        fn any_text_is_read_as_it_was_written(text in "([:\\\\`# \t|a-]{0,6}\n){0,5}[:\\\\`# a-]{0,5}") {
            let note = Note { question: "Who? [A]".into(), text };
            let report = crate::Report {
                name: "R".into(),
                note: Some(note.clone()),
                ..Default::default()
            };
            let text = Section::Report(report.clone()).write("\n") + "after\n";
            let tab = Tab::parse(&text);
            proptest::prop_assert_eq!(tab.sections().next(), Some(&Section::Report(report)));
            proptest::prop_assert_eq!(tab.parts.len(), 2);
        }
    }
}
