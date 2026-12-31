//! Text that is there once for each record of a table: `::: for each seller in Sellers`, the
//! lines to repeat, with `[[seller.Name]]` where a column goes, and `:::`.
//!
//! What it means is the text without those two lines, with a copy of the lines between them for
//! each record. Paper, Word and everything else that a document becomes start from that text.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt,
    ops::Range,
};

use crate::{
    Boxed, ClauseCounter, ClauseNumber, Document, Kind, Node, NumberedLines, NumberingStyle,
    blocks::number,
    commands::{InlineStyle, literal},
    inline::horizontal,
    parse, reference_text,
    table::read_source,
    whole_clause_numbers,
};

/// What a table has now, as its cells show it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Records {
    /// The names of the columns.
    pub names: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Records {
    /// The column with this name, in capitals or not.
    pub fn column(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        self.names.iter().position(|own| own.to_lowercase() == name)
    }

    fn value(&self, row: usize, column: usize) -> &str {
        self.rows[row].get(column).map_or("", String::as_str)
    }
}

/// The records of every table that some documents repeat text for, by how they name it.
pub type Lists = HashMap<String, Records>;

/// The name of a record and the source of all of them, in what follows `:::`.
pub(crate) fn read(source: &str, span: Range<usize>) -> Option<(Range<usize>, Range<usize>)> {
    let mut at = span.start;
    let mut word = || {
        let blank = |c: char| matches!(c, ' ' | '\t');
        let rest = &source[at..span.end];
        let start = at + rest.len() - rest.trim_start_matches(blank).len();
        at = source[start..span.end]
            .find(blank)
            .map_or(span.end, |len| start + len);
        start..at
    };
    if &source[word()] != "for" || &source[word()] != "each" {
        return None;
    }
    let name = word();
    if !is_record(&source[name.clone()]) || &source[word()] != "in" {
        return None;
    }
    let from = &source[at..span.end];
    let text = from.trim_start_matches([' ', '\t']);
    let start = span.end - text.len();
    let from = start..start + text.trim_end_matches([' ', '\t']).len();
    read_source(&source[from.clone()])?;
    Some((name, from))
}

/// Whether a record can have this name, which is one word as those of the fields are.
fn is_record(name: &str) -> bool {
    !name.contains('.') && crate::field_name(name)
}

pub(crate) struct RecordValue {
    pub record: Range<usize>,
    pub column: Range<usize>,
    pub end: usize,
}

/// `[[seller.Name]]` at a place of a line.
pub(crate) fn value(source: &str, at: usize, limit: usize) -> Option<RecordValue> {
    let text = source[at..limit].strip_prefix("[[")?;
    let inside = &text[..text.find(['[', ']', '{', '}', '|', '\\'])?];
    let (record, column) = inside.split_once('.')?;
    let is_column = !column.is_empty() && column.trim_matches([' ', '\t']) == column;
    if !text[inside.len()..].starts_with("]]") || !is_record(record) || !is_column {
        return None;
    }
    let start = at + 2;
    let point = start + record.len();
    let end = start + inside.len();
    Some(RecordValue {
        record: start..point,
        column: point + 1..end,
        end: end + 2,
    })
}

/// The lines that are there once for each record.
#[derive(Clone, Copy, Debug)]
pub struct Repeated<'a> {
    pub start: Node<'a>,
    pub end: Node<'a>,
    /// What each record is called.
    pub name: &'a str,
    /// The place in the sheets that has them.
    pub from: &'a str,
}

