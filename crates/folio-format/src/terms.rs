use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use crate::{Document, Fields, Kind, Node, RunKind, TextRole, commands::lead_end};

/// How many characters of the line to keep before and after a use.
const BEFORE: usize = 16;
const AFTER: usize = 40;

/// The defined terms of a folio, from its text alone.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Terms {
    /// In alphabetical order.
    pub terms: Vec<Term>,
    /// Capitalised phrases that read like terms but have no definition.
    pub undefined: Vec<Undefined>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Term {
    pub name: String,
    /// At least one. More than one is a mistake.
    pub definitions: Vec<Definition>,
    pub uses: Vec<TermUse>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Definition {
    /// The document it is in, by its place in the folio.
    pub document: usize,
    /// The term between its quotes.
    pub range: Range<usize>,
    /// The number of the clause it is in, as displayed.
    pub clause: Option<String>,
    /// Counted from one.
    pub line: usize,
    /// The line that holds it, with field values filled in.
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TermUse {
    pub document: usize,
    pub range: Range<usize>,
    pub clause: Option<String>,
    /// Counted from one.
    pub line: usize,
    /// The words around it, and where it is among them.
    pub excerpt: String,
    pub highlight: Range<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Undefined {
    pub name: String,
    pub uses: Vec<TermUse>,
}

/// Find every definition, its uses, and the phrases that may lack one.
///
/// A definition is a bold phrase in double quotes, with the quotes inside or
/// just outside the bold. Its uses are the same words anywhere in the folio,
/// also in the singular or plural. The longest term wins.
pub fn terms<'a>(documents: impl Iterator<Item = &'a Document> + Clone, fields: &Fields) -> Terms {
    let lines = lines(documents, fields);
    let mut terms = BTreeMap::<(String, String), Term>::new();
    for line in &lines {
        for (name, range) in &line.definitions {
            terms
                .entry((name.to_lowercase(), name.clone()))
                .or_insert_with(|| Term {
                    name: name.clone(),
                    definitions: Vec::new(),
                    uses: Vec::new(),
                })
                .definitions
                .push(Definition {
                    document: line.document,
                    range: line.source(range),
                    clause: line.clause.clone(),
                    line: line.number,
                    text: line.node.title_text(fields, None),
                });
        }
    }
    let mut terms: Vec<_> = terms.into_values().collect();
    let matcher = Matcher::new(&terms);
    let mut undefined = BTreeMap::<String, Vec<TermUse>>::new();
    for line in &lines {
        let words = words(&line.text);
        let mut taken: Vec<_> = line
            .definitions
            .iter()
            .map(|(_, range)| range.clone())
            .collect();
        let mut end = 0;
        for word in &words {
            if word.start < end || line.defines(word) {
                continue;
            }
            if let Some((term, len)) = matcher.at(&line.text, word.start) {
                let range = word.start..word.start + len;
                end = range.end;
                terms[term].uses.push(line.term_use(&range));
                taken.push(range);
            }
        }
        if line.is_sentence() {
            for range in phrases(&line.text, &words, &taken) {
                undefined
                    .entry(line.text[range.clone()].to_owned())
                    .or_default()
                    .push(line.term_use(&range));
            }
        }
    }
    let known: HashSet<_> = lines
        .iter()
        .filter(|line| !line.is_sentence())
        .map(|line| line.text.trim())
        .collect();
    let undefined = undefined
        .into_iter()
        .filter(|(name, uses)| {
            uses.len() > 1
                && !known.contains(name.as_str())
                && !fields
                    .iter()
                    .filter_map(|(field, _)| fields.value(field))
                    .any(|value| value.contains(name.as_str()))
        })
        .map(|(name, uses)| Undefined { name, uses })
        .collect();
    Terms { terms, undefined }
}

/// The text of one source line, without markup.
struct Line<'a> {
    document: usize,
    node: Node<'a>,
    clause: Option<String>,
    number: usize,
    text: String,
    /// Where each stretch of `text` starts, here and in the source.
    map: Vec<(usize, usize)>,
    definitions: Vec<(String, Range<usize>)>,
}

/// Stands for a field, code or a note, which a term cannot cross.
const OPAQUE: char = '\u{fffc}';

fn lines<'a>(
    documents: impl Iterator<Item = &'a Document> + Clone,
    fields: &Fields,
) -> Vec<Line<'a>> {
    let numbers: HashMap<_, _> =
        crate::document_clause_numbers(documents.clone(), &fields.numbering_style())
            .map(|(document, number)| {
                let start = number.clause.node.span().start;
                ((document, start), number.display.into_owned())
            })
            .collect();
    let mut lines = Vec::new();
    for (index, document) in documents.enumerate() {
        let mut counted = 0;
        let mut number = 1;
        for root in document.blocks() {
            let mut clauses: Vec<(usize, Option<String>)> = Vec::new();
            for node in std::iter::once(root).chain(root.descendants()) {
                let span = node.span();
                match node.kind() {
                    Kind::Clause => {
                        clauses.retain(|(end, _)| *end > span.start);
                        clauses.push((span.end, numbers.get(&(index, span.start)).cloned()));
                    }
                    Kind::Heading(_)
                    | Kind::Paragraph
                    | Kind::Bullet
                    | Kind::Quote
                    | Kind::Cell
                    | Kind::HeaderCell
                    | Kind::Footnote => {}
                    _ => continue,
                }
                let clause = clauses
                    .iter()
                    .rfind(|(end, _)| *end > span.start)
                    .and_then(|(_, number)| number.clone());
                number += document.source()[counted..span.start].matches('\n').count();
                counted = span.start;
                lines.push(Line::new(index, node, clause, number));
            }
        }
    }
    lines
}

