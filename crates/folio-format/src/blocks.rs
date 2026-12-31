use crate::{
    Block, BlockAlignment, Builder, CellLine, CellSide, Crop, Kind, Language, Measure, PageFont,
    RunningPages, TabStop, TableLines, TextColor, TextSize, VerticalAlignment, boxed, contents,
    inline,
    line::{self, Apart},
    read_words, repeat,
};
use std::ops::Range;

#[derive(Clone, Copy)]
struct Line {
    start: usize,
    content: usize,
    column: usize,
    end: usize,
    next: usize,
}

impl Line {
    fn read(source: &str, start: usize) -> Option<Self> {
        if start == source.len() {
            return None;
        }
        let (end, next) = match source[start..].find('\n') {
            Some(offset) => {
                let lf = start + offset;
                let end = if source.as_bytes()[start..lf].ends_with(b"\r") {
                    lf - 1
                } else {
                    lf
                };
                (end, lf + 1)
            }
            None => (source.len(), source.len()),
        };
        let mut content = start;
        let mut column = 0;
        for byte in source.as_bytes()[start..end].iter().copied() {
            match byte {
                b' ' => column += 1,
                b'\t' => column += 4 - column % 4,
                _ => break,
            }
            content += 1;
        }
        Some(Self {
            start,
            content,
            column,
            end,
            next,
        })
    }

    fn text(self, source: &str) -> &str {
        &source[self.content..self.end]
    }

    fn blank(self) -> bool {
        self.content == self.end
    }
}

struct Cell {
    span: Range<usize>,
    kind: Kind,
}

struct Row {
    cells: Vec<Cell>,
    /// What is after the last cell says how all of them look.
    attributes: Option<Attributes>,
}

enum Start {
    Heading(u8),
    Bullet,
    Clause,
    Quote,
    Fence(usize),
    Table(Row),
    PageBreak,
    HorizontalLine,
    Contents,
    /// The name of a record and the place of all of them.
    Repeat(Range<usize>, Range<usize>),
    /// With where its attributes would start.
    Box(usize, Option<Attributes>),
    BlockEnd,
    /// Holds the lines below it.
    Apart(Kind, Option<Attributes>),
    Paragraph,
}

/// What the lines of a source are.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Lines {
    Folio,
    /// The paragraphs of a footnote.
    Note,
    /// Text of another format, without any syntax.
    Literal,
}

pub(crate) struct BlockParser<'a> {
    source: &'a str,
    at: usize,
    lines: Lines,
}

struct Item {
    node: usize,
    column: usize,
    /// Empty lines do not end it.
    is_apart: bool,
}

impl<'a> BlockParser<'a> {
    pub(crate) fn new(source: &'a str, at: usize, lines: Lines) -> Self {
        Self { source, at, lines }
    }

    pub(crate) fn position(&self) -> usize {
        self.at
    }

    /// Every line is a paragraph.
    fn next_paragraph(&mut self) -> Option<(usize, Block)> {
        let line = self.line()?;
        self.at = line.next;
        let mut builder = Builder::new(line.start);
        if line.blank() {
            builder.leaf(Kind::Blank, line.start..line.next);
        } else {
            let node = builder.open(Kind::Paragraph, line.start);
            if self.lines == Lines::Note {
                builder.leaf(Kind::Markup, line.start..line.content);
                inline::parse_note(self.source, line.content..line.end, &mut builder);
                builder.leaf(Kind::Markup, line.end..line.next);
            } else {
                builder.leaf(Kind::Text, line.start..line.end);
                builder.leaf(Kind::Markup, line.end..line.next);
            }
            builder.close(node, line.next);
        }
        Some((line.start, builder.nodes))
    }