impl Repeated<'_> {
    /// Without the lines that say so.
    pub fn body(&self) -> Range<usize> {
        self.start.span().end..self.end.span().start
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RepeatMistake {
    /// A line that starts with `:::` and says nothing that is known.
    NotRead,
    /// There is no `:::` after it, or not at the same indentation.
    NoEnd(String),
    /// The same of a box.
    BoxNoEnd,
    /// A `:::` without a start.
    NoStart,
    /// The sheets do not give its records, for this reason.
    NoRecords { from: String, reason: String },
    NoColumn {
        record: String,
        column: String,
        names: Vec<String>,
    },
    /// The value of a record that nothing there repeats.
    NotRepeated(String),
    /// One written as a field, or in a calculation.
    NotValue { name: String, written: String },
}

/// One sentence or two, which say what to write instead.
impl fmt::Display for RepeatMistake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRead => f.write_str(
                "This line starts with `:::` but is not understood. Write `::: for each seller \
                 in Sellers` with the name of a table and the lines to repeat, or `::: box` and \
                 the lines in it, then `:::` on a line of its own.",
            ),
            Self::NoEnd(from) => write!(
                f,
                "The repeat over `{from}` has no end. Write `:::` on a line of its own after the \
                 lines to repeat, with the same indentation. One repeat cannot stand inside \
                 another."
            ),
            Self::BoxNoEnd => f.write_str(
                "This box has no end. Write `:::` on a line of its own after the lines in it, \
                 with the same indentation. One box cannot stand inside another.",
            ),
            Self::NoStart => f.write_str(
                "This `:::` ends nothing. Remove it, or write `::: for each … in …` or `::: box` \
                 before it, with the same indentation.",
            ),
            Self::NoRecords { from, reason } => write!(f, "No records in `{from}`: {reason}"),
            Self::NoColumn {
                record,
                column,
                names,
            } => {
                let names: Vec<_> = names.iter().map(|name| format!("`{name}`")).collect();
                write!(
                    f,
                    "There is no column `{column}` for `[[{record}.{column}]]`. The columns are {}.",
                    names.join(", ")
                )
            }
            Self::NotRepeated(record) => write!(
                f,
                "`{record}` is no record here. Its values can only stand between `::: for each \
                 {record} in …` and `:::`."
            ),
            Self::NotValue { name, written } => write!(
                f,
                "`{written}` is not a value of the record. Write `[[{name}.Column]]`, with the \
                 name of a column of the table. What is calculated from it is a column of that \
                 table too."
            ),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepeatProblem {
    pub range: Range<usize>,
    pub mistake: RepeatMistake,
}

impl Document {
    /// Whether it says anything about records.
    pub fn has_repeats(&self) -> bool {
        self.source().contains(":::") || self.source().contains("[[")
    }

    /// The repeats that have an end, in order.
    pub fn repeats(&self) -> Vec<Repeated<'_>> {
        self.pairs().repeats
    }

    /// The boxes that have an end, in order.
    pub fn boxes(&self) -> Vec<Boxed<'_>> {
        self.pairs().boxes
    }

    /// The places in the sheets that its repeats name.
    pub fn record_sources(&self) -> BTreeSet<&str> {
        let repeats = self.repeats().into_iter();
        repeats.map(|repeat| repeat.from).collect()
    }

    fn pairs(&self) -> Pairs<'_> {
        let mut pairs = Pairs::default();
        if self.source().contains(":::") {
            pairs.find(self.blocks());
        }
        pairs
    }

    /// What is wrong with its repeats, with the records of each source or why there are none.
    pub fn repeat_problems(
        &self,
        records: impl Fn(&str) -> Result<Records, String>,
    ) -> Vec<RepeatProblem> {
        if !self.has_repeats() {
            return Vec::new();
        }
        let Pairs {
            repeats,
            mut problems,
            ..
        } = self.pairs();
        let mut add = |range, mistake| problems.push(RepeatProblem { range, mistake });
        let lists: Vec<_> = repeats.iter().map(|repeat| records(repeat.from)).collect();
        for (repeat, list) in repeats.iter().zip(&lists) {
            if let Err(reason) = list {
                let mistake = RepeatMistake::NoRecords {
                    from: repeat.from.to_owned(),
                    reason: reason.clone(),
                };
                add(repeat.start.span(), mistake);
            }
            let body = repeat.body();
            for (range, written) in not_values(&self.source()[body.clone()], repeat.name) {
                let mistake = RepeatMistake::NotValue {
                    name: repeat.name.to_owned(),
                    written,
                };
                add(body.start + range.start..body.start + range.end, mistake);
            }
        }
        for node in self.nodes() {
            match node.kind() {
                Kind::Paragraph if node.text().trim_start().starts_with(":::") => {
                    add(node.span(), RepeatMistake::NotRead);
                }
                Kind::RecordValue => {
                    let (record, column) = record_value(node);
                    let around = repeats.iter().zip(&lists).find(|(repeat, _)| {
                        repeat.name == record && repeat.body().contains(&node.span().start)
                    });
                    let mistake = match around {
                        None => RepeatMistake::NotRepeated(record.to_owned()),
                        Some((_, Ok(list))) if list.column(column).is_none() => {
                            RepeatMistake::NoColumn {
                                record: record.to_owned(),
                                column: column.to_owned(),
                                names: list.names.clone(),
                            }
                        }
                        Some(_) => continue,
                    };
                    add(node.span(), mistake);
                }
                _ => {}
            }
        }
        problems.sort_by_key(|problem| problem.range.start);
        problems
    }
}

