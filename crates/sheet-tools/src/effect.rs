//! The answer to an edit: which results changed, and what is wrong now.

use folio_format::NumberFormat;
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    sync::Arc,
};

use sheet_core::{Book, Effect, Id, Shown, Trouble};

use crate::tools::records;

/// More changed results than this are only counted.
const SHOWN: usize = 30;

pub(crate) type Troubles = HashMap<(String, String), usize>;

/// Without the miscounts of the sections that the edit touched, which are said
/// by themselves.
pub(crate) fn describe(book: &Book, before: &Troubles, miscounted: &[Miscounted]) -> String {
    let mut text = String::new();
    let (results, typed): (Vec<Effect>, Vec<Effect>) = book
        .effects()
        .into_iter()
        .partition(|effect| effect.is_result);
    let answers = book.answers_of_another_length();
    if results.is_empty() && answers.is_empty() {
        text += "Done. No result changed";
        text += if typed.is_empty() {
            ".\n"
        } else {
            ", only what was typed.\n"
        };
    } else {
        text += "Done. Results that changed:\n";
        for (id, was, is) in answers {
            let name = book.section(id).map_or("", |section| &section.name);
            _ = writeln!(text, "{name}: {} -> {}", records(was), records(is));
        }
        // A few of each section, before many of one.
        let mut sections: Vec<(Id, usize)> = Vec::new();
        for effect in &results {
            match sections.iter_mut().find(|(id, _)| *id == effect.place.0) {
                Some((_, count)) => *count += 1,
                None => sections.push((effect.place.0, 1)),
            }
        }
        let each = (SHOWN / sections.len().max(1)).max(3);
        for (id, count) in sections {
            let of_section = results.iter().filter(|effect| effect.place.0 == id);
            for effect in of_section.take(each) {
                let shown = |text: &str| {
                    if text.is_empty() {
                        "empty".into()
                    } else {
                        short(text)
                    }
                };
                _ = writeln!(
                    text,
                    "{}: {} -> {}",
                    book.place_name(effect.place),
                    shown(&effect.before),
                    shown(&effect.after)
                );
            }
            if count > each {
                let name = book.section(id).map_or("", |section| &section.name);
                _ = writeln!(text, "and {} more in {name}", count - each);
            }
        }
    }
    let now = book.findings();
    let mut left: Troubles = before.clone();
    let mut new: BTreeMap<_, Vec<String>> = BTreeMap::new();
    let mut old = 0;
    for finding in now {
        let is_of = |miscounted: &Miscounted| finding.place.is_some_and(|p| p.0 == miscounted.id);
        if finding.trouble == Trouble::Miscounted && miscounted.iter().any(is_of) {
            continue;
        }
        let key = (finding.name.clone(), finding.message.clone());
        match left.get_mut(&key).filter(|count| **count > 0) {
            Some(count) => {
                *count -= 1;
                old += usize::from(finding.trouble.is_wrong());
            }
            None => new.entry(finding.trouble).or_default().push(format!(
                "{}: {}",
                finding.name,
                short(&finding.message)
            )),
        }
    }
    let wrong: Vec<_> = new
        .iter()
        .filter(|(trouble, _)| trouble.is_wrong())
        .collect();
    if !wrong.is_empty() {
        text += "\nWrong since this edit:\n";
        for line in wrong.iter().flat_map(|(_, lines)| *lines).take(SHOWN) {
            _ = writeln!(text, "- {line}");
        }
    }
    let known: Vec<_> = new
        .iter()
        .filter(|(trouble, _)| !trouble.is_wrong())
        .collect();
    if !known.is_empty() {
        text += "\nGood to know:\n";
        for line in known.iter().flat_map(|(_, lines)| *lines).take(5) {
            _ = writeln!(text, "- {line}");
        }
    }
    if old > 0 {
        let are = if old == 1 { " is" } else { "s are" };
        _ = writeln!(
            text,
            "\n{old} earlier problem{are} still there; `check` lists them all."
        );
    }
    text
}

/// Rows, columns or records of a section that its text does not count right.
pub(crate) struct Miscounted {
    pub id: Id,
    /// The text of the section.
    pub text: Arc<str>,
    pub line: String,
}

pub(crate) fn miscounted(book: &mut Book) -> Vec<Miscounted> {
    let findings = book.findings().into_iter();
    let findings = findings.filter(|finding| finding.trouble == Trouble::Miscounted);
    findings
        .filter_map(|finding| {
            let (id, _) = finding.place?;
            let (tab, block) = book.doc().place(id)?;
            Some(Miscounted {
                id,
                text: book.block_text(tab, block).ok()?,
                line: format!("- {}: {}\n", finding.name, short(&finding.message)),
            })
        })
        .collect()
}

/// What a cell shows, with its numbers as a file has them. An assistant that saw
/// `1.250` could write that back as 1.25.
pub(crate) fn plain_shown(book: &Book, (id, row, column): (Id, u32, u32)) -> Shown {
    book.shown_with(id, row, column, NumberFormat::ENGLISH)
}

/// A text on one line, and not all of a long one.
pub fn short(text: &str) -> String {
    let text = text.replace('\n', " \\n ");
    if text.chars().count() <= 200 {
        return text;
    }
    let start: String = text.chars().take(200).collect();
    format!("{start}…")
}