impl<'a> Line<'a> {
    fn new(document: usize, node: Node<'a>, clause: Option<String>, number: usize) -> Self {
        let end = lead_end(node);
        let origin = node.span().start;
        let mut line = Self {
            document,
            node,
            clause,
            number,
            text: String::new(),
            map: Vec::new(),
            definitions: Vec::new(),
        };
        let runs = if node.kind() == Kind::Footnote {
            node.note_runs()
        } else {
            node.visible_runs()
        };
        for run in runs.into_iter().take_while(|run| run.source.start < end) {
            let style = match run.kind {
                RunKind::Visible(style) => style,
                RunKind::Break => {
                    line.map.push((line.text.len(), run.source.start));
                    line.text.push(' ');
                    continue;
                }
                RunKind::Hidden => continue,
            };
            line.map.push((line.text.len(), run.source.start));
            if style.role == TextRole::Text && !style.code {
                let source = run.source.start - origin..run.source.end.min(end) - origin;
                line.text.push_str(&node.text()[source]);
            } else {
                line.text.push(OPAQUE);
            }
        }
        for bold in node
            .descendants()
            .take_while(|child| child.span().start < end)
            .filter(|child| child.kind() == Kind::Bold)
        {
            if let Some(range) = line.quoted(bold.span()) {
                let name = line.text[range.clone()].to_owned();
                line.definitions.push((name, range));
            }
        }
        line
    }

    /// The words between the quotes of a bold span, inside it or around it.
    fn quoted(&self, bold: Range<usize>) -> Option<Range<usize>> {
        let start = self.display(bold.start);
        let end = self.display(bold.end);
        let text = &self.text[start..end];
        let inside = text
            .strip_prefix(OPENING)
            .and_then(|text| text.strip_suffix(CLOSING));
        let name = match inside {
            Some(name) => name,
            None if self.text[..start].ends_with(OPENING)
                && self.text[end..].starts_with(CLOSING) =>
            {
                text
            }
            None => return None,
        };
        if name.trim() != name
            || !name.contains(char::is_alphabetic)
            || name.contains(OPENING)
            || name.contains(CLOSING)
            || name.contains(OPAQUE)
        {
            return None;
        }
        let start = start + text.find(name).expect("a part of the text");
        Some(start..start + name.len())
    }