    pub(crate) fn next(&mut self) -> Option<(usize, Block)> {
        if self.lines != Lines::Folio {
            return self.next_paragraph();
        }
        let first = self.line()?;
        let mut builder = Builder::new(first.start);
        if first.blank() {
            while let Some(line) = self.line().filter(|line| line.blank()) {
                self.at = line.next;
            }
            builder.leaf(Kind::Blank, first.start..self.at);
        } else {
            let mut items = Vec::<Item>::new();
            while let Some(line) = self.line() {
                if line.blank() {
                    if !self.goes_on(&items) {
                        break;
                    }
                    while items.len() > 1 {
                        builder.close(items.pop().unwrap().node, self.at);
                    }
                    while let Some(line) = self.line().filter(|line| line.blank()) {
                        self.at = line.next;
                    }
                    builder.leaf(Kind::Blank, line.start..self.at);
                    continue;
                }
                while items.last().is_some_and(|item| line.column < item.column) {
                    builder.close(items.pop().unwrap().node, self.at);
                }
                if items.is_empty() && self.at != first.start {
                    break;
                }
                let scope = items.last().map_or(0, |item| item.column);
                match self.start(line, scope) {
                    Start::Bullet => items.push(self.item(line, true, &mut builder)),
                    Start::Clause => items.push(self.item(line, false, &mut builder)),
                    Start::Heading(level) => self.heading(line, level, &mut builder),
                    Start::Quote => self.quote(line, scope, &mut builder),
                    Start::Fence(width) => self.fence(line, scope, width, &mut builder),
                    Start::Table(table) => self.table(line, scope, table, &mut builder),
                    Start::PageBreak => self.directive(line, Kind::PageBreak, &mut builder),
                    Start::HorizontalLine => {
                        self.directive(line, Kind::HorizontalLine, &mut builder)
                    }
                    Start::Apart(kind, attributes) => {
                        let node = builder.open(kind, line.start);
                        let end = attributes.as_ref().map_or(line.end, |group| group.start);
                        builder.leaf(Kind::Markup, line.start..end);
                        if let Some(attributes) = attributes {
                            attributes.emit(end, &mut builder);
                        }
                        builder.leaf(Kind::Markup, line.end..line.next);
                        self.at = line.next;
                        if matches!(kind, Kind::HorizontalLine | Kind::Contents) {
                            builder.close(node, line.next);
                        } else {
                            items.push(Item {
                                node,
                                column: line.column + 2,
                                is_apart: true,
                            });
                        }
                    }
                    Start::Contents => self.directive(line, Kind::Contents, &mut builder),
                    Start::Repeat(name, from) => {
                        let node = builder.open(Kind::Repeat, line.start);
                        builder.leaf(Kind::Markup, line.start..name.start);
                        builder.leaf(Kind::RecordName, name.clone());
                        builder.leaf(Kind::Markup, name.end..from.start);
                        builder.leaf(Kind::Source, from.clone());
                        builder.leaf(Kind::Markup, from.end..line.next);
                        builder.close(node, line.next);
                        self.at = line.next;
                    }
                    Start::Box(at, attributes) => {
                        let node = builder.open(Kind::Box, line.start);
                        builder.leaf(Kind::Markup, line.start..at);
                        if let Some(attributes) = attributes {
                            attributes.emit(at, &mut builder);
                        }
                        builder.leaf(Kind::Markup, line.end..line.next);
                        builder.close(node, line.next);
                        self.at = line.next;
                    }
                    Start::BlockEnd => self.directive(line, Kind::BlockEnd, &mut builder),
                    Start::Paragraph => self.paragraph(line, &mut builder),
                }
            }
            while let Some(item) = items.pop() {
                builder.close(item.node, self.at);
            }
        }
        Some((first.start, builder.nodes))
    }

    fn line(&self) -> Option<Line> {
        Line::read(self.source, self.at)
    }

    /// Whether what stands apart goes on after empty lines.
    fn goes_on(&self, items: &[Item]) -> bool {
        let Some(item) = items.first().filter(|item| item.is_apart) else {
            return false;
        };
        let mut at = self.at;
        while let Some(line) = Line::read(self.source, at) {
            if !line.blank() {
                return line.column >= item.column;
            }
            at = line.next;
        }
        false
    }