/// The name of the record and that of the column.
pub fn record_value(node: Node<'_>) -> (&str, &str) {
    let text = |kind| node.child(kind).map_or("", Node::text);
    (text(Kind::RecordName), text(Kind::ColumnName))
}

/// The name of a record and the place that has them, in the line that starts a repeat.
pub fn repeat_head(node: Node<'_>) -> (&str, &str) {
    let text = |kind| node.child(kind).map_or("", Node::text);
    let from = read_source(text(Kind::Source)).unwrap_or_default();
    (text(Kind::RecordName), from)
}

/// What stands between a start and its `:::`, and the starts and ends that are alone.
#[derive(Default)]
struct Pairs<'a> {
    repeats: Vec<Repeated<'a>>,
    boxes: Vec<Boxed<'a>>,
    problems: Vec<RepeatProblem>,
}

impl<'a> Pairs<'a> {
    /// Pairs each end with the last start beside it, and goes on in what each block holds. A box
    /// can stand in a repeat and a repeat in a box, but neither in one of its kind.
    fn find(&mut self, beside: impl Iterator<Item = Node<'a>>) {
        let mut open: Vec<Node<'a>> = Vec::new();
        for node in beside {
            match node.kind() {
                kind @ (Kind::Repeat | Kind::Box) => {
                    self.leave(&mut open, kind);
                    open.push(node);
                }
                Kind::BlockEnd => match open.pop() {
                    Some(start) if start.kind() == Kind::Box => {
                        self.boxes.push(Boxed { start, end: node });
                    }
                    Some(start) => {
                        let (name, from) = repeat_head(start);
                        self.repeats.push(Repeated {
                            start,
                            end: node,
                            name,
                            from,
                        });
                    }
                    None => self.problems.push(RepeatProblem {
                        range: node.span(),
                        mistake: RepeatMistake::NoStart,
                    }),
                },
                kind if crate::commands::is_block(kind) => {
                    let count = (self.repeats.len(), self.boxes.len());
                    self.find(node.children());
                    if self.repeats.len() > count.0 {
                        self.leave(&mut open, Kind::Repeat);
                    }
                    if self.boxes.len() > count.1 {
                        self.leave(&mut open, Kind::Box);
                    }
                }
                _ => {}
            }
        }
        self.no_ends(open.drain(..));
    }

    /// One that holds another of its kind has no end, nor have those that started in it.
    fn leave(&mut self, open: &mut Vec<Node<'a>>, kind: Kind) {
        if let Some(first) = open.iter().position(|start| start.kind() == kind) {
            self.no_ends(open.drain(first..));
        }
    }

    fn no_ends(&mut self, starts: impl Iterator<Item = Node<'a>>) {
        self.problems.extend(starts.map(|start| RepeatProblem {
            range: start.span(),
            mistake: match start.kind() {
                Kind::Box => RepeatMistake::BoxNoEnd,
                _ => RepeatMistake::NoEnd(repeat_head(start).1.to_owned()),
            },
        }));
    }
}

/// Where a text has `{{seller.name}}`, `[seller.Name]` or `{{= seller.Shares * 2}}` for a record.
fn not_values(text: &str, record: &str) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    let wanted = format!("{record}.");
    for (at, _) in text.match_indices(&wanted) {
        let line = text[..at].rfind('\n').map_or(0, |end| end + 1);
        let before = &text[line..at];
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        if before.ends_with(word) {
            continue;
        }
        let formula = before
            .rfind("{{")
            .filter(|open| !before[*open..].contains("}}"));
        let (start, close) = if let Some(open) = formula {
            (line + open, "}}")
        } else if before.ends_with('[') && !before.ends_with("[[") {
            (at - 1, "]")
        } else {
            continue;
        };
        let rest = text[at..].split('\n').next().unwrap_or_default();
        let Some(end) = rest.find(close).map(|end| at + end + close.len()) else {
            continue;
        };
        found.push((start..end, text[start..end].to_owned()));
    }
    found.dedup();
    found
}

