mod following;
mod nesting;
mod token;

pub(crate) use following::{Part, consequences, replace_parts};

use super::block::{columns, content_column, indentation, is_item, lead_end, touched};
use super::{Change, Edit, Selection};
use crate::projection::{Ancestors, advance_number, display_number, is_numberable};
use crate::{
    Clause, ClauseCounter, ClauseNumber, Document, Kind, Node, Number, NumberingPattern,
    NumberingStyle, reference_text,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

/// Numbering context is always document-wide. Scope limits the clause
/// markers the command may change.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Scope {
    Document,
    Selection(Vec<Selection>),
}

impl Scope {
    fn selections(&self) -> &[Selection] {
        match self {
            Self::Document => &[],
            Self::Selection(selections) => selections,
        }
    }

    fn includes(&self, doc: &Document, clause: Clause<'_>) -> bool {
        match self {
            Self::Document => true,
            Self::Selection(selections) => touched(
                doc,
                &(clause.node.span().start..lead_end(clause.node)),
                selections,
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NumberingIssueKind {
    UnsupportedNumber,
    SkippedNumber,
    DuplicateNumber,
    OutOfSequence,
    WrongPattern,
    WrongPrefix,
    StaleReference,
    UnknownLabel,
    UnsafeConversion,
}

impl NumberingIssueKind {
    pub fn message(self) -> &'static str {
        match self {
            Self::UnsupportedNumber => "This clause number cannot be renumbered.",
            Self::SkippedNumber => "The clause number skips a number in the sequence.",
            Self::DuplicateNumber => "This clause number repeats a number in the sequence.",
            Self::OutOfSequence => "This clause number is out of sequence.",
            Self::WrongPattern => {
                "The clause number does not match the numbering style for this level."
            }
            Self::WrongPrefix => "The clause number has the wrong prefix for its parent.",
            Self::StaleReference => "The reference text differs from the target clause number.",
            Self::UnknownLabel => "The reference points to an unknown label.",
            Self::UnsafeConversion => {
                "Converting this clause would change its structure or attributes."
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NumberingIssue {
    pub range: Range<usize>,
    pub kind: NumberingIssueKind,
}

impl NumberingIssue {
    pub fn message(&self) -> &'static str {
        self.kind.message()
    }
}

/// Numbering commands edit one member. The surrounding clauses still
/// determine its display and whether a restart is safe to add or remove.
#[derive(Default)]
pub struct NumberingContext<'a> {
    pub before: ClauseCounter,
    pub following: &'a [&'a Document],
}

/// Renumber literals in their own patterns. Matching written reference
/// labels follow changed numbers, including references outside the scope.
pub fn renumber(doc: &Document, scope: Scope) -> Change {
    NumberingContext::default().renumber(doc, scope)
}

impl NumberingContext<'_> {
    fn new(style: &NumberingStyle) -> Self {
        Self {
            before: ClauseCounter::new(style.clone()),
            following: &[],
        }
    }

    pub fn renumber(&self, doc: &Document, scope: Scope) -> Change {
        renumber_where(
            doc,
            &self.before,
            scope.selections(),
            |clause| scope.includes(doc, clause),
            None,
        )
    }
}

/// Moves can also change the prefix of a literal descendant. Use the same
/// token and reference rules as Renumber without normalizing its whole list.
pub(super) fn renumber_after_move(
    doc: &Document,
    before: &ClauseCounter,
    affected: impl Fn(Clause<'_>) -> bool,
    changed_automatic: &HashSet<usize>,
) -> Change {
    renumber_where(doc, before, &[], affected, Some(changed_automatic))
}

fn renumber_where(
    doc: &Document,
    before: &ClauseCounter,
    selections: &[Selection],
    includes: impl Fn(Clause<'_>) -> bool,
    changed_automatic: Option<&HashSet<usize>>,
) -> Change {
    let style = &before.style;
    let numbers = before.clone().numbers(doc);
    let mut sequence = Sequence::with_counter(before);
    let mut edits = MarkerEdits::default();
    let mut changed = HashMap::new();

    visit(&numbers, doc, |number, parents| {
        let clause = number.clause;
        let level = sequence.next(clause, parents);
        let mut current = number.display.clone();
        if let Number::Literal(old) = clause.number
            && let Some((pattern, _)) = token::literal(old, level.count, style.pattern(clause))
            && (includes(clause)
                || pattern.prefix().is_some()
                    && changed_automatic.is_some_and(|automatic| {
                        parents.last().is_some_and(|parent| {
                            changed.contains_key(&parent.start) || automatic.contains(&parent.start)
                        })
                    }))
        {
            let count = level.count;
            let prefix = pattern.prefix().and_then(|_| sequence.prefix(parents));
            let new = pattern.render(count, prefix.as_deref());
            if new != old
                && token::can_write(&new)
                && let Some(indent) = marker_indent(doc, clause, &new)
            {
                edits.marker(clause, &new, indent);
                if changed_automatic.is_some() || clause.node.label().is_some() {
                    changed.insert(clause.node.span().start, (old, new.clone()));
                }
                current = new.into();
            }
        }
        sequence.set_display(clause, current.into_owned());
    });

    if !changed.is_empty() {
        let labels = labels(doc);
        for reference in doc.cross_references() {
            if let Some(Some(target)) = labels.get(reference.target)
                && let Some((old, new)) = changed.get(target)
                && let Some(text) = reference.text
                && let Some(replacement) = renumber_reference(text.text(), old, new)
            {
                edits.edits.push((text.span(), replacement.to_owned()));
            }
        }
    }
    edits.finish(selections)
}

/// A written reference spells the number as displayed ("4.") or as cited
/// ("4"). Keep the spelling it uses and leave authored link text alone.
pub fn renumber_reference<'a>(text: &str, old: &str, new: &'a str) -> Option<&'a str> {
    let replacement = if text == old {
        new
    } else if text == crate::reference_text(old) {
        crate::reference_text(new)
    } else {
        return None;
    };
    (replacement != text).then_some(replacement)
}

/// Whether every selected heading has a number, or None without a heading.
pub fn headings_numbered(doc: &Document, selections: &[Selection]) -> Option<bool> {
    selected_headings(doc, selections)
        .map(|heading| heading.number().is_some())
        .reduce(|all, numbered| all && numbered)
}

/// Give the selected headings automatic numbers, or take the numbers of all
/// of them away when each has one.
pub fn toggle_heading_numbers(doc: &Document, selections: &[Selection]) -> Change {
    let mut edits = Vec::new();
    if headings_numbered(doc, selections) == Some(true) {
        for clause in doc
            .clauses()
            .filter(|clause| is_selected_heading(doc, clause.node, selections))
        {
            let number = marker(clause).span();
            edits.push((number.start..number.end + 1, String::new()));
            edits.extend(clause.start.and_then(|_| remove_start(doc, clause)));
        }
    } else {
        for heading in selected_headings(doc, selections).filter(|node| node.number().is_none()) {
            let marks = heading.text().find("# ").expect("a heading's marks");
            let at = heading.span().start + marks + "# ".len();
            edits.push((at..at, "#. ".into()));
        }
    }
    Change::new(edits, selections)
}

fn selected_headings<'a>(
    doc: &'a Document,
    selections: &'a [Selection],
) -> impl Iterator<Item = Node<'a>> {
    doc.nodes()
        .filter(|&node| is_selected_heading(doc, node, selections))
}

fn is_selected_heading(doc: &Document, node: Node<'_>, selections: &[Selection]) -> bool {
    matches!(node.kind(), Kind::Heading(_)) && touched(doc, &node.span(), selections)
}

/// Freeze automatic numbers at their current display values. Retain a
/// restart when surviving automatic numbers still depend on it.
pub fn freeze_numbers(doc: &Document, scope: Scope, style: &NumberingStyle) -> Change {
    NumberingContext::new(style).freeze_numbers(doc, scope)
}

impl NumberingContext<'_> {
    pub fn freeze_numbers(&self, doc: &Document, scope: Scope) -> Change {
        let style = &self.before.style;
        let numbers = self.before.clone().numbers(doc);
        let freeze: Vec<_> = numbers
            .iter()
            .map(|number| {
                let clause = number.clause;
                if clause.number == Number::Automatic
                    && scope.includes(doc, clause)
                    && token::can_write(&number.display)
                {
                    marker_indent(doc, clause, &number.display)
                } else {
                    None
                }
            })
            .collect();
        let downstream =
            downstream_dependencies(&numbers, self.following, style, |i| freeze[i].is_none());
        let mut counters = self.before.counts.clone();
        let mut edits = MarkerEdits::default();
        for (index, number) in numbers.iter().enumerate() {
            let clause = number.clause;
            advance_number(&mut counters, clause.level, None);
            let count = counters[clause.level - 1];
            let mut start = clause.start;
            if let Some(indent) = freeze[index] {
                edits.marker(clause, &number.display, indent);
                if let Some(value) = start
                    && (!downstream[index] || count == u128::from(value))
                    && let Some(edit) = remove_start(doc, clause)
                {
                    edits.edits.push(edit);
                    start = None;
                }
            }
            if let Some(value) = start {
                counters[clause.level - 1] = u128::from(value);
            }
        }
        edits.finish(scope.selections())
    }
}