    /// `[header]`, `[footer]`, `[text]`, `[line]` and `[contents]`, with what they say.
    fn apart(&self, line: Line, scope: usize) -> Option<Start> {
        let text = line.text(self.source);
        let name = &text[..text.find(']')? + 1];
        let (kind, target) = match name {
            "[header]" if scope == 0 => (Kind::Header, AttributeTarget::Running),
            "[footer]" if scope == 0 => (Kind::Footer, AttributeTarget::Running),
            "[text]" => (Kind::TextBox, AttributeTarget::Apart(Apart::Text)),
            "[line]" => (Kind::HorizontalLine, AttributeTarget::Apart(Apart::Line)),
            "[contents]" if scope == 0 => (Kind::Contents, AttributeTarget::Contents),
            _ => return None,
        };
        let end = line.content + name.len();
        let attributes = Attributes::read(self.source, end..line.end, target)
            .filter(|attributes| attributes.start == end);
        let is_whole = match kind {
            Kind::Header | Kind::Footer => attributes.is_some() || end == line.end,
            // Without a place it would be in the text, which `::: box` is for.
            Kind::TextBox => attributes.as_ref().is_some_and(|group| {
                let is_place = |span: &Range<usize>| self.source[span.clone()].starts_with("at=");
                let mut words = group.tokens.iter();
                words.any(|(kind, span)| *kind == Kind::Look && is_place(span))
            }),
            _ => attributes.is_some(),
        };
        is_whole.then_some(Start::Apart(kind, attributes))
    }

    /// `::: box`, with how it looks. `rest` is what stands after the `:::`.
    fn boxed(&self, line: Line, rest: &str) -> Option<Start> {
        let at = line.end - rest.len() + boxed::read(rest)?;
        let is_empty = |range: Range<usize>| self.source[range].bytes().all(inline::horizontal);
        if is_empty(at..line.end) {
            return Some(Start::Box(line.end, None));
        }
        let target = AttributeTarget::Apart(Apart::Box);
        let attributes = Attributes::read(self.source, at..line.end, target)?;
        is_empty(at..attributes.start).then_some(Start::Box(attributes.start, Some(attributes)))
    }

    fn start(&self, line: Line, scope: usize) -> Start {
        let text = line.text(self.source);
        match text.as_bytes().first() {
            Some(b'#') => {
                let count = text.bytes().take_while(|&b| b == b'#').count();
                if (1..=6).contains(&count) && text.as_bytes().get(count) == Some(&b' ') {
                    return Start::Heading(count as u8);
                }
            }
            Some(b'-') if text.as_bytes().get(1) == Some(&b' ') => return Start::Bullet,
            Some(b'>') if text.starts_with("> ") => return Start::Quote,
            Some(b'`') => {
                let count = text.bytes().take_while(|&b| b == b'`').count();
                if count >= 3 {
                    return Start::Fence(count);
                }
            }
            _ => {}
        }
        if number(text).is_some() {
            return Start::Clause;
        }
        if scope > 0 || line.column == 0 {
            match text {
                "[line]" => return Start::HorizontalLine,
                "[page break]" => return Start::PageBreak,
                "[contents]" if scope == 0 => return Start::Contents,
                _ => {}
            }
            if let Some(rest) = text.strip_prefix(":::") {
                if rest.bytes().all(inline::horizontal) {
                    return Start::BlockEnd;
                }
                if let Some((name, from)) =
                    repeat::read(self.source, line.end - rest.len()..line.end)
                {
                    return Start::Repeat(name, from);
                }
                if let Some(start) = self.boxed(line, rest) {
                    return start;
                }
            }
            if text.starts_with('[')
                && let Some(start) = self.apart(line, scope)
            {
                return start;
            }
        }
        table_row(self.source, line.content..line.end).map_or(Start::Paragraph, Start::Table)
    }

    fn table(&mut self, line: Line, scope: usize, row: Row, builder: &mut Builder) {
        let node = builder.open(Kind::Table, line.start);
        let mut above = self.row(line, row, None, builder);
        self.at = line.next;
        while let Some(line) = self.line().filter(|line| line.column >= scope)
            && let Start::Table(row) = self.start(line, scope)
        {
            above = self.row(line, row, Some(&above), builder);
            self.at = line.next;
        }
        builder.close(node, self.at);
    }