/// A document as its repeats say, and where each part of it is written.
#[derive(Debug)]
pub struct Expanded {
    pub document: Document,
    parts: Vec<Part>,
    copies: Vec<Copied>,
    /// Of the document that it became.
    numbered: NumberedLines,
}

/// The lines of a repeat as one record has them.
#[derive(Clone, Debug)]
pub struct Copied {
    /// Where they are in the new text.
    pub lines: Range<usize>,
    /// Where the repeat starts in the text that is written.
    pub repeat: usize,
    /// The place of the record in its table, from 0.
    pub row: usize,
}

#[derive(Debug)]
struct Part {
    /// Where it starts in the new text.
    new: usize,
    old: Range<usize>,
    /// Whether the two texts are the same, and not the value of a record.
    is_same: bool,
}

impl Expanded {
    /// The copies of the repeat that starts at a place of the text.
    pub fn copies(&self, repeat: usize) -> &[Copied] {
        let start = self.copies.partition_point(|copy| copy.repeat < repeat);
        let end = self.copies.partition_point(|copy| copy.repeat <= repeat);
        &self.copies[start..end]
    }

    /// The copy that has a place of the new text.
    pub fn copy_at(&self, at: usize) -> Option<&Copied> {
        let index = self.copies.partition_point(|copy| copy.lines.end <= at);
        self.copies
            .get(index)
            .filter(|copy| copy.lines.contains(&at))
    }

    /// The number of the line at a place of the new text, and what stands beside it. A repeat has
    /// one number, and the lines that it makes are counted in it, as in `3-2`. Two functions say
    /// in which line of its text a place is, from 0: of the one that is written, and of the new.
    pub fn line_label(
        &self,
        at: usize,
        numbered: &NumberedLines,
        written: impl Fn(usize) -> usize,
        made: impl Fn(usize) -> usize,
    ) -> Option<(usize, String)> {
        let Some(copy) = self.copy_at(at) else {
            let number = numbered.at(written(self.old(at)))?;
            return Some((number, number.to_string()));
        };
        let number = numbered.at(written(copy.repeat))?;
        let first = self.copies(copy.repeat)[0].lines.start;
        let line = self.numbered.at(made(at))? - self.numbered.before(made(first));
        Some((number, format!("{number}-{line}")))
    }

    /// The part that has a place of the new text.
    fn part(&self, at: usize) -> Option<&Part> {
        let count = self.parts.partition_point(|part| part.new <= at);
        self.parts.get(count.checked_sub(1)?)
    }

    /// Where the text at a place is written.
    pub fn old(&self, at: usize) -> usize {
        self.part(at).map_or(0, |part| match part.is_same {
            true => (part.old.start + at - part.new).min(part.old.end),
            false => part.old.start,
        })
    }

    pub fn old_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.old(range.start);
        if range.is_empty() {
            return start..start;
        }
        // The end is that of its last character.
        let last = self.part(range.end - 1);
        let end = last.map_or(start, |part| match part.is_same {
            true => (part.old.start + range.end - part.new).min(part.old.end),
            false => part.old.end,
        });
        start.min(end)..start.max(end)
    }

    /// Where a place of the text is in the new one: in the first copy, if there are more.
    pub fn new_place(&self, at: usize) -> usize {
        if let Some(part) = self.parts.iter().find(|part| part.old.contains(&at)) {
            return part.new + if part.is_same { at - part.old.start } else { 0 };
        }
        let after = self.parts.iter().filter(|part| part.old.start >= at);
        after
            .min_by_key(|part| part.old.start)
            .map_or(self.document.source().len(), |part| part.new)
    }

    /// The places of a part of the text in the new one: one or more in each copy.
    pub fn new_ranges(&self, range: Range<usize>) -> Vec<Range<usize>> {
        let ends = self.parts.iter().skip(1).map(|part| part.new);
        let ends = ends.chain([self.document.source().len()]);
        let mut found: Vec<Range<usize>> = Vec::new();
        for (part, end) in self.parts.iter().zip(ends) {
            let (start, stop) = (range.start.max(part.old.start), range.end.min(part.old.end));
            // The end of the label of a copy is written nowhere.
            let is_own = part.old.is_empty() && range.start < start && start < range.end;
            if start >= stop && !is_own {
                continue;
            }
            let new = match part.is_same {
                true => part.new + start - part.old.start..part.new + stop - part.old.start,
                false => part.new..end,
            };
            match found.last_mut() {
                Some(last) if last.end == new.start => last.end = new.end,
                _ => found.push(new),
            }
        }
        found
    }

    /// The same in the first copy alone.
    pub fn new_range(&self, range: Range<usize>) -> Range<usize> {
        let first = self.new_ranges(range.clone()).into_iter().next();
        first.unwrap_or_else(|| {
            let place = self.new_place(range.start);
            place..place
        })
    }
}

