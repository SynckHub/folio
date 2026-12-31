use crate::{Crop, Document, Kind, Node};
use std::borrow::Cow;
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockAlignment {
    Center,
    Right,
    Justify,
}

impl BlockAlignment {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Number<'a> {
    Literal(&'a str),
    Automatic,
}

#[derive(Clone, Copy, Debug)]
pub struct Heading<'a> {
    pub node: Node<'a>,
    pub level: u8,
    pub label: Option<&'a str>,
}

#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
    pub node: Node<'a>,
    pub name: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct Formula<'a> {
    pub node: Node<'a>,
    pub body: &'a str,
}

impl<'a> Formula<'a> {
    pub fn references(self) -> impl Iterator<Item = (&'a str, Range<usize>)> {
        let start = self.node.span().start + 3;
        let expression = self
            .body
            .split_once('|')
            .map_or(self.body, |(expression, _)| expression);
        crate::formula_references(expression)
            .map(move |(name, span)| (name, start + span.start..start + span.end))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CrossReference<'a> {
    pub node: Node<'a>,
    pub target: &'a str,
    pub text: Option<Node<'a>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Clause<'a> {
    pub node: Node<'a>,
    pub number: Number<'a>,
    pub level: usize,
    /// How many of the levels above are numbered headings.
    pub sections: usize,
    pub start: Option<u64>,
}

/// What encloses the headings, bullets and clauses of a document, met in
/// source order: the numbered headings they are under, then their items.
#[derive(Default)]
pub(crate) struct Ancestors {
    pub open: Vec<Range<usize>>,
    /// The depths of the numbered headings, which `open` starts with.
    headings: Vec<u8>,
}

impl Ancestors {
    /// Leave what `node` is not part of.
    pub fn reach(&mut self, node: Node<'_>) {
        let at = node.span().start;
        while self.in_item() && self.open.last().is_some_and(|open| open.end <= at) {
            self.open.pop();
        }
        if let Kind::Heading(depth) = node.kind()
            && !self.in_item()
        {
            while self.headings.last().is_some_and(|&above| above >= depth) {
                self.headings.pop();
                self.open.pop();
            }
        }
    }

    /// Let what follows be part of `node`, which has been reached.
    pub fn enter(&mut self, node: Node<'_>) {
        match node.kind() {
            Kind::Heading(depth) if !self.in_item() && node.number().is_some() => {
                self.headings.push(depth);
            }
            Kind::Heading(_) => return,
            _ => {}
        }
        self.open.push(node.span());
    }

    fn in_item(&self) -> bool {
        self.open.len() > self.headings.len()
    }
}

pub(crate) fn is_numberable(node: &Node<'_>) -> bool {
    matches!(node.kind(), Kind::Heading(_) | Kind::Bullet | Kind::Clause)
}

#[derive(Clone, Debug)]
pub struct ClauseNumber<'a> {
    pub clause: Clause<'a>,
    pub display: Cow<'a, str>,
}

/// The text an empty cross-reference `[](#label)` shows for a clause whose
/// displayed number is `display`: the number without a trailing full stop
/// (`4.` is cited as "clause 4"), as Word's `REF \n` field does.
pub fn reference_text(display: &str) -> &str {
    display.strip_suffix('.').unwrap_or(display)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NumberingPattern {
    Decimal,
    DottedDecimal,
    LowerLetter,
    LowerRoman,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NumberingStyle {
    first: NumberingPattern,
    deeper: Vec<NumberingPattern>,
}

impl NumberingStyle {
    pub fn new(first: NumberingPattern, deeper: Vec<NumberingPattern>) -> Self {
        Self { first, deeper }
    }

    pub fn pattern(&self, clause: Clause<'_>) -> NumberingPattern {
        let heading = matches!(clause.node.kind(), Kind::Heading(_));
        if heading && clause.sections > 0 && clause.level == clause.sections + 1 {
            return NumberingPattern::DottedDecimal;
        }
        // Under a deep heading, clauses start at the third level.
        match clause.level - clause.sections.saturating_sub(2) {
            1 => self.first,
            level => self
                .deeper
                .get(level - 2)
                .or(self.deeper.last())
                .copied()
                .unwrap_or(self.first),
        }
    }
}

impl Default for NumberingStyle {
    fn default() -> Self {
        use NumberingPattern::*;
        Self::new(Decimal, vec![DottedDecimal, LowerLetter, LowerRoman])
    }
}

impl<'a> Node<'a> {
    pub fn formula(self) -> Option<Formula<'a>> {
        (self.kind() == Kind::Formula).then(|| Formula {
            node: self,
            body: self.child(Kind::FormulaBody).unwrap().text(),
        })
    }

    pub fn label(self) -> Option<&'a str> {
        self.child(Kind::Attributes)?
            .child(Kind::Label)
            .map(Node::text)
    }

    pub fn alignment(self) -> Option<BlockAlignment> {
        self.child(Kind::Attributes)?
            .children()
            .find_map(|node| match node.kind() {
                Kind::Alignment(alignment) => alignment,
                _ => None,
            })
    }

    /// Whether it says one, which can be the left.
    pub fn has_alignment(self) -> bool {
        self.child(Kind::Attributes).is_some_and(|group| {
            let mut words = group.children();
            words.any(|node| matches!(node.kind(), Kind::Alignment(_)))
        })
    }

    /// The width given to a figure or a table column, as a percentage of the
    /// room for text.
    pub fn width(self) -> Option<u8> {
        self.child(Kind::Attributes)?
            .children()
            .find_map(|node| match node.kind() {
                Kind::Width(width) => Some(width),
                _ => None,
            })
    }

    /// What a figure cuts away from its picture.
    pub fn crop(self) -> Crop {
        self.child(Kind::Attributes)
            .and_then(|attributes| {
                attributes.children().find_map(|node| match node.kind() {
                    Kind::Crop(crop) => Some(crop),
                    _ => None,
                })
            })
            .unwrap_or_default()
    }

    pub fn number(self) -> Option<Number<'a>> {
        self.children().find_map(|node| match node.kind() {
            Kind::LiteralNumber => Some(Number::Literal(node.text())),
            Kind::AutomaticNumber => Some(Number::Automatic),
            _ => None,
        })
    }

