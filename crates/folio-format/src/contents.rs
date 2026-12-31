use std::collections::HashMap;

use crate::{
    Document, Evaluation, Fields, FormulaResult, Kind, Node, Number, RunKind, TextRole,
    commands::lead_end, document_clause_numbers,
};

/// Headings down to this level have a place in the table of contents.
pub(crate) const LEVELS: u8 = 3;

/// One line of the table of contents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentsEntry {
    /// The part it is in, by its place among those given.
    pub part: usize,
    /// Where its heading or clause starts in a document. In a sheet or a presentation, how many
    /// pages of it come before.
    pub start: usize,
    /// How deep it stands in the list, from zero.
    pub level: usize,
    /// Its clause number, as displayed.
    pub number: Option<String>,
    pub title: String,
}

impl Node<'_> {
    /// The text of a heading or clause on one line, without its children,
    /// with its field values filled in and `number` before it, and without its
    /// footnotes.
    pub fn title_text(self, values: &Fields, number: Option<&str>) -> String {
        let mut text = number.map_or_else(String::new, |number| format!("{number} "));
        let origin = self.span().start;
        let end = lead_end(self);
        let mut note = origin;
        let mut fields = self
            .descendants()
            .take_while(|node| node.span().start < end)
            .filter(|node| {
                if node.kind() == Kind::Footnote {
                    note = node.span().end;
                }
                node.span().start >= note && matches!(node.kind(), Kind::Field | Kind::Formula)
            })
            .peekable();
        let mut consumed = origin;
        let mut evaluation = Evaluation::new(values);
        for run in self
            .visible_runs()
            .into_iter()
            .take_while(|run| run.source.start < end)
        {
            if let Some(field) = fields.next_if(|field| field.span().start <= run.source.start) {
                let name = field.child(Kind::FieldName).map(Node::text);
                let result = match name {
                    Some(name) => evaluation.field(name),
                    None => evaluation.inline(field.formula().unwrap().body),
                };
                match result {
                    FormulaResult::Filled(value) => text.push_str(&value),
                    FormulaResult::Unfilled => match name {
                        Some(name)
                            if values
                                .get(name)
                                .and_then(crate::FieldValue::formula)
                                .is_none() =>
                        {
                            text.extend(["[", name, "]"]);
                        }
                        _ => text.push_str(&FormulaResult::unfilled_label()),
                    },
                    FormulaResult::Error(_) => text.push_str(&FormulaResult::error_label()),
                }
                consumed = field.span().end;
            }
            let start = run.source.start.max(consumed);
            if let RunKind::Visible(style) = run.kind
                && style.role != TextRole::Footnote
                && start < run.source.end
            {
                text.push_str(&self.text()[start - origin..run.source.end - origin]);
            }
        }
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// What a table of contents says that it lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContentsLook {
    /// How many levels of headings.
    pub levels: u8,
    /// No sheets and no presentations.
    pub only_documents: bool,
}

impl Default for ContentsLook {
    fn default() -> Self {
        Self {
            levels: LEVELS,
            only_documents: false,
        }
    }
}

impl Document {
    /// The first contents line, with what it says.
    pub fn contents_line(&self) -> Option<(Node<'_>, ContentsLook)> {
        let line = self.blocks().find(|node| node.kind() == Kind::Contents)?;
        let mut look = ContentsLook::default();
        for word in line
            .child(Kind::Attributes)
            .into_iter()
            .flat_map(Node::children)
        {
            match word.kind() {
                Kind::Levels(levels) => look.levels = levels,
                Kind::OnlyDocuments => look.only_documents = true,
                _ => {}
            }
        }
        Some((line, look))
    }
}

/// A part of the folio, as a table of contents sees it.
#[derive(Clone, Copy)]
pub enum ContentsPart<'a> {
    Document(&'a Document),
    /// A part that is not listed. The clauses of a document count all the same.
    Unlisted(Option<&'a Document>),
    /// A sheet or a presentation, with the titles in it and how many of its pages come before
    /// each.
    Named(&'a str, &'a [(usize, String)]),
}

impl<'a> ContentsPart<'a> {
    fn document(self) -> Option<&'a Document> {
        match self {
            Self::Document(document) => Some(document),
            Self::Unlisted(document) => document,
            Self::Named(..) => None,
        }
    }
}