/// The document with a copy of its repeated lines for each record. Nothing where it repeats
/// nothing. What has a problem stays as it is written.
pub fn expand(document: &Document, records: &dyn Fn(&str) -> Option<Records>) -> Option<Expanded> {
    let repeats = document.repeats();
    let lists = repeats.iter().filter_map(|repeat| {
        let list = records(repeat.from)?;
        Some((repeat.start.span().start, (*repeat, list)))
    });
    let lists: HashMap<_, _> = lists.collect();
    if lists.is_empty() {
        return None;
    }
    let mut writer = Writer {
        source: document.source(),
        lists: &lists,
        text: String::new(),
        parts: Vec::new(),
        copies: Vec::new(),
    };
    writer.beside(&document.blocks().collect::<Vec<_>>(), &Place::default());
    let Writer {
        text,
        parts,
        copies,
        ..
    } = writer;
    let document = parse(&text);
    Some(Expanded {
        numbered: NumberedLines::of(&document),
        document,
        parts,
        copies,
    })
}

/// The documents of a folio as their repeats say, with those that repeat nothing as they are.
#[derive(Debug, Default)]
pub struct AllExpanded(Vec<Option<Expanded>>);

impl AllExpanded {
    pub fn of<'a>(
        documents: impl IntoIterator<Item = &'a Document>,
        records: &dyn Fn(&str) -> Option<Records>,
    ) -> Self {
        let made = documents.into_iter().map(|one| expand(one, records));
        Self(made.collect())
    }

    /// Whether none of them repeats anything.
    pub fn is_same(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    /// The document at a place, which was `written`.
    pub fn document<'a>(&'a self, index: usize, written: &'a Document) -> &'a Document {
        self.get(index).map_or(written, |made| &made.document)
    }

    pub fn get(&self, index: usize) -> Option<&Expanded> {
        self.0.get(index)?.as_ref()
    }

    /// Where a place of the document at an index is written.
    pub fn old(&self, index: usize, at: usize) -> usize {
        self.get(index).map_or(at, |made| made.old(at))
    }
}

/// The numbers of the clauses of a document by where they are written, as it prints them: that of
/// the first copy for one that is repeated. The counter goes on after the last copy.
pub fn written_numbers(
    document: &Document,
    lists: &Lists,
    counter: &mut ClauseCounter,
) -> HashMap<usize, String> {
    let before = counter.clone();
    let of = |document: &Document, counter: &mut ClauseCounter| -> Vec<(usize, String)> {
        let numbers = counter.numbers(document).into_iter();
        let place = |number: ClauseNumber<'_>| {
            let start = number.clause.node.span().start;
            (start, number.display.into_owned())
        };
        numbers.map(place).collect()
    };
    let Some(made) = expand(document, &|from| lists.get(from).cloned()) else {
        return of(document, counter).into_iter().collect();
    };
    let mut numbers = HashMap::new();
    for (at, number) in of(&made.document, counter) {
        numbers.entry(made.old(at)).or_insert(number);
    }
    // Those that no record prints are counted as they are written.
    for (at, number) in of(document, &mut before.clone()) {
        numbers.entry(at).or_insert(number);
    }
    numbers
}

/// The same for each of the documents of a folio: whole numbers, such as `8.4(a)`, by the index
/// of their line. They go on from one document to the next.
pub fn numbers_of_lines(
    documents: &[Document],
    lists: &Lists,
    style: &NumberingStyle,
) -> Vec<HashMap<usize, String>> {
    let made = AllExpanded::of(documents, &|from| lists.get(from).cloned());
    let printed = documents.iter().enumerate();
    let printed = printed.map(|(index, written)| made.document(index, written));
    let mut all = vec![HashMap::new(); documents.len()];
    let (mut of, mut line, mut counted) = (0, 0, 0);
    for (index, number, whole) in whole_clause_numbers(printed, style) {
        if index != of {
            (of, line, counted) = (index, 0, 0);
        }
        let at = made.old(index, number.clause.node.span().start);
        // One of the copies after the first.
        if at < counted {
            continue;
        }
        line += documents[index].source()[counted..at].matches('\n').count();
        counted = at;
        let number = reference_text(&whole).to_owned();
        all[index].entry(line).or_insert(number);
    }
    all
}