    /// Whether the line is there for what comes next, and so stays on its page: a number alone, or
    /// the title of an item, which is all bold and has more in it.
    pub fn leads(self) -> bool {
        if self.is_bare_number() {
            return true;
        }
        let is_block =
            |node: &Node<'_>| matches!(node.kind(), Kind::Paragraph | Kind::Bullet | Kind::Clause);
        matches!(self.kind(), Kind::Bullet | Kind::Clause)
            && self.children().any(|node| is_block(&node))
            && self
                .children()
                .take_while(|node| !is_block(node))
                .filter(|node| !matches!(node.kind(), Kind::LiteralNumber | Kind::AutomaticNumber))
                .all(Self::is_title)
    }

    /// Whether it has no words that are not bold.
    fn is_title(self) -> bool {
        match self.kind() {
            Kind::Bold | Kind::Markup | Kind::Attributes | Kind::Footnote => true,
            Kind::Text => !self.text().contains(char::is_alphanumeric),
            Kind::Styled | Kind::Italic | Kind::Underline | Kind::Highlight => {
                self.children().all(Self::is_title)
            }
            _ => false,
        }
    }

    /// Whether a clause marker is the entire visible lead line of its block.
    pub fn is_bare_number(self) -> bool {
        let Some(marker) = self
            .children()
            .find(|child| matches!(child.kind(), Kind::LiteralNumber | Kind::AutomaticNumber))
        else {
            return false;
        };
        let line = self
            .text()
            .split_once('\n')
            .map_or(self.text(), |(line, _)| line);
        let start = marker.span().end - self.span().start;
        let end = self
            .child(Kind::Attributes)
            .map_or(line.len(), |attrs| attrs.span().start - self.span().start);
        start <= end && line[start..end].trim().is_empty()
    }