    /// Emit a row under one whose cells cover `above`, or the first one, and
    /// return how many columns each of its own cells covers: none for one joined
    /// on the left.
    fn row(
        &self,
        line: Line,
        row: Row,
        above: Option<&[usize]>,
        builder: &mut Builder,
    ) -> Vec<usize> {
        let mut cells = row.cells;
        if cells[0].kind == Kind::JoinedLeft {
            cells[0].kind = Kind::Cell;
        }
        let mut widths = vec![0; cells.len()];
        let mut first = 0;
        for (column, cell) in cells.iter().enumerate() {
            if cell.kind != Kind::JoinedLeft {
                first = column;
            }
            widths[first] += 1;
        }
        // A joined area is a rectangle, so both parts are equally wide.
        for (column, cell) in cells.iter_mut().enumerate() {
            let over = above.and_then(|above| above.get(column));
            if cell.kind == Kind::JoinedAbove && over != Some(&widths[column]) {
                cell.kind = Kind::Cell;
            }
        }
        let mut own = cells
            .iter()
            .filter(|cell| !matches!(cell.kind, Kind::JoinedLeft | Kind::JoinedAbove))
            .peekable();
        let header = own.peek().is_some() && own.all(|cell| cell.kind == Kind::HeaderCell);
        let node = builder.open(if header { Kind::HeaderRow } else { Kind::Row }, line.start);
        let mut at = line.start;
        let first = cells[0].span.start;
        for Cell { span, kind } in cells {
            builder.leaf(Kind::Markup, at..span.start);
            at = span.end;
            let node = builder.open(kind, span.start);
            if matches!(kind, Kind::JoinedLeft | Kind::JoinedAbove) {
                builder.leaf(Kind::Markup, span.clone());
                builder.close(node, span.end);
                continue;
            }
            let header = kind == Kind::HeaderCell;
            let body = span.start + usize::from(header);
            let content = trim(self.source, body..span.end);
            let target = if above.is_none() && span.start == first {
                AttributeTarget::FirstCell
            } else {
                AttributeTarget::Cell
            };
            let attributes = Attributes::read(self.source, body..content.end, target);
            let end = attributes.as_ref().map_or(content.end, |attrs| attrs.start);
            // Text typed in a cell that only has attributes goes before their space.
            let start = content.start.min(end);
            builder.leaf(Kind::Markup, span.start..start);
            inline::parse_cell(self.source, start..end, builder);
            if let Some(attributes) = attributes {
                attributes.emit(start, builder);
            }
            builder.leaf(Kind::Markup, content.end..span.end);
            builder.close(node, span.end);
        }
        if let Some(attributes) = row.attributes {
            builder.leaf(Kind::Markup, at..attributes.start);
            attributes.emit(attributes.start, builder);
            at = attributes.end;
        }
        builder.leaf(Kind::Markup, at..line.next);
        builder.close(node, line.next);
        widths
    }

    fn heading(&mut self, line: Line, level: u8, builder: &mut Builder) {
        let node = builder.open(Kind::Heading(level), line.start);
        let at = line.content + usize::from(level) + 1;
        builder.leaf(Kind::Markup, line.start..at);
        let body = self.emit_number(line, at, builder);
        self.prose(line, body, Some(body - 1), true, builder);
        builder.close(node, line.next);
        self.at = line.next;
    }

    fn item(&mut self, line: Line, bullet: bool, builder: &mut Builder) -> Item {
        let node = builder.open(if bullet { Kind::Bullet } else { Kind::Clause }, line.start);
        let marker_end = line.content + if bullet { 2 } else { 0 };
        builder.leaf(Kind::Markup, line.start..marker_end);
        let body = self.emit_number(line, marker_end, builder);
        let column = line.column + (body - line.content);
        self.prose(line, body, Some(body - 1), true, builder);
        Item {
            node,
            column,
            is_apart: false,
        }
    }

    fn emit_number(&self, line: Line, at: usize, builder: &mut Builder) -> usize {
        let Some((kind, width)) = number(&self.source[at..line.end]) else {
            return at;
        };
        let end = at + width;
        builder.leaf(kind, at..end);
        builder.leaf(
            if kind == Kind::AutomaticNumber {
                Kind::Markup
            } else {
                Kind::Text
            },
            end..end + 1,
        );
        end + 1
    }