    /// The first text position at or after a source offset.
    fn display(&self, offset: usize) -> usize {
        let index = self.map.partition_point(|(_, source)| *source < offset);
        let next = self.map.get(index).map_or(self.text.len(), |(at, _)| *at);
        match index.checked_sub(1).map(|index| self.map[index]) {
            Some((at, source)) => (at + offset - source).min(next),
            None => next,
        }
    }

    fn source(&self, range: &Range<usize>) -> Range<usize> {
        let at = |offset: usize| {
            let index = self.map.partition_point(|(at, _)| *at <= offset) - 1;
            let (at, source) = self.map[index];
            source + offset - at
        };
        // The last character decides the end, so closing markup stays out.
        let last = self.text[range.clone()]
            .chars()
            .next_back()
            .map_or(0, char::len_utf8);
        at(range.start)..at(range.end - last) + last
    }

    fn defines(&self, word: &Range<usize>) -> bool {
        self.definitions
            .iter()
            .any(|(_, range)| range.start <= word.start && word.start < range.end)
    }

    /// Titles, names and table cells have no closing punctuation.
    fn is_sentence(&self) -> bool {
        let text = self.text.trim_end();
        text.ends_with(['.', ':', ';', ',', '?']) || text.ends_with(" and") || text.ends_with(" or")
    }

    fn term_use(&self, range: &Range<usize>) -> TermUse {
        let visible = |text: &str| text.replace(OPAQUE, "…");
        let before = &self.text[..range.start];
        let cut = before
            .char_indices()
            .rev()
            .nth(BEFORE)
            .and_then(|(at, _)| Some(at + before[at..].find(' ')? + 1));
        let after = &self.text[range.end..];
        let end = after
            .char_indices()
            .nth(AFTER)
            .and_then(|(at, _)| after[..at].rfind(' '));
        let mut excerpt = visible(&before[cut.unwrap_or(0)..]).trim_start().to_owned();
        let start = excerpt.len();
        excerpt += &self.text[range.clone()];
        let highlight = start..excerpt.len();
        excerpt += visible(&after[..end.unwrap_or(after.len())]).trim_end();
        TermUse {
            document: self.document,
            range: self.source(range),
            clause: self.clause.clone(),
            line: self.number,
            excerpt,
            highlight,
        }
    }
}

const OPENING: [char; 4] = ['"', '“', '„', '«'];
const CLOSING: [char; 4] = ['"', '”', '“', '»'];

/// Words, with the hyphens and apostrophes inside them.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut start = None;
    while let Some((at, ch)) = chars.next() {
        let inside = ch.is_alphanumeric()
            || start.is_some()
                && matches!(ch, '-' | '\'' | '’')
                && chars.peek().is_some_and(|(_, next)| next.is_alphanumeric());
        match (inside, start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                words.push(from..at);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        words.push(from..text.len());
    }
    words
}

/// The terms and their singulars and plurals, by first word.
struct Matcher(HashMap<String, Vec<(String, usize)>>);

impl Matcher {
    fn new(terms: &[Term]) -> Self {
        let defined: HashSet<_> = terms.iter().map(|term| term.name.as_str()).collect();
        let mut words_by_first = HashMap::<String, Vec<(String, usize)>>::new();
        for (index, term) in terms.iter().enumerate() {
            let variants = [singular(&term.name), plural(&term.name)]
                .into_iter()
                .flatten()
                .filter(|variant| !defined.contains(variant.as_str()))
                .chain([term.name.clone()]);
            for variant in variants {
                words_by_first
                    .entry(first_word(&variant).to_owned())
                    .or_default()
                    .push((variant, index));
            }
        }
        for variants in words_by_first.values_mut() {
            variants.sort_by_key(|(variant, _)| std::cmp::Reverse(variant.len()));
        }
        Self(words_by_first)
    }