    /// The leaf spans of this subtree, in source order, with markup hidden. A
    /// footnote is one of them: see `runs_with_notes` for its text.
    pub fn visible_runs(self) -> Vec<Run> {
        self.visible_runs_before(self.span().end)
    }

    /// The runs of a footnote's text. It stands apart from its sentence, so
    /// there is a break at both ends.
    pub fn note_runs(self) -> Vec<Run> {
        let mut runs: Vec<_> = self.children().flat_map(Node::visible_runs).collect();
        let last = runs.len() - 1;
        runs[0].kind = RunKind::Break;
        runs[last].kind = RunKind::Break;
        runs
    }

    /// The visible runs, with the text of every footnote in its place.
    pub fn runs_with_notes(self) -> Vec<Run> {
        let mut notes = self
            .descendants()
            .filter(|node| node.kind() == Kind::Footnote);
        let mut runs = Vec::new();
        for run in self.visible_runs() {
            match run.kind {
                RunKind::Visible(style) if style.role == TextRole::Footnote => {
                    runs.extend(notes.next().unwrap().note_runs());
                }
                _ => runs.push(run),
            }
        }
        runs
    }

    /// The runs of the nodes that start before a place in the source.
    pub(crate) fn visible_runs_before(self, end: usize) -> Vec<Run> {
        let mut runs = Vec::new();
        let mut overrides = Vec::<(usize, TextStyle)>::new();
        let mut offset = 0;
        while offset < self.nodes.len() {
            let item = &self.nodes[offset];
            if self.base + item.start >= end {
                break;
            }
            let next = item.next - self.origin();
            while overrides.last().is_some_and(|&(end, _)| offset >= end) {
                overrides.pop();
            }
            let mut style = overrides
                .last()
                .map_or_else(TextStyle::default, |&(_, style)| style);
            let mut hidden = false;
            let node = || Node {
                nodes: &self.nodes[offset..next],
                ..self
            };
            match item.kind {
                Kind::Repeat | Kind::Box => hidden = true,
                Kind::CodeFence => style.code = true,
                kind if crate::commands::is_block(kind) => style.look = node().look(),
                Kind::Styled => style.look = style.look.with(node().look()),
                Kind::Header | Kind::Footer | Kind::TextBox => {}
                Kind::Bom
                | Kind::Blank
                | Kind::Attributes
                | Kind::Markup
                | Kind::AutomaticNumber
                | Kind::CodeInfo
                | Kind::ClauseEscape
                | Kind::Title => hidden = true,
                Kind::Target => hidden = style.role != TextRole::Autolink,
                Kind::Bold | Kind::HeaderCell => style.bold = true,
                Kind::Italic => style.italic = true,
                Kind::Underline => style.underline = true,
                Kind::Strike => style.strike = true,
                Kind::Superscript => style.script = Script::Super,
                Kind::Subscript => style.script = Script::Sub,
                Kind::Highlight => style.highlight = true,
                Kind::Code => style.code = true,
                Kind::Link | Kind::CrossReference => style.link = true,
                Kind::Autolink => {
                    // Its target is also its visible label.
                    style.link = true;
                    style.role = TextRole::Autolink;
                }
                Kind::Footnote => style.role = TextRole::Footnote,
                Kind::FieldName | Kind::RecordValue => style.role = TextRole::Field,
                Kind::FormulaBody => style.role = TextRole::Formula,
                Kind::Alt => style.role = TextRole::Alt,
                Kind::Caption => style.role = TextRole::Caption,
                _ => {}
            }
            if hidden || next == offset + 1 || item.kind == Kind::Footnote {
                let kind = if hidden {
                    RunKind::Hidden
                } else if item.kind == Kind::LineBreak {
                    RunKind::Break
                } else {
                    RunKind::Visible(style)
                };
                self.push_run(&mut runs, item.start..item.end, kind);
                offset = next;
            } else {
                if overrides
                    .last()
                    .map_or_else(TextStyle::default, |&(_, style)| style)
                    != style
                {
                    overrides.push((next, style));
                }
                offset += 1;
            }
        }
        runs
    }