    fn paragraph(&mut self, line: Line, builder: &mut Builder) {
        if line.text(self.source).starts_with("![")
            && let Some(link) = inline::link(self.source, line.content + 1, line.end)
            && let attrs =
                Attributes::read(self.source, link.end..line.end, AttributeTarget::Figure)
            && (link.end == line.end || attrs.as_ref().is_some_and(|attrs| attrs.start == link.end))
        {
            let node = builder.open(Kind::Figure, line.start);
            builder.leaf(Kind::Markup, line.start..link.text.start);
            inline::emit_literal(self.source, link.text.clone(), Kind::Alt, builder);
            inline::emit_target(self.source, &link, Kind::Caption, builder);
            if let Some(attrs) = attrs {
                attrs.emit(link.end, builder);
            }
            builder.leaf(Kind::Markup, line.end..line.next);
            builder.close(node, line.next);
            self.at = line.next;
            return;
        }
        self.paragraph_line(line, line.content, true, builder);
    }

    fn paragraph_line(&mut self, line: Line, body: usize, ordinary: bool, builder: &mut Builder) {
        let node = builder.open(Kind::Paragraph, line.start);
        builder.leaf(Kind::Markup, line.start..body);
        self.prose(line, body, ordinary.then_some(body), ordinary, builder);
        builder.close(node, self.at);
    }

    fn quote(&mut self, line: Line, scope: usize, builder: &mut Builder) {
        let node = builder.open(Kind::Quote, line.start);
        while let Some(line) = self
            .line()
            .filter(|line| line.column >= scope && line.text(self.source).starts_with("> "))
        {
            self.paragraph_line(line, line.content + 2, false, builder);
        }
        builder.close(node, self.at);
    }

    fn fence(&mut self, line: Line, scope: usize, width: usize, builder: &mut Builder) {
        let node = builder.open(Kind::CodeFence, line.start);
        let info = trim(self.source, line.content + width..line.end);
        builder.leaf(Kind::Markup, line.start..info.start);
        builder.leaf(Kind::CodeInfo, info.clone());
        builder.leaf(Kind::Markup, info.end..line.next);
        let mut end = line.next;
        self.at = end;
        while let Some(line) = self.line() {
            if !line.blank() && line.column < scope {
                break;
            }
            let text = line.text(self.source);
            let ticks = text.bytes().take_while(|&byte| byte == b'`').count();
            self.at = line.next;
            if ticks >= width
                && text.as_bytes()[ticks..]
                    .iter()
                    .copied()
                    .all(inline::horizontal)
            {
                builder.leaf(Kind::CodeText, end..line.start);
                builder.leaf(Kind::Markup, line.start..line.next);
                end = self.at;
                break;
            }
        }
        builder.leaf(Kind::CodeText, end..self.at);
        builder.close(node, self.at);
    }

    fn directive(&mut self, line: Line, kind: Kind, builder: &mut Builder) {
        let node = builder.open(kind, line.start);
        builder.leaf(Kind::Markup, line.start..line.next);
        builder.close(node, line.next);
        self.at = line.next;
    }

    fn prose(
        &mut self,
        line: Line,
        body: usize,
        attr_start: Option<usize>,
        clause_escape: bool,
        builder: &mut Builder,
    ) {
        let attrs = attr_start.and_then(|start| {
            Attributes::read(self.source, start..line.end, AttributeTarget::Text)
        });
        let end = attrs
            .as_ref()
            .map_or(line.end, |attrs| attrs.start.max(body));
        let mut start = body;
        // The ordinary escape rule already handles '#' and '('.
        if clause_escape
            && let Some(number_text) = self.source[body..line.end].strip_prefix('\\')
            && number_text
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
            && number(number_text).is_some()
        {
            start += 1;
            builder.leaf(Kind::ClauseEscape, body..start);
        }
        inline::parse_inline(self.source, start..end, builder);
        if let Some(attrs) = attrs {
            attrs.emit(body, builder);
        }
        builder.leaf(Kind::Markup, line.end..line.next);
        self.at = line.next;
    }
}

pub(crate) fn number(text: &str) -> Option<(Kind, usize)> {
    let bytes = text.as_bytes();
    if text.starts_with("#. ") {
        return Some((Kind::AutomaticNumber, 2));
    }
    let width = match bytes.first()? {
        b'(' => {
            let len = bytes[1..]
                .iter()
                .take_while(|byte| byte.is_ascii_alphanumeric())
                .count();
            if !(1..=4).contains(&len) || bytes.get(len + 1) != Some(&b')') {
                return None;
            }
            len + 2
        }
        byte if byte.is_ascii_digit() => {
            let mut at = 0;
            let mut dot = false;
            loop {
                at += bytes[at..]
                    .iter()
                    .take_while(|byte| byte.is_ascii_digit())
                    .count();
                if bytes.get(at) != Some(&b'.') {
                    break;
                }
                dot = true;
                at += 1;
                if !bytes.get(at).is_some_and(u8::is_ascii_digit) {
                    break;
                }
            }
            if !dot {
                return None;
            }
            at
        }
        _ => return None,
    };
    (bytes.get(width) == Some(&b' ')).then_some((Kind::LiteralNumber, width))
}