/// Make literals automatic when the style can reproduce their exact
/// spelling and the conversion preserves existing automatic numbers.
pub fn make_automatic(doc: &Document, scope: Scope, style: &NumberingStyle) -> Change {
    NumberingContext::new(style).make_automatic(doc, scope)
}

/// The same in all documents of a folio, for the clauses `chosen` picks: a change of each one.
pub fn make_automatic_where(
    documents: &[Document],
    style: &NumberingStyle,
    chosen: impl Fn(usize, Clause<'_>) -> bool,
) -> Vec<Change> {
    let mut context = NumberingContext::new(style);
    let mut changes = Vec::new();
    for (index, doc) in documents.iter().enumerate() {
        let change = context.make_automatic_where(doc, &[], |clause| chosen(index, clause));
        context
            .before
            .numbers(&crate::parse(&change.apply(doc.source())));
        changes.push(change);
    }
    changes
}

/// Links whose text is the clause number they point to, such as
/// `[3.1(b)](#pay)`, lose that text, so that they follow the number. A number
/// with its place in the outline becomes one link for each part of it. `numbers`
/// are those of all its clauses.
pub fn follow_references(doc: &Document, numbers: &[ClauseNumber<'_>]) -> Change {
    let mut open = Vec::<usize>::new();
    // Each clause with the outer clauses that a full citation of it names.
    let citations: Vec<Vec<usize>> = (0..numbers.len())
        .map(|index| {
            open.truncate(numbers[index].clause.level - 1);
            open.push(index);
            let outer = open
                .iter()
                .rposition(|&index| !numbers[index].display.starts_with('('));
            open[outer.unwrap_or(open.len() - 1)..].to_vec()
        })
        .collect();
    let mut labels: HashMap<&str, usize> = HashMap::new();
    for (index, number) in numbers.iter().enumerate() {
        if let Some(label) = number.clause.node.label() {
            labels.entry(label).or_insert(index);
        }
    }
    let mut added = BTreeMap::<usize, String>::new();
    let mut edits = Vec::new();
    for reference in doc.cross_references() {
        let Some(text) = reference.text.map(Node::text) else {
            continue;
        };
        let Some(&target) = labels.get(reference.target) else {
            continue;
        };
        let followed: &[usize] = if text == reference_text(&numbers[target].display) {
            &[target]
        } else {
            &citations[target]
        };
        let shown: String = followed
            .iter()
            .map(|&index| reference_text(&numbers[index].display))
            .collect();
        if shown != text
            || followed
                .iter()
                .any(|&index| numbers[index].clause.number != Number::Automatic)
        {
            continue;
        }
        let mut links = String::new();
        for &index in followed {
            let label = match (numbers[index].clause.node.label(), added.get(&index)) {
                (Some(label), _) => label.to_owned(),
                (None, Some(label)) => label.clone(),
                (None, None) => {
                    let number = numbers[index].display.replace(['.', '(', ')'], "-");
                    let base = format!("clause-{}", number.trim_matches('-'));
                    let mut label = base.clone();
                    let mut suffix = 2;
                    while added.values().any(|other| *other == label)
                        || doc.labels().any(|(other, _)| other == label)
                    {
                        label = format!("{base}-{suffix}");
                        suffix += 1;
                    }
                    added.insert(index, label.clone());
                    label
                }
            };
            links.push_str(&format!("[](#{label})"));
        }
        edits.push((reference.node.span(), links));
    }
    for (index, label) in added {
        let node = numbers[index].clause.node;
        edits.push(match node.child(Kind::Attributes) {
            Some(attributes) => {
                let open = attributes.span().start + attributes.text().find('{').unwrap() + 1;
                (open..open, format!("#{label} "))
            }
            None => {
                let end = lead_end(node);
                let line = doc.source()[..end].trim_end_matches(['\r', '\n']);
                (line.len()..line.len(), format!(" {{#{label}}}"))
            }
        });
    }
    Change::new(edits, &[])
}

impl NumberingContext<'_> {
    pub fn make_automatic(&self, doc: &Document, scope: Scope) -> Change {
        self.make_automatic_where(doc, scope.selections(), |clause| {
            scope.includes(doc, clause)
        })
    }

    fn make_automatic_where(
        &self,
        doc: &Document,
        selections: &[Selection],
        chosen: impl Fn(Clause<'_>) -> bool,
    ) -> Change {
        let style = &self.before.style;
        let numbers = self.before.clone().numbers(doc);
        let downstream = downstream_dependencies(&numbers, self.following, style, |_| true);
        let mut counters = self.before.counts.clone();
        let mut edits = MarkerEdits::default();
        for (index, number) in numbers.iter().enumerate() {
            let clause = number.clause;
            advance_number(&mut counters, clause.level, clause.start);
            let Number::Literal(text) = clause.number else {
                continue;
            };
            // An authored start cannot be distinguished from an inserted restart
            // on freezing. Keep it literal so both commands preserve those bytes.
            if clause.start.is_some()
                || !chosen(clause)
                || marker_indent(doc, clause, "#.").is_none()
            {
                continue;
            }
            let pattern = style.pattern(clause);
            let current = counters[clause.level - 1];
            if display_number(pattern, &counters) != text {
                if downstream[index] {
                    continue;
                }
                let Some(restart) = token::ordinal(text, pattern)
                    .and_then(|value| u64::try_from(value).ok())
                    .filter(|&value| value > 0)
                else {
                    continue;
                };
                let Some(edit) = add_start(doc, clause, restart) else {
                    continue;
                };
                counters[clause.level - 1] = u128::from(restart);
                if display_number(pattern, &counters) != text {
                    counters[clause.level - 1] = current;
                    continue;
                }
                edits.edits.push(edit);
            }
            edits.marker(clause, "#.", 0);
        }
        edits.finish(selections)
    }
}

/// Check the written sequence, the folio's style and document-local references.
pub fn numbering_issues(doc: &Document, style: &NumberingStyle) -> Vec<NumberingIssue> {
    let numbers: HashMap<_, _> = doc
        .clause_numbers(style)
        .into_iter()
        .map(|number| (number.clause.node.span().start, number.display.into_owned()))
        .collect();
    let mut targets = HashMap::new();
    for (label, node) in doc.labels() {
        targets
            .entry(label)
            .or_insert_with(|| numbers.get(&node.span().start));
    }
    numbering_issues_with(doc, &ClauseCounter::new(style.clone()), |label| {
        targets.get(label).map(|number| number.cloned())
    })
}

pub fn numbering_issues_with(
    doc: &Document,
    before: &ClauseCounter,
    target_number: impl Fn(&str) -> Option<Option<String>>,
) -> Vec<NumberingIssue> {
    use NumberingIssueKind::*;
    let style = &before.style;
    let numbers = before.clone().numbers(doc);
    let mut issues = Vec::new();
    let mut sequence = Sequence::with_counter(before);
    visit(&numbers, doc, |number, parents| {
        let clause = number.clause;
        let level = sequence.next(clause, parents);
        if let Number::Literal(text) = clause.number {
            let range = marker(clause).span();
            let mut issue = |kind| {
                issues.push(NumberingIssue {
                    range: range.clone(),
                    kind,
                })
            };
            let expected = level.count;
            let style = style.pattern(clause);
            if let Some((pattern, value)) = token::literal(text, expected, style) {
                if !level.seen.insert(value) {
                    issue(DuplicateNumber);
                } else if value > expected {
                    issue(SkippedNumber);
                } else if value < expected {
                    issue(OutOfSequence);
                }
                // Judge the next clause against this one, so "1, 3, 4" reports
                // one skip at 3, not a second at 4.
                level.count = value;
                if let Some(prefix) = pattern.prefix()
                    && let Some(parent) = sequence.prefix(parents)
                    && prefix != parent
                {
                    issue(WrongPrefix);
                }
                if !pattern.matches_style(style) || pattern.render(value, None) != text {
                    issue(WrongPattern);
                }
                if clause.start.is_some() || marker_indent(doc, clause, "#.").is_none() {
                    issue(UnsafeConversion);
                }
            } else {
                issue(UnsupportedNumber);
            }
        } else if !token::can_write(&number.display)
            || marker_indent(doc, clause, &number.display).is_none()
        {
            issues.push(NumberingIssue {
                range: marker(clause).span(),
                kind: UnsafeConversion,
            });
        }
        sequence.set_display(clause, number.display.to_string());
    });

    issues.extend(loose_numbers(doc).map(|range| NumberingIssue {
        range,
        kind: UnsupportedNumber,
    }));

    for reference in doc.cross_references() {
        match target_number(reference.target) {
            None => issues.push(NumberingIssue {
                range: reference.node.child(Kind::Target).unwrap().span(),
                kind: UnknownLabel,
            }),
            Some(Some(number)) => {
                if let Some(text) = reference.text
                    && (token::decimal(text.text()).is_some()
                        || token::literal(text.text(), 0, NumberingPattern::LowerRoman).is_some()
                        || token::loose_literal(text.text()))
                    && number != text.text()
                    && crate::reference_text(&number) != text.text()
                {
                    issues.push(NumberingIssue {
                        range: text.span(),
                        kind: StaleReference,
                    });
                }
            }
            Some(None) => {}
        }
    }
    issues.sort_by_key(|issue| issue.range.start);
    issues
}

fn loose_numbers(doc: &Document) -> impl Iterator<Item = Range<usize>> {
    let source = doc.source();
    let mut after_prose_container = 0;
    doc.nodes()
        .filter(move |node| {
            if node.span().start < after_prose_container {
                return false;
            }
            if node.kind() == Kind::Quote {
                after_prose_container = node.span().end;
            }
            matches!(
                node.kind(),
                Kind::Paragraph | Kind::Heading(_) | Kind::Bullet | Kind::Clause
            )
        })
        .filter(|node| node.number().is_none())
        .filter_map(|node| {
            let end = lead_end(node);
            node.children()
                .take_while(|child| child.span().start < end)
                .find(|child| child.kind() != Kind::Markup)
                .map(|child| child.span().start)
        })
        .filter_map(move |at| {
            let line = source[at..].split('\n').next()?;
            let indent = indentation(line);
            let (text, _) = line[indent.len()..].split_once(' ')?;
            let start = at + indent.len();
            token::loose_literal(text).then_some(start..start + text.len())
        })
}

fn labels(doc: &Document) -> HashMap<&str, Option<usize>> {
    let mut labels = HashMap::new();
    for (label, node) in doc.labels() {
        labels
            .entry(label)
            .and_modify(|target| *target = None)
            .or_insert(Some(node.span().start));
    }
    labels
}

// Walk actual item ancestry, including unnumbered bullet parents. Headings
// participate in the sequence at their level but do not introduce a level.
fn visit<'a>(
    numbers: &[ClauseNumber<'a>],
    doc: &'a Document,
    mut handler: impl FnMut(&ClauseNumber<'a>, &[Range<usize>]),
) {
    let mut nodes = doc.nodes().filter(is_numberable);
    let mut ancestors = Ancestors::default();
    for number in numbers {
        let at = number.clause.node.span().start;
        for node in nodes.by_ref() {
            ancestors.reach(node);
            let found = node.span().start == at;
            if found {
                handler(number, &ancestors.open);
            }
            ancestors.enter(node);
            if found {
                break;
            }
        }
    }
}

#[derive(Default)]
struct Sequence {
    levels: Vec<Level>,
}

#[derive(Default)]
struct Level {
    parent: Option<usize>,
    count: u128,
    seen: HashSet<u128>,
    previous: Option<(usize, String)>,
}

impl Sequence {
    fn with_counter(before: &ClauseCounter) -> Self {
        Self {
            levels: before
                .counts
                .iter()
                .map(|&count| Level {
                    count,
                    ..Level::default()
                })
                .collect(),
        }
    }

    fn next(&mut self, clause: Clause<'_>, parents: &[Range<usize>]) -> &mut Level {
        self.levels.truncate(clause.level);
        self.levels.resize_with(clause.level, Level::default);
        let level = &mut self.levels[clause.level - 1];
        let parent = parents.last().map(|span| span.start);
        if level.parent != parent {
            *level = Level {
                parent,
                ..Level::default()
            };
        }
        if let Some(start) = clause.start {
            level.count = u128::from(start);
            level.seen.clear();
        } else {
            level.count += 1;
        }
        level
    }

    fn prefix(&self, parents: &[Range<usize>]) -> Option<String> {
        let (parent, _) = parents.split_last()?;
        if let Some((_, display)) = self.levels[parents.len() - 1]
            .previous
            .as_ref()
            .filter(|(at, _)| *at == parent.start)
            && token::decimal(display).is_some()
        {
            return Some(display.trim_end_matches('.').into());
        }
        let counters: Vec<_> = parents
            .iter()
            .zip(&self.levels)
            .map(|(parent, level)| {
                level
                    .previous
                    .as_ref()
                    .filter(|(at, _)| *at == parent.start)
                    .map_or(0, |_| level.count)
            })
            .collect();
        Some(display_number(NumberingPattern::DottedDecimal, &counters))
    }

    fn set_display(&mut self, clause: Clause<'_>, display: String) {
        self.levels[clause.level - 1].previous = Some((clause.node.span().start, display));
    }
}

// Read the counter program backwards. A restart kills the dependency on
// the previous count, and a clause discards all counters below its level.
fn downstream_dependencies(
    numbers: &[ClauseNumber<'_>],
    following: &[&Document],
    style: &NumberingStyle,
    survives: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let mut downstream = vec![false; numbers.len()];
    let mut live = Vec::new();
    let mut visit = |clause: Clause<'_>, survives: bool| {
        live.resize(clause.level, false);
        let current = clause.level - 1;
        let needed = live[current];
        if clause.number == Number::Automatic && survives {
            live[current] = true;
            if style.pattern(clause) == NumberingPattern::DottedDecimal {
                live.fill(true);
            }
        }
        if clause.start.is_some() {
            live[current] = false;
        }
        needed
    };
    for doc in following.iter().rev() {
        for clause in doc.clauses().collect::<Vec<_>>().into_iter().rev() {
            visit(clause, true);
        }
    }
    for (index, number) in numbers.iter().enumerate().rev() {
        downstream[index] = visit(number.clause, survives(index));
    }
    downstream
}

fn marker(clause: Clause<'_>) -> Node<'_> {
    clause
        .node
        .child(match clause.number {
            Number::Literal(_) => Kind::LiteralNumber,
            Number::Automatic => Kind::AutomaticNumber,
        })
        .unwrap()
}

fn line_column(line: &str) -> Option<usize> {
    let line = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line);
    let indent = indentation(line);
    (indent.len() < line.len()).then(|| columns(indent))
}

// Wider markers can push children across the item's content column. Move
// the affected subtree together to keep relative indentation. A shorter
// marker must still leave the first following line outside this item.
fn marker_indent(doc: &Document, clause: Clause<'_>, new: &str) -> Option<usize> {
    let node = clause.node;
    let old_len = marker(clause).span().len();
    if new.len() == old_len || !is_item(node.kind()) {
        return Some(0);
    }
    let old_column = content_column(node);
    let new_column = old_column - old_len + new.len();
    if new_column < old_column {
        let next = doc.source()[node.span().end..].split_inclusive('\n').next();
        return next
            .and_then(line_column)
            .is_none_or(|column| column < new_column)
            .then_some(0);
    }
    let minimum = node
        .text()
        .split_inclusive('\n')
        .skip(1)
        .filter_map(line_column)
        .min();
    let extra = minimum.map_or(0, |minimum| new_column.saturating_sub(minimum));
    // Code-fence indentation can be visible content. Moving that subtree
    // would change the text in the fence.
    (extra == 0
        || !node
            .descendants()
            .any(|child| child.kind() == Kind::CodeFence))
    .then_some(extra)
}

#[derive(Default)]
struct MarkerEdits {
    edits: Vec<Edit>,
    indents: BTreeMap<usize, usize>,
}

impl MarkerEdits {
    fn marker(&mut self, clause: Clause<'_>, text: &str, extra: usize) {
        self.edits.push((marker(clause).span(), text.into()));
        if extra != 0 {
            let mut at = clause.node.span().start;
            for (index, line) in clause.node.text().split_inclusive('\n').enumerate() {
                if index > 0 && line_column(line).is_some() {
                    *self
                        .indents
                        .entry(at + indentation(line).len())
                        .or_default() += extra;
                }
                at += line.len();
            }
        }
    }

    fn finish(mut self, selections: &[Selection]) -> Change {
        self.edits.extend(
            self.indents
                .into_iter()
                .map(|(at, extra)| (at..at, " ".repeat(extra))),
        );
        Change::new(self.edits, selections)
    }
}

fn add_start(doc: &Document, clause: Clause<'_>, value: u64) -> Option<Edit> {
    if let Some(attrs) = clause.node.child(Kind::Attributes) {
        let at = attrs.span().end - 1;
        return Some((at..at, format!(" start={value}")));
    }
    let lead = lead_end(clause.node);
    let source = &doc.source()[..lead];
    let at = source
        .strip_suffix("\r\n")
        .or_else(|| source.strip_suffix('\n'))
        .unwrap_or(source)
        .len();
    Some((at..at, format!(" {{start={value}}}")))
}

fn remove_start(doc: &Document, clause: Clause<'_>) -> Option<Edit> {
    let attrs = clause.node.child(Kind::Attributes)?;
    let start = attrs
        .children()
        .find(|node| matches!(node.kind(), Kind::Start(_)))?;
    let token = start.span().start - "start=".len()..start.span().end;
    let source = doc.source();
    let group = attrs.span();
    let open = group.end - attrs.text().trim_start_matches(' ').len();
    let before = &source[open + 1..token.start];
    let after = &source[token.end..group.end - 1];
    let range = if before.trim().is_empty() && after.trim().is_empty() {
        let prefix = &source[clause.node.span().start..group.start];
        // Removing the final group must not hide an earlier group.
        if prefix.ends_with('}')
            && crate::parse(prefix)
                .clauses()
                .any(|clause| clause.node.child(Kind::Attributes).is_some())
        {
            return None;
        }
        group
    } else if !before.trim().is_empty() {
        token.start - 1..token.end
    } else {
        token.start..token.end + 1
    };
    Some((range, String::new()))
}