    /// The longest term that starts at a word, and its length.
    fn at(&self, text: &str, start: usize) -> Option<(usize, usize)> {
        let rest = &text[start..];
        self.0
            .get(first_word(rest))?
            .iter()
            .find(|(variant, _)| {
                rest.strip_prefix(variant.as_str())
                    .is_some_and(|after| !after.starts_with(char::is_alphanumeric))
            })
            .map(|(variant, term)| (*term, variant.len()))
    }
}

fn first_word(text: &str) -> &str {
    text.split(|ch: char| !ch.is_alphanumeric())
        .next()
        .unwrap_or_default()
}

fn plural(name: &str) -> Option<String> {
    let last = name.chars().next_back()?;
    if !last.is_lowercase() || last == 's' && !name.ends_with("ss") {
        return None;
    }
    Some(
        if let Some(stem) = name.strip_suffix('y')
            && !stem.ends_with(['a', 'e', 'i', 'o', 'u'])
        {
            format!("{stem}ies")
        } else if ["s", "x", "ch", "sh"].iter().any(|end| name.ends_with(end)) {
            format!("{name}es")
        } else {
            format!("{name}s")
        },
    )
}

fn singular(name: &str) -> Option<String> {
    if name.ends_with("ss") {
        return None;
    }
    if let Some(stem) = name.strip_suffix("ies") {
        return Some(format!("{stem}y"));
    }
    let stem = name.strip_suffix('s')?;
    let stem = stem
        .strip_suffix('e')
        .filter(|stem| ["s", "x", "ch", "sh"].iter().any(|end| stem.ends_with(end)))
        .unwrap_or(stem);
    Some(stem.to_owned())
}