fn trim(source: &str, mut span: Range<usize>) -> Range<usize> {
    let bytes = source.as_bytes();
    while span.start < span.end && inline::horizontal(bytes[span.start]) {
        span.start += 1;
    }
    while span.end > span.start && inline::horizontal(bytes[span.end - 1]) {
        span.end -= 1;
    }
    span
}

fn table_row(source: &str, span: Range<usize>) -> Option<Row> {
    let span = trim(source, span);
    // A table row starts with a pipe, so prose containing a pipe stays prose.
    if source.as_bytes().get(span.start) != Some(&b'|') {
        return None;
    }
    let mut start = span.start;
    let mut cells = Vec::new();
    let mut seen_pipe = false;
    let mut push = |start, end| {
        let kind = match source[start..end].trim_end_matches([' ', '\t']) {
            "<" => Kind::JoinedLeft,
            "^" => Kind::JoinedAbove,
            text if text.starts_with('=') => Kind::HeaderCell,
            _ => Kind::Cell,
        };
        cells.push(Cell {
            span: start..end,
            kind,
        })
    };
    scan_table_pipes(source, span.clone(), |at| {
        seen_pipe = true;
        if at > span.start {
            push(start, at);
        }
        start = at + 1;
    });
    let attributes = (start > span.start + 1)
        .then(|| Attributes::read(source, start..span.end, AttributeTarget::Row))
        .flatten()
        .filter(|attributes| source[start..attributes.start].trim().is_empty());
    if start < span.end && attributes.is_none() {
        push(start, span.end);
    }
    (seen_pipe && !cells.is_empty()).then_some(Row { cells, attributes })
}