    fn push_run(self, runs: &mut Vec<Run>, span: Range<usize>, kind: RunKind) {
        if !span.is_empty() {
            runs.push(Run {
                source: self.base + span.start..self.base + span.end,
                kind,
            });
        }
    }
}

impl Document {
    pub fn headings(&self) -> impl Iterator<Item = Heading<'_>> {
        self.nodes().filter_map(|node| match node.kind() {
            Kind::Heading(level) => Some(Heading {
                node,
                level,
                label: node.label(),
            }),
            _ => None,
        })
    }

    pub fn labels(&self) -> impl Iterator<Item = (&str, Node<'_>)> {
        self.nodes().filter_map(|node| {
            matches!(
                node.kind(),
                Kind::Heading(_) | Kind::Bullet | Kind::Clause | Kind::Paragraph | Kind::Figure
            )
            .then(|| node.label().map(|label| (label, node)))
            .flatten()
        })
    }

    pub fn cross_references(&self) -> impl Iterator<Item = CrossReference<'_>> {
        self.nodes()
            .filter(|node| node.kind() == Kind::CrossReference)
            .map(|node| CrossReference {
                node,
                target: &node.child(Kind::Target).unwrap().text()[1..],
                text: node.child(Kind::LinkText),
            })
    }

    pub fn fields(&self) -> impl Iterator<Item = Field<'_>> {
        // The number of the page around the text is no field.
        let mut around = 0;
        self.nodes()
            .filter(move |node| {
                if matches!(node.kind(), Kind::Header | Kind::Footer) {
                    around = node.span().end;
                }
                let is_number = || matches!(node.text(), "{{page}}" | "{{pages}}");
                node.kind() == Kind::Field && !(node.span().start < around && is_number())
            })
            .map(|node| Field {
                node,
                name: node.child(Kind::FieldName).unwrap().text(),
            })
    }

    /// The footnotes, in the order of their numbers.
    pub fn footnotes(&self) -> impl Iterator<Item = Node<'_>> {
        let any = self.source().contains("[footnote:");
        any.then(|| self.nodes().filter(|node| node.kind() == Kind::Footnote))
            .into_iter()
            .flatten()
    }

    pub fn formulas(&self) -> impl Iterator<Item = Formula<'_>> {
        self.nodes().filter_map(Node::formula)
    }

    pub fn clauses(&self) -> impl Iterator<Item = Clause<'_>> {
        let mut ancestors = Ancestors::default();
        self.nodes().filter(is_numberable).filter_map(move |node| {
            ancestors.reach(node);
            let level = ancestors.open.len() + 1;
            let sections = ancestors.headings.len();
            ancestors.enter(node);
            let number = node.number()?;
            let start = node.child(Kind::Attributes).and_then(|attrs| {
                attrs.children().find_map(|child| match child.kind() {
                    Kind::Start(n) => Some(n),
                    _ => None,
                })
            });
            Some(Clause {
                node,
                number,
                level,
                sections,
                start,
            })
        })
    }

    pub fn clause_numbers(&self, style: &NumberingStyle) -> Vec<ClauseNumber<'_>> {
        document_clause_numbers([self], style)
            .map(|(_, number)| number)
            .collect()
    }

    pub fn visible_runs(&self, block: usize) -> Option<Vec<Run>> {
        self.block(block).map(Node::visible_runs)
    }
}