struct Writer<'a> {
    source: &'a str,
    /// The repeats that can be written, by their starts.
    lists: &'a HashMap<usize, (Repeated<'a>, Records)>,
    text: String,
    parts: Vec<Part>,
    copies: Vec<Copied>,
}

/// What is around the text that is written.
#[derive(Clone, Copy, Default)]
struct Place<'a> {
    record: Option<Record<'a>>,
    in_cell: bool,
    in_script: bool,
}

#[derive(Clone, Copy)]
struct Record<'a> {
    name: &'a str,
    list: &'a Records,
    row: usize,
    /// Those of the lines that are repeated. Each copy after the first has its own.
    labels: &'a HashSet<&'a str>,
}

impl<'a> Writer<'a> {
    fn same(&mut self, old: Range<usize>) {
        if old.is_empty() {
            return;
        }
        let new = self.text.len();
        self.text.push_str(&self.source[old.clone()]);
        match self.parts.last_mut() {
            Some(last) if last.is_same && last.old.end == old.start => last.old.end = old.end,
            _ => self.parts.push(Part {
                new,
                old,
                is_same: true,
            }),
        }
    }

    fn other(&mut self, old: Range<usize>, text: &str) {
        if !text.is_empty() {
            self.parts.push(Part {
                new: self.text.len(),
                old,
                is_same: false,
            });
            self.text.push_str(text);
        }
    }