pub(crate) fn scan_table_pipes(source: &str, span: Range<usize>, mut pipe: impl FnMut(usize)) {
    let bytes = &source.as_bytes()[..span.end];
    let mut at = span.start;
    let mut code_close = span.start;
    let mut opaque_end = span.start;
    let mut link_target = None::<Range<usize>>;
    while at < span.end {
        if inline::escaped(bytes, at) {
            at += 2;
            continue;
        }
        let literal = at < opaque_end
            || link_target
                .as_ref()
                .is_some_and(|target| target.contains(&at));
        if !literal {
            match bytes[at] {
                b'{' if let Some(end) = inline::formula_end(bytes, at) => {
                    at = end;
                    continue;
                }
                b'`' if let Some(end) = inline::code_end(source, at, span.end, &mut code_close) => {
                    opaque_end = end;
                }
                b'[' if let Some(link) = inline::link(source, at, span.end) => {
                    link_target = Some(link.text.end..link.end);
                }
                _ => {}
            }
        }
        if bytes[at] == b'|' {
            pipe(at);
            // Punctuation inside code and link targets still splits cells.
            opaque_end = at + 1;
            link_target = None;
        }
        at += 1;
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum AttributeTarget {
    /// A line of text, at its end.
    Text,
    /// A piece of text between brackets.
    Piece,
    Figure,
    /// A picture among the words of a line.
    Picture,
    Cell,
    /// The first cell of a table, which can say where the table comes from.
    FirstCell,
    /// After the last cell of a row, for all of them.
    Row,
    /// A header or a footer.
    Running,
    /// A table of contents.
    Contents,
    Apart(Apart),
}

pub(crate) struct Attributes {
    pub start: usize,
    pub end: usize,
    tokens: Vec<(Kind, Range<usize>)>,
}

impl Attributes {
    fn read(source: &str, span: Range<usize>, target: AttributeTarget) -> Option<Self> {
        let body = source[span.clone()].strip_suffix('}')?;
        let start = span.start + body.rfind(" {")?;
        Some(Self {
            start,
            end: span.end,
            tokens: attribute_tokens(source, start + 2..span.end - 1, target)?,
        })
    }

    /// The group that a piece of text ends in. `start` is at its `]`.
    pub(crate) fn of_piece(source: &str, start: usize, limit: usize) -> Option<Self> {
        Self::attached(source, start, limit, "]{", AttributeTarget::Piece)
    }

    /// The group that follows a picture in a line, with nothing between them.
    pub(crate) fn of_picture(source: &str, start: usize, limit: usize) -> Option<Self> {
        Self::attached(source, start, limit, "{", AttributeTarget::Picture)
    }

    fn attached(
        source: &str,
        start: usize,
        limit: usize,
        open: &str,
        target: AttributeTarget,
    ) -> Option<Self> {
        let body = source[start..limit].strip_prefix(open)?;
        let end = body.find(['{', '}', '[', ']'])?;
        if body.as_bytes()[end] != b'}' {
            return None;
        }
        let first = start + open.len();
        let end = first + end;
        Some(Self {
            start,
            end: end + 1,
            tokens: attribute_tokens(source, first..end, target)?,
        })
    }

    pub(crate) fn emit(&self, body: usize, builder: &mut Builder) {
        let mut at = self.start.max(body);
        let node = builder.open(Kind::Attributes, at);
        for (kind, span) in &self.tokens {
            builder.leaf(Kind::Markup, at..span.start);
            builder.leaf(*kind, span.clone());
            at = span.end;
        }
        builder.leaf(Kind::Markup, at..self.end);
        builder.close(node, self.end);
    }
}

/// The tokens between the braces of a group. One that says nothing where it stands is
/// [`Kind::Unknown`], and so is one that a later one takes the place of. `None` if the braces
/// are text: each word of a group is a label, or has a `=` after a name.
fn attribute_tokens(
    source: &str,
    span: Range<usize>,
    target: AttributeTarget,
) -> Option<Vec<(Kind, Range<usize>)>> {
    let words = read_words(&source[span.clone()])?;
    let mut tokens: Vec<(Kind, Range<usize>)> = Vec::new();
    for word in words {
        let whole = span.start + word.span.start..span.start + word.span.end;
        let is_name = |name: &str| {
            name.len() > 1 && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        };
        let (kind, own) = match (&word.value, word.name.strip_prefix('#')) {
            (None, Some(label)) if inline::label(label) => {
                let is_there = matches!(target, AttributeTarget::Text | AttributeTarget::Figure);
                (is_there.then_some(Kind::Label), whole.start + 1..whole.end)
            }
            (Some(value), None) if is_name(word.name) => (
                token(word.name, value, target),
                whole.start + word.name.len() + 1..whole.end,
            ),
            _ => return None,
        };
        let Some(kind) = kind else {
            tokens.push((Kind::Unknown, whole));
            continue;
        };
        // What stands apart has many words, so its tokens have their names.
        let own = if kind == Kind::Look { whole } else { own };
        let same = |(old, span): &&mut (Kind, Range<usize>)| match (old, &kind) {
            (Kind::Border(old, _), Kind::Border(new, _)) => old == new,
            (Kind::Look, Kind::Look) => source[span.clone()].split('=').next() == Some(word.name),
            _ => std::mem::discriminant(old) == std::mem::discriminant(&kind),
        };
        if let Some((old, span)) = tokens.iter_mut().find(same) {
            *old = Kind::Unknown;
            span.start = source[..span.start]
                .rfind(|c: char| c == '{' || c.is_whitespace())
                .map_or(span.start, |before| before + 1);
        }
        tokens.push((kind, own));
    }
    (!tokens.is_empty()).then_some(tokens)
}

/// What the words of a group mean for a line.
pub(crate) fn line_words(text: &str) -> Vec<Kind> {
    let words = read_words(text).unwrap_or_default();
    let words = words.iter();
    words
        .filter_map(|word| token(word.name, word.value.as_deref()?, AttributeTarget::Text))
        .collect()
}

/// What a word means, if it means something there.
fn token(name: &str, value: &str, target: AttributeTarget) -> Option<Kind> {
    use AttributeTarget::*;
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let is_look = matches!(target, Cell | FirstCell | Row);
    let color = || match value {
        "none" if is_look => Some(None),
        value => TextColor::read(value).map(Some),
    };
    let side = || {
        let all = [CellSide::All].into_iter().chain(CellSide::EACH);
        all.into_iter().find(|side| side.name() == name)
    };
    if let Apart(apart) = target {
        return apart.allows(name, value).then_some(Kind::Look);
    }
    let measure = |range| Measure::read(value, range);
    let points = |range| Measure::read_points(value, range);
    Some(match (name, target) {
        ("align", Text | Figure | Cell | FirstCell | Row) => Kind::Alignment(match value {
            "left" => None,
            "center" => Some(BlockAlignment::Center),
            "right" => Some(BlockAlignment::Right),
            "justify" if target == Text => Some(BlockAlignment::Justify),
            _ => return None,
        }),
        ("start", Text) => {
            let number = value.parse().ok();
            Kind::Start(number.filter(|&number| number > 0 && is_number(value))?)
        }
        ("width", Figure | Cell | FirstCell) => {
            let width = value.strip_suffix('%').filter(|width| is_number(width))?;
            let percent = width.parse().ok();
            Kind::Width(percent.filter(|percent| (1..=100).contains(percent))?)
        }
        ("crop", Figure | Picture) => Kind::Crop(Crop::read(value)?),
        ("from", FirstCell) => {
            crate::table::is_source(value).then_some(())?;
            Kind::Source
        }
        ("color", target) if !matches!(target, Figure | Picture | Running | Contents) => {
            Kind::Color(color()?)
        }
        ("fill", Text | Piece | Cell | FirstCell | Row) => Kind::Fill(color()?),
        ("font", Text | Piece | FirstCell) => Kind::Font(PageFont::from_name(value)?),
        ("size", Text | Piece | FirstCell) => Kind::Size(TextSize::read(value)?),
        ("caps", Text | Piece) if value == "small" => Kind::SmallCaps,
        ("language", Text | Piece) => Kind::Language(Language::read(value)?),
        ("bold", Text | Cell | FirstCell | Row) if value == "no" => Kind::NotBold,
        ("above", Text) => Kind::Above(points(&line::ROOM)?),
        ("below", Text) => Kind::Below(points(&line::ROOM)?),
        ("line-spacing", Text) => Kind::LineSpacing(measure(&line::LINE_SPACING)?),
        ("indent", Text) => match value.contains(',') {
            true => {
                let [left, right] = Measure::read_pair(value, ',', &line::PLACE)?;
                Kind::Indent(left, right)
            }
            false => Kind::Indent(measure(&line::PLACE)?, Measure::ZERO),
        },
        ("first-line", Text) => Kind::FirstLine(measure(&line::PLACE)?),
        ("tabs", Text) => {
            TabStop::read_all(value)?;
            Kind::Tabs
        }
        ("lines", FirstCell) => {
            let (lines, line) = match value.split_once(' ') {
                Some((lines, line)) => (lines, Some(CellLine::read(line)??)),
                None => (value, None),
            };
            Kind::TableLines(TableLines::read(lines)?, line)
        }
        ("padding", FirstCell) => {
            let [up, side] = boxed::read_padding(value)?;
            Kind::Padding(up, side)
        }
        ("place", FirstCell) => Kind::TablePlace(match value {
            "center" => BlockAlignment::Center,
            "right" => BlockAlignment::Right,
            _ => return None,
        }),
        ("height", Row) => Kind::Height(measure(&line::HEIGHT)?),
        ("vertical", _) if is_look => Kind::Vertical(VerticalAlignment::read(value)?),
        ("levels", Contents) => {
            let levels = value.parse().ok().filter(|_| is_number(value));
            Kind::Levels(levels.filter(|levels| (1..=contents::LEVELS).contains(levels))?)
        }
        ("only", Contents) if value == "documents" => Kind::OnlyDocuments,
        ("pages", Running) => Kind::Pages(RunningPages::read(value)?),
        ("box", Picture) if line::Apart::Figure.allows(name, value) => Kind::Look,
        (name, Figure) if line::Apart::Figure.allows(name, value) => Kind::Look,
        (_, Text | Cell | FirstCell | Row) => Kind::Border(side()?, CellLine::read(value)?),
        _ => return None,
    })
}