/// Number clauses in document order with one counter for the folio.
pub fn document_clause_numbers<'a>(
    documents: impl IntoIterator<Item = &'a Document>,
    style: &NumberingStyle,
) -> impl Iterator<Item = (usize, ClauseNumber<'a>)> {
    let mut counter = ClauseCounter::new(style.clone());
    documents
        .into_iter()
        .enumerate()
        .flat_map(|(index, document)| document.clauses().map(move |clause| (index, clause)))
        .map(move |(index, clause)| (index, counter.number(clause)))
}

/// The counters at a point in the folio's document order, with the numbering
/// style its fields choose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClauseCounter {
    pub(crate) counts: Vec<u128>,
    pub(crate) style: NumberingStyle,
}

impl ClauseCounter {
    pub fn new(style: NumberingStyle) -> Self {
        Self {
            counts: Vec::new(),
            style,
        }
    }

    /// Whether nothing has been numbered yet.
    pub fn is_new(&self) -> bool {
        self.counts.is_empty()
    }

    /// Where every level is that is open.
    pub fn counts(&self) -> &[u128] {
        &self.counts
    }

    pub fn advance(&mut self, clause: Clause<'_>) {
        advance_number(&mut self.counts, clause.level, clause.start);
    }

    pub fn number<'a>(&mut self, clause: Clause<'a>) -> ClauseNumber<'a> {
        self.advance(clause);
        let display = match clause.number {
            Number::Literal(text) => Cow::Borrowed(text),
            Number::Automatic => {
                Cow::Owned(display_number(self.style.pattern(clause), &self.counts))
            }
        };
        ClauseNumber { clause, display }
    }

    pub fn numbers<'a>(&mut self, document: &'a Document) -> Vec<ClauseNumber<'a>> {
        document
            .clauses()
            .map(|clause| self.number(clause))
            .collect()
    }
}

pub(crate) fn advance_number(counters: &mut Vec<u128>, level: usize, start: Option<u64>) {
    counters.truncate(level);
    counters.resize(level, 0);
    let current = &mut counters[level - 1];
    *current = start.map_or(*current + 1, u128::from);
}

pub(crate) fn display_number(pattern: NumberingPattern, counters: &[u128]) -> String {
    use std::fmt::Write as _;
    let n = *counters.last().unwrap();
    match pattern {
        NumberingPattern::Decimal => format!("{n}."),
        NumberingPattern::DottedDecimal => {
            let mut text = String::new();
            for (index, &value) in counters.iter().enumerate() {
                if index > 0 {
                    text.push('.');
                }
                write!(text, "{}", value.max(1)).unwrap();
            }
            text
        }
        NumberingPattern::LowerLetter => {
            let mut value = n;
            let mut letters = Vec::new();
            while value > 0 {
                value -= 1;
                letters.push(char::from(b'a' + (value % 26) as u8));
                value /= 26;
            }
            let mut text = String::from("(");
            text.extend(letters.into_iter().rev());
            text.push(')');
            text
        }
        NumberingPattern::LowerRoman if n <= 3999 => {
            let mut text = String::from("(");
            let mut value = n;
            for (number, numeral) in [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ] {
                while value >= number {
                    text.push_str(numeral);
                    value -= number;
                }
            }
            text.push(')');
            text
        }
        NumberingPattern::LowerRoman => format!("({n})"),
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextRole {
    #[default]
    Text,
    Field,
    Formula,
    Footnote,
    Autolink,
    Alt,
    Caption,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Script {
    #[default]
    Normal,
    Super,
    Sub,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub script: Script,
    pub highlight: bool,
    pub code: bool,
    pub link: bool,
    pub role: TextRole,
    pub look: crate::TextLook,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunKind {
    Visible(TextStyle),
    /// A new line inside a table cell or a footnote.
    Break,
    Hidden,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Run {
    pub source: Range<usize>,
    pub kind: RunKind,
}