    fn beside(&mut self, nodes: &[Node<'a>], place: &Place<'_>) -> bool {
        let mut shows = false;
        let mut index = 0;
        while let Some(node) = nodes.get(index).copied() {
            index += 1;
            let repeat = (node.kind() == Kind::Repeat)
                .then(|| self.lists.get(&node.span().start))
                .flatten();
            let Some((repeat, list)) = repeat else {
                shows |= self.write(node, place);
                continue;
            };
            let end = repeat.end.span().start;
            let inside = nodes[index..].iter();
            let count = inside.take_while(|node| node.span().start < end).count();
            let body = &nodes[index..][..count];
            let labels = body.iter().flat_map(|node| node.descendants());
            let labels = labels.filter(|node| node.kind() == Kind::Label);
            let labels: HashSet<&str> = labels.map(|node| node.text()).collect();
            for row in 0..list.rows.len() {
                let record = Record {
                    name: repeat.name,
                    list,
                    row,
                    labels: &labels,
                };
                let place = Place {
                    record: Some(record),
                    ..*place
                };
                let start = self.text.len();
                self.beside(body, &place);
                self.copies.push(Copied {
                    lines: start..self.text.len(),
                    repeat: repeat.start.span().start,
                    row,
                });
            }
            index += count + 1;
        }
        shows
    }

    /// Writes a node, and says whether it shows anything.
    fn write(&mut self, node: Node<'a>, place: &Place<'_>) -> bool {
        let span = node.span();
        match (node.kind(), &place.record) {
            (Kind::RecordValue, Some(record)) => {
                let (name, column) = record_value(node);
                let column = record.list.column(column).filter(|_| name == record.name);
                let Some(column) = column else {
                    self.same(span);
                    return true;
                };
                let value = record.list.value(record.row, column);
                let value = self.value(value, place);
                self.other(span, &value);
                return !value.is_empty();
            }
            (Kind::Label, Some(record)) if record.row > 0 => {
                self.same(span.clone());
                self.other(span.end..span.end, &format!("--{}", record.row + 1));
                return false;
            }
            (Kind::Target, Some(record)) if record.row > 0 => {
                let label = node.text().strip_prefix('#');
                self.same(span.clone());
                if label.is_some_and(|label| record.labels.contains(label)) {
                    self.other(span.end..span.end, &format!("--{}", record.row + 1));
                }
                return false;
            }
            _ => {}
        }
        let children: Vec<_> = node.children().collect();
        if children.is_empty() || place.record.is_none() && !self.has_repeat(&span) {
            self.same(span);
            return !matches!(node.kind(), Kind::Markup | Kind::Blank);
        }
        let kind = node.kind();
        let place = Place {
            in_cell: place.in_cell || matches!(kind, Kind::Cell | Kind::HeaderCell),
            in_script: place.in_script || matches!(kind, Kind::Superscript | Kind::Subscript),
            ..*place
        };
        let is_mark = InlineStyle::from_kind(kind).is_some() || kind == Kind::Styled;
        let (length, parts) = (self.text.len(), self.parts.len());
        let last = self.parts.last().map(|last| last.old.end);
        let shows = self.beside(&children, &place);
        // Marks around a value that is empty would be signs.
        if is_mark && !shows {
            self.text.truncate(length);
            self.parts.truncate(parts);
            if let (Some(part), Some(end)) = (self.parts.last_mut(), last) {
                part.old.end = end;
            }
        }
        shows && kind != Kind::Attributes
    }

    fn has_repeat(&self, span: &Range<usize>) -> bool {
        let mut starts = self.lists.keys();
        starts.any(|start| span.contains(start))
    }

    /// The source of what a cell of the sheet shows.
    fn value(&self, text: &str, place: &Place<'_>) -> String {
        let words = text.split(['\n', '\r', '\t']).map(str::trim);
        let words: Vec<_> = words
            .filter(|words| !words.is_empty())
            .map(|words| match is_address(words) {
                true => words.to_owned(),
                false => literal(words),
            })
            .collect();
        if place.in_cell {
            return words.join(" \\ ").replace('|', "\\|");
        }
        let mut source = words.join(" ");
        if place.in_script {
            source = source.replace(' ', "\\ ");
        }
        // What would start another kind of line is only a sign there.
        let line = self.text.rsplit('\n').next().unwrap_or_default();
        if line
            .bytes()
            .all(|byte| horizontal(byte) || byte == b'#' || byte == b'-')
            && (source.starts_with(['#', '-', '>', '|', '!', ':']) || number(&source).is_some())
        {
            source.insert(0, '\\');
        }
        source
    }
}

/// Whether it is nothing but an address, which is a link by itself.
fn is_address(text: &str) -> bool {
    let document = parse(text);
    let mut words = document
        .nodes()
        .filter(|node| node.kind() != Kind::Paragraph);
    words
        .next()
        .is_some_and(|node| node.kind() == Kind::Autolink && node.text() == text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sellers(rows: &[[&str; 2]]) -> impl Fn(&str) -> Option<Records> + use<> {
        let records = Records {
            names: vec!["Name".into(), "Share count".into()],
            rows: rows
                .iter()
                .map(|row| row.map(str::to_owned).to_vec())
                .collect(),
        };
        move |from| (from == "Sellers").then(|| records.clone())
    }

    fn expanded(source: &str, rows: &[[&str; 2]]) -> String {
        let made = expand(&parse(source), &sellers(rows));
        made.map_or(source.to_owned(), |made| made.document.source().to_owned())
    }

    #[test]
    fn lines_are_there_once_for_each_record() {
        let two = [["Ada", "600"], ["Bo", "400"]];
        let list = "Before\n\n::: for each seller in Sellers\n**[[seller.Name]]** sells [[seller.share count]] shares.\n:::\n\nAfter\n";
        assert_eq!(
            expanded(list, &two),
            "Before\n\n**Ada** sells 600 shares.\n**Bo** sells 400 shares.\n\nAfter\n"
        );
        assert_eq!(expanded(list, &[]), "Before\n\n\nAfter\n");
        // The rows of a table, and lines under a clause.
        let table = "| = Name | = Shares |\n::: for each s in Sellers\n| [[s.Name]] | [[s.Share count]] |\n:::\n| Total | 1000 |\n";
        let made = expanded(table, &two);
        assert_eq!(
            made,
            "| = Name | = Shares |\n| Ada | 600 |\n| Bo | 400 |\n| Total | 1000 |\n"
        );
        assert_eq!(parse(&made).blocks().len(), 1);
        let clauses = "#. The sellers:\n   ::: for each s in \"Sellers\"\n   #. [[s.Name]], see [](#one). {#one}\n      As above.\n   :::\n   #. nobody else.\n#. End\n";
        assert_eq!(
            expanded(clauses, &two),
            "#. The sellers:\n   #. Ada, see [](#one). {#one}\n      As above.\n   #. Bo, see [](#one--2). {#one--2}\n      As above.\n   #. nobody else.\n#. End\n"
        );
    }

    #[test]
    fn a_value_is_only_text() {
        let line =
            "::: for each s in Sellers\n[[s.Name]] and [**[[s.Share count]]**]{color=red}.\n:::\n";
        let text = |name, count| expanded(line, &[[name, count]]);
        assert_eq!(text("Ada", ""), "Ada and .\n");
        for name in [
            "1. Ada",
            "# *A* {{b}}",
            "- x|y",
            "::: for each",
            "[[s.Name]]",
            "a_b",
        ] {
            let made = text(name, "1");
            let document = parse(&made);
            assert_eq!(document.block(0).unwrap().kind(), Kind::Paragraph, "{made}");
            let shown = crate::plain_texts(&[document], &Default::default());
            assert_eq!(shown[0], format!("{name} and 1.\n"));
        }
        assert_eq!(
            text("a_b@c.com", "x\ny"),
            "a_b@c.com and [**x y**]{color=red}.\n"
        );
        let cell = "::: for each s in Sellers\n| [[s.Name]] | [[s.Share count]] |\n:::\n";
        assert_eq!(
            expanded(cell, &[["1 High St\nLondon", "a|b"]]),
            "| 1 High St \\ London | a\\|b |\n"
        );
    }

    #[test]
    fn a_place_is_found_again() {
        let source = "One\n::: for each s in Sellers\n[[s.Name]] sells.\n:::\nEnd\n";
        let made = expand(&parse(source), &sellers(&[["Ada", ""], ["Bo", ""]])).unwrap();
        let text = made.document.source();
        assert_eq!(text, "One\nAda sells.\nBo sells.\nEnd\n");
        let find = |word: &str| source.find(word).unwrap();
        for (new, _) in text.match_indices("sells") {
            assert_eq!(&source[made.old_range(new..new + 5)], "sells");
        }
        let bo = text.find("Bo").unwrap();
        assert_eq!(&source[made.old_range(bo..bo + 2)], "[[s.Name]]");
        let end = made.new_range(find("End")..find("End") + 3);
        assert_eq!(&text[end], "End");
        let sells = made.new_range(find("[[")..find(" sells") + 6);
        assert_eq!(&text[sells], "Ada sells");
        assert_eq!(made.new_place(find(":::")), text.find("Ada").unwrap());
    }

    #[test]
    fn mistakes_say_what_to_write() {
        let said = |source: &str| {
            let list = sellers(&[["Ada", "1"]]);
            let records = |from: &str| list(from).ok_or_else(|| "There is no such table.".into());
            let problems = parse(source).repeat_problems(records).into_iter();
            let said = problems.map(|problem| {
                let at = source[problem.range].trim();
                format!("{at}: {}", problem.mistake)
            });
            said.collect::<Vec<_>>()
        };
        let starts = |source: &str, wanted: &[&str]| {
            let said = said(source);
            assert_eq!(said.len(), wanted.len(), "{said:#?}");
            for (said, wanted) in said.iter().zip(wanted) {
                assert!(said.starts_with(wanted), "{said}");
            }
        };
        starts(
            "::: for each s in Sellers\n[[s.Name]] [e.g. this] [[x]]\n:::\n",
            &[],
        );
        starts(
            "::: for each s in Sellers\n[[s.Nome]] {{s.name}} [s.Name] {{= s.Shares * 2}}\n:::\n[[s.Name]]\n",
            &[
                "[[s.Nome]]: There is no column `Nome` for `[[s.Nome]]`. The columns are `Name`, `Share count`.",
                "{{s.name}}: `{{s.name}}` is not a value",
                "[s.Name]: `[s.Name]` is not a value",
                "{{= s.Shares * 2}}: `",
                "[[s.Name]]: `s` is no record here.",
            ],
        );
        starts(
            "::: for each s in Buyers\nx\n:::\n:::\n::: if x\n- a\n  ::: for each s in Sellers\n:::\n",
            &[
                "::: for each s in Buyers: No records in `Buyers`: There is no such table.",
                ":::: This `:::` ends nothing.",
                "::: if x: This line starts",
                "::: for each s in Sellers: The repeat over `Sellers` has no end.",
                ":::: This `:::` ends nothing.",
            ],
        );
    }
}