/// The table of contents: what comes after the folio's first contents line, as that line says.
/// `None` when no document has one.
pub fn contents(parts: &[ContentsPart<'_>], fields: &Fields) -> Option<Vec<ContentsEntry>> {
    let (from, look) = parts.iter().enumerate().find_map(|(index, part)| {
        let (line, look) = part.document()?.contents_line()?;
        Some(((index, line.span().end), look))
    })?;
    // The place of each document among all the parts.
    let documents = parts.iter().enumerate();
    let documents = documents.filter_map(|(index, part)| Some((index, part.document()?)));
    let (places, documents): (Vec<_>, Vec<_>) = documents.unzip();
    let mut entries = titles(documents.iter().copied(), fields);
    entries.retain_mut(|entry| {
        entry.part = places[entry.part];
        matches!(parts[entry.part], ContentsPart::Document(_))
            && (entry.part, entry.start) >= from
            && entry.level < usize::from(look.levels)
    });
    if !look.only_documents {
        for (index, part) in parts.iter().enumerate().skip(from.0) {
            let ContentsPart::Named(name, titles) = part else {
                continue;
            };
            let entry = |start, level, title: &str| ContentsEntry {
                part: index,
                start,
                level,
                number: None,
                title: title.to_owned(),
            };
            entries.push(entry(0, 0, name));
            if look.levels > 1 {
                entries.extend(titles.iter().map(|(page, title)| entry(*page, 1, title)));
            }
        }
        // Those of one part are in their order already.
        entries.sort_by_key(|entry| entry.part);
    }
    let top = entries.iter().map(|entry| entry.level).min().unwrap_or(0);
    for entry in &mut entries {
        entry.level -= top;
    }
    Some(entries)
}

/// Every heading and clause title of the folio, down to the third heading
/// level. A title is the text of an outermost clause that has something under
/// it and does not read as a sentence.
pub fn titles<'a>(
    documents: impl Iterator<Item = &'a Document> + Clone,
    fields: &Fields,
) -> Vec<ContentsEntry> {
    let numbers: HashMap<_, _> =
        document_clause_numbers(documents.clone(), &fields.numbering_style())
            .map(|(document, number)| {
                let literal = matches!(number.clause.number, Number::Literal(_));
                let start = number.clause.node.span().start;
                ((document, start), (number.display.into_owned(), literal))
            })
            .collect();
    let mut entries = Vec::new();
    for (index, document) in documents.enumerate() {
        for node in document.blocks() {
            let level = match node.kind() {
                Kind::Heading(level @ 1..=LEVELS) => usize::from(level) - 1,
                Kind::Clause if lead_end(node) < node.span().end => 0,
                _ => continue,
            };
            let start = node.span().start;
            let mut title = node.title_text(fields, None);
            let number = numbers.get(&(index, start)).map(|(number, literal)| {
                if *literal && let Some(rest) = title.strip_prefix(number.as_str()) {
                    title = rest.trim_start().to_owned();
                }
                number.clone()
            });
            let sentence = node.kind() == Kind::Clause && title.ends_with(['.', ':', ';', ',']);
            if title.is_empty() || sentence {
                continue;
            }
            entries.push(ContentsEntry {
                part: index,
                start,
                level,
                number,
                title,
            });
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(sources: &[&str], json: &str) -> Option<Vec<String>> {
        let documents: Vec<_> = sources.iter().map(|source| crate::parse(source)).collect();
        let fields = Fields::from_json(json.as_bytes()).unwrap();
        let parts: Vec<_> = documents.iter().map(ContentsPart::Document).collect();
        contents(&parts, &fields).map(lines)
    }

    fn lines(entries: Vec<ContentsEntry>) -> Vec<String> {
        let lines = entries.into_iter().map(|entry| {
            let number = entry.number.map_or_else(String::new, |n| format!("{n} "));
            format!("{}{number}{}", "  ".repeat(entry.level), entry.title)
        });
        lines.collect()
    }

    #[test]
    fn lists_the_parts_that_the_line_asks_for() {
        let slides = [(0, "Welcome".to_owned()), (2, "Prices".to_owned())];
        let made = |line: &str| {
            let first = crate::parse(&format!("{line}\n# One\n## Deep\n"));
            let [left_out, last] =
                ["#. Hidden\n   Text\n", "#. Shown\n   Text\n"].map(crate::parse);
            let parts = [
                ContentsPart::Named("Before", &[]),
                ContentsPart::Document(&first),
                ContentsPart::Named("Numbers", &[]),
                ContentsPart::Unlisted(Some(&left_out)),
                ContentsPart::Named("Deck", &slides),
                ContentsPart::Document(&last),
            ];
            contents(&parts, &Fields::default()).unwrap()
        };
        let all = made("[contents]");
        assert_eq!((all[5].part, all[5].start), (4, 2));
        assert_eq!(
            lines(all),
            [
                "One",
                "  Deep",
                "Numbers",
                "Deck",
                "  Welcome",
                "  Prices",
                "2. Shown"
            ]
        );
        assert_eq!(
            lines(made("[contents] {levels=1}")),
            ["One", "Numbers", "Deck", "2. Shown"]
        );
        assert_eq!(
            lines(made("[contents] {levels=2 only=documents}")),
            ["One", "  Deep", "2. Shown"]
        );
    }

    #[test]
    fn lists_headings_and_clause_titles_after_the_contents_line() {
        let main = "# Agreement\n[contents]\n\
            #. **Definitions** {#defs}\n   #. Price means {{price}}.\n\
            #. Sale to {{buyer}}\n   The Seller sells.\n\
            #. The Seller shall:\n   #. pay; and\n\
            #. This Agreement is final.\n\
            09. Notices\n    Written.\n\
            #. Nothing below\n\
            #### Too deep\n";
        assert_eq!(
            list(&[main, "# Schedule\n## Part *A*\n"], r#"{"price": "1"}"#).unwrap(),
            [
                "1. Definitions",
                "2. Sale to [buyer]",
                "09. Notices",
                "Schedule",
                "  Part A"
            ]
        );
    }

    #[test]
    fn the_shallowest_entry_starts_at_the_margin() {
        assert_eq!(
            list(&["[contents]\n## One\n### Two\n"], "{}").unwrap(),
            ["One", "  Two"]
        );
    }

    #[test]
    fn needs_a_contents_line_and_can_be_empty() {
        assert_eq!(list(&["# One\n"], "{}"), None);
        assert_eq!(list(&["# One\n[contents]"], "{}"), Some(vec![]));
        assert_eq!(list(&["- item\n  [contents]\n# One\n"], "{}"), None);
    }
}