/// Runs of two or more capitalised words inside a sentence, such as a term
/// would be written, outside the `taken` ranges.
fn phrases(text: &str, words: &[Range<usize>], taken: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut phrases = Vec::new();
    let mut run: Vec<Range<usize>> = Vec::new();
    // The first word of a sentence, after any number, is always capitalised.
    let mut opening = true;
    let mut end = 0;
    let mut finish = |run: &mut Vec<Range<usize>>, next: &str| {
        // An Act with its year is a citation.
        let year = next.len() == 4 && next.bytes().all(|byte| byte.is_ascii_digit());
        if run.len() > 1 && !year {
            phrases.push(run[0].start..run[run.len() - 1].end);
        }
        run.clear();
    };
    for word in words {
        let gap = &text[end..word.start];
        end = word.end;
        let word_text = &text[word.clone()];
        let numeric = word_text.starts_with(|ch: char| ch.is_ascii_digit());
        opening |= gap.contains(['.', ':', ';', '?', '!']);
        if gap != " " {
            finish(&mut run, "");
        }
        let term = taken
            .iter()
            .any(|range| range.start <= word.start && word.start < range.end);
        let capitalised =
            word_text.starts_with(char::is_uppercase) && word_text.contains(char::is_lowercase);
        if capitalised && !opening && !term {
            run.push(word.clone());
        } else {
            finish(&mut run, word_text);
        }
        opening &= numeric;
    }
    finish(&mut run, "");
    phrases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn find(sources: &[&str]) -> (Vec<Document>, Terms) {
        let documents: Vec<_> = sources.iter().map(|source| parse(source)).collect();
        let fields = Fields::from_json(br#"{"buyer": "Alder Basin Ltd"}"#).unwrap();
        let terms = terms(documents.iter(), &fields);
        // Every range names the words it claims, in the source.
        for term in &terms.terms {
            for definition in &term.definitions {
                let source = documents[definition.document].source();
                assert_eq!(&source[definition.range.clone()], term.name);
            }
        }
        (documents, terms)
    }

    fn counts(terms: &Terms) -> Vec<(&str, usize, usize)> {
        terms
            .terms
            .iter()
            .map(|term| (term.name.as_str(), term.definitions.len(), term.uses.len()))
            .collect()
    }

    #[test]
    fn a_definition_is_a_bold_phrase_in_double_quotes() {
        let (_, terms) = find(&["#. **\"Completion\"** means X.\n\
             #. \"**Sale Shares**\" means X.\n\
             #. **“Buyer”** means X.\n\
             #. **Seller** means X, \"Price\" means Y and **\"{{buyer}}\"** Z.\n\
             #. **\"\"** and **\" Space\"** and **\"1\"** and `**\"Code\"**`.\n"]);
        assert_eq!(
            counts(&terms),
            [("Buyer", 1, 0), ("Completion", 1, 0), ("Sale Shares", 1, 0)]
        );
    }

    #[test]
    fn uses_are_whole_words_and_the_longest_term_wins() {
        let (documents, terms) = find(&[
            "#. Terms\n   \
                #. **\"Completion\"** means the sale. **\"Completion Date\"** means {{buyer}}.\n   \
                #. **\"Sellers\"** means all.\n\
             #. Completion is on the Completion Date, not completion or Completions2.\n   \
                Each Seller’s **Comp**letion and `Completion`.\n",
            "Completion (the Sellers)\n",
        ]);
        assert_eq!(
            counts(&terms),
            [
                ("Completion", 1, 3),
                ("Completion Date", 1, 1),
                ("Sellers", 1, 2)
            ]
        );
        let uses = &terms.terms[0].uses;
        let source = documents[0].source();
        assert_eq!(&source[uses[1].range.clone()], "Comp**letion");
        assert_eq!(uses[0].clause.as_deref(), Some("2."));
        assert_eq!(uses[0].line, 4);
        assert_eq!(uses[0].excerpt, "Completion is on the Completion Date, not");
        assert_eq!(uses[1].excerpt, "Each Seller’s Completion and ….");
        assert_eq!(&uses[1].excerpt[uses[1].highlight.clone()], "Completion");
        assert_eq!(uses[2].document, 1);
        let definition = &terms.terms[1].definitions[0];
        assert_eq!(definition.clause.as_deref(), Some("1.1"));
        assert_eq!(
            definition.text,
            "\"Completion\" means the sale. \"Completion Date\" means Alder Basin Ltd."
        );
    }

    #[test]
    fn plurals_and_singulars_count_unless_they_are_terms() {
        let (_, terms) = find(&[
            "**\"Warranty\"** **\"Loss\"** **\"Party\"** **\"Parties\"** **\"Box\"**\n\
             The Warranties, a Warranty, the Losses, a Party, the Parties and Boxes.\n",
        ]);
        assert_eq!(
            counts(&terms),
            [
                ("Box", 1, 1),
                ("Loss", 1, 1),
                ("Parties", 1, 1),
                ("Party", 1, 1),
                ("Warranty", 1, 2)
            ]
        );
    }

    #[test]
    fn repeated_capitalised_phrases_may_lack_a_definition() {
        let (_, terms) = find(&["# Sale And Purchase\n\
             #. **\"Seller\"** means a person.\n\
             #. A Seller gives no Security Interest over the Seller Group Shares.\n\
             #. Every Security Interest ends. Some Other things end. Some Other things.\n\
             #. The Companies Act 2006 and the Companies Act 2006 apply to Alder Basin Ltd.\n\
             #. Alder Basin Ltd is at One Place; see the Sale And Purchase above.\n\
             #. See the Sale And Purchase above, and Alder Basin Ltd.\n"]);
        let found: Vec<_> = terms
            .undefined
            .iter()
            .map(|phrase| (phrase.name.as_str(), phrase.uses.len()))
            .collect();
        assert_eq!(found, [("Security Interest", 2)]);
    }

    #[test]
    fn a_repeated_definition_stays_one_term() {
        let (_, terms) = find(&[
            "**\"Buyer\"** means A.\n",
            "(the **\"Buyer\"**) The Buyer.\n",
        ]);
        assert_eq!(counts(&terms), [("Buyer", 2, 1)]);
    }
}
