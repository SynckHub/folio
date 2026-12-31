use crate::{
    Builder, Kind,
    blocks::Attributes,
    commands::InlineStyle,
    repeat::{self, RecordValue},
};
use std::{collections::HashMap, ops::Range};

pub(crate) fn horizontal(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

pub(crate) fn escaped(bytes: &[u8], at: usize) -> bool {
    bytes[at] == b'\\' && bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation)
}

/// Whether the backslash at `at` stands alone in its cell: a new line.
pub(crate) fn line_break(source: &[u8], at: usize) -> bool {
    source[at] == b'\\'
        && at > 0
        && (horizontal(source[at - 1]) || source[at - 1] == b'|')
        && source.get(at + 1).is_some_and(|&byte| horizontal(byte))
}

fn next_break(source: &[u8], from: usize) -> Option<usize> {
    (from..source.len()).find(|&at| line_break(source, at))
}

pub(crate) fn label(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

pub fn field_name(text: &str) -> bool {
    text.split('.').all(|segment| {
        matches!(segment.as_bytes().first(), Some(b'a'..=b'z'))
            && segment
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
    })
}

fn field_byte(byte: u8) -> bool {
    matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.')
}

/// A formula's closing delimiter, scanned without interpreting its expression.
pub(crate) fn formula_end(bytes: &[u8], start: usize) -> Option<usize> {
    let tail = bytes.get(start..)?.strip_prefix(b"{{=")?;
    let close = start
        + 3
        + tail
            .iter()
            .position(|byte| matches!(byte, b'{' | b'}' | b'\r' | b'\n'))?;
    (bytes.get(close..close + 2) == Some(b"}}")).then_some(close + 2)
}

pub(crate) struct Link {
    pub text: Range<usize>,
    pub target: Range<usize>,
    pub title: Option<Range<usize>>,
    pub end: usize,
}

/// Recognize a single-line link or the portion of a figure starting at '['.
pub(crate) fn link(source: &str, start: usize, limit: usize) -> Option<Link> {
    let bytes = &source.as_bytes()[..limit];
    let mut at = start + 1;
    while let Some(&byte) = bytes.get(at) {
        if escaped(bytes, at) {
            at += 2;
            continue;
        }
        match byte {
            b']' => break,
            b'[' | b'\r' | b'\n' => return None,
            _ => at += 1,
        }
    }
    let text = start + 1..at;
    if bytes.get(at..at + 2)? != b"](" {
        return None;
    }
    at += 2;
    let target_start = at;
    while let Some(&byte) = bytes.get(at) {
        if escaped(bytes, at) {
            at += 2;
            continue;
        }
        match byte {
            b')' | b' ' | b'\t' => break,
            b'(' | b'"' | b'\r' | b'\n' => return None,
            _ => at += 1,
        }
    }
    if at == target_start {
        return None;
    }
    let target = target_start..at;
    let mut title = None;
    if bytes.get(at).is_some_and(|&byte| horizontal(byte)) {
        while bytes.get(at).is_some_and(|&byte| horizontal(byte)) {
            at += 1;
        }
        if *bytes.get(at)? != b'"' {
            return None;
        }
        at += 1;
        let title_start = at;
        loop {
            let byte = *bytes.get(at)?;
            if escaped(bytes, at) {
                at += 2;
                continue;
            }
            match byte {
                b'"' => break,
                b'\r' | b'\n' => return None,
                _ => at += 1,
            }
        }
        title = Some(title_start..at);
        at += 1;
    }
    (*bytes.get(at)? == b')').then_some(Link {
        text,
        target,
        title,
        end: at + 1,
    })
}

const FOOTNOTE: &str = "[footnote:";

struct Note {
    text: Range<usize>,
    end: usize,
}

/// The footnotes from `start` on, by where they start. Brackets inside one
/// pair up, unless they are escaped or belong to code, a link or a formula.
fn footnotes(source: &str, start: usize, limit: usize) -> HashMap<usize, Note> {
    let bytes = &source.as_bytes()[..limit];
    let mut notes = HashMap::new();
    let mut open = Vec::new();
    let mut code_close = start;
    let mut at = start;
    let mut paragraph = start;
    // The end of the last sign that is not a space or tab, and of the last that
    // is text: neither white space nor a line break.
    let mut last = start;
    let mut last_text = start;
    while at < limit {
        if paragraph <= at {
            paragraph = next_break(bytes, at + 1).unwrap_or(limit);
        }
        let sign = source[at..limit].chars().next().unwrap();
        let is_text = !sign.is_whitespace() && !line_break(bytes, at);
        let end = match bytes[at] {
            b'\\' if escaped(bytes, at) => at + 2,
            b'`' => code_end(source, at, paragraph, &mut code_close).unwrap_or(at + 1),
            b'{' => formula_end(&bytes[..paragraph], at).unwrap_or(at + 1),
            b'[' if source[at..limit].starts_with(FOOTNOTE) => {
                open.push(at);
                at + FOOTNOTE.len()
            }
            b'[' => match link(source, at, paragraph) {
                Some(link) => link.end,
                None => {
                    open.push(at);
                    at + 1
                }
            },
            b']' => {
                if let Some(from) = open.pop()
                    && source[from..limit].starts_with(FOOTNOTE)
                {
                    let from_text = from + FOOTNOTE.len();
                    if last_text > from_text {
                        let blank = |byte: &&u8| horizontal(**byte);
                        let blanks = bytes[from_text..].iter().take_while(blank).count();
                        let text = from_text + blanks..last;
                        notes.insert(from, Note { text, end: at + 1 });
                    }
                }
                at + 1
            }
            _ => at + sign.len_utf8(),
        };
        if !horizontal(bytes[at]) {
            last = end;
        }
        if is_text {
            last_text = end;
        }
        at = end;
    }
    notes
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Opener {
    Bold,
    Italic,
    Underline,
    Strike,
    Superscript,
    Subscript,
    Highlight,
    /// `[`, up to a `]` with a group.
    Piece,
}

impl Opener {
    fn kind(self) -> Kind {
        match self {
            Self::Bold => Kind::Bold,
            Self::Italic => Kind::Italic,
            Self::Underline => Kind::Underline,
            Self::Strike => Kind::Strike,
            Self::Superscript => Kind::Superscript,
            Self::Subscript => Kind::Subscript,
            Self::Highlight => Kind::Highlight,
            Self::Piece => Kind::Styled,
        }
    }

    fn width(self) -> usize {
        if matches!(self, Self::Italic | Self::Piece) || self.is_script() {
            1
        } else {
            2
        }
    }

    fn is_script(self) -> bool {
        matches!(self, Self::Superscript | Self::Subscript)
    }

    /// The character that it is made of.
    fn sign(self) -> char {
        match self {
            Self::Bold | Self::Italic => '*',
            Self::Underline => '_',
            Self::Strike | Self::Subscript => '~',
            Self::Superscript => '^',
            Self::Highlight => '=',
            Self::Piece => '[',
        }
    }
}

enum Atom {
    Marker(Opener, Option<usize>),
    Token(Kind),
    Attributes(Attributes),
    Code,
    Link(Kind, Link),
    Picture(Link, Option<Attributes>),
    Autolink,
    /// Its text.
    Footnote(Range<usize>),
    Field,
    Formula,
    RecordValue(RecordValue),
    Escape,
    ScriptSpace,
    LineBreak,
}

struct Piece {
    span: Range<usize>,
    atom: Atom,
}

/// What the text can hold where it stands.
#[derive(Clone, Copy, Default)]
struct Scope {
    /// The text of a link holds no links and no footnotes.
    in_link: bool,
    in_note: bool,
    in_cell: bool,
    in_script: bool,
    /// The words of a cell of a sheet, which only have marks and addresses.
    in_sheet: bool,
}

pub(crate) fn parse_inline(source: &str, span: Range<usize>, builder: &mut Builder) {
    parse(source, span, Scope::default(), builder);
}

pub(crate) fn parse_cell(source: &str, span: Range<usize>, builder: &mut Builder) {
    let scope = Scope {
        in_cell: true,
        ..Scope::default()
    };
    parse(source, span, scope, builder);
}

/// A paragraph of a footnote, on a line of its own.
pub(crate) fn parse_note(source: &str, span: Range<usize>, builder: &mut Builder) {
    let scope = Scope {
        in_note: true,
        ..Scope::default()
    };
    parse(source, span, scope, builder);
}

fn parse(source: &str, span: Range<usize>, scope: Scope, builder: &mut Builder) {
    let pieces = scan(source, span.clone(), scope);
    emit(source, span, &pieces, scope, builder);
}

/// A mark, where it opens and closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub style: InlineStyle,
    pub opens: Range<usize>,
    pub closes: Range<usize>,
}

/// The marks in the words of a cell of a sheet, and each `\\` that only says that the character
/// after it is itself.
pub fn marks_of_cell(source: &str) -> (Vec<Mark>, Vec<usize>) {
    let scope = Scope {
        in_sheet: true,
        ..Scope::default()
    };
    let pieces = scan(source, 0..source.len(), scope);
    let mut marks = Vec::new();
    let mut hidden = Vec::new();
    let mut script_end = 0;
    for (index, Piece { span, atom }) in pieces.iter().enumerate() {
        match atom {
            Atom::Marker(mark, Some(close)) => {
                let closes = pieces[*close].span.clone();
                if mark.is_script() {
                    script_end = script_end.max(*close);
                }
                let style = InlineStyle::from_kind(mark.kind());
                marks.push(Mark {
                    style: style.expect("it is around words"),
                    opens: span.clone(),
                    closes,
                });
            }
            Atom::Code => marks.push(Mark {
                style: InlineStyle::Code,
                opens: span.start..span.start + 1,
                closes: span.end - 1..span.end,
            }),
            Atom::Escape => hidden.push(span.start),
            Atom::ScriptSpace if index < script_end => hidden.push(span.start),
            _ => {}
        }
    }
    (marks, hidden)
}

/// Whether a mark can start with it.
pub fn is_sign(c: char) -> bool {
    matches!(c, '*' | '_' | '~' | '=' | '^' | '`')
}

/// Where a `\\` in a cell of a sheet stands before a sign, after others of its own or not.
fn escapes_sign(source: &str, at: usize) -> bool {
    source[at..].trim_start_matches('\\').starts_with(is_sign)
}

fn scan(source: &str, span: Range<usize>, scope: Scope) -> Vec<Piece> {
    let bytes = &source.as_bytes()[..span.end];
    let mut pieces: Vec<Piece> = Vec::new();
    let mut pending: Vec<(usize, Opener)> = Vec::new();
    let mut brackets: Vec<usize> = Vec::new();
    let mut code_close = span.start;
    let mut notes = None;
    let mut at = span.start;
    while at < span.end {
        let limit = span.end;
        if scope.in_cell && line_break(source.as_bytes(), at) {
            let blank = |byte: &&u8| horizontal(**byte);
            let from = pieces.last().map_or(span.start, |piece| piece.span.end);
            let start = at - bytes[from..at].iter().rev().take_while(blank).count();
            at += 1 + bytes[at + 1..].iter().take_while(blank).count();
            pieces.push(Piece {
                span: start..at,
                atom: Atom::LineBreak,
            });
            continue;
        }
        let found = match bytes[at] {
            b'\\' if scope.in_sheet && escapes_sign(&source[..limit], at) => {
                Some((at + 2, Atom::Escape))
            }
            b'\\' if !scope.in_sheet && escaped(bytes, at) => Some((at + 2, Atom::Escape)),
            b'\\' if let Some(ch) = script_space_after(source, at + 1, limit) => {
                Some((at + 1 + ch.len_utf8(), Atom::ScriptSpace))
            }
            b'`' => code_end(source, at, limit, &mut code_close).map(|end| (end, Atom::Code)),
            b'!' | b'[' | b'{' if scope.in_sheet => None,
            b'!' if bytes.get(at + 1) == Some(&b'[') => link(source, at + 1, limit).map(|link| {
                let group = Attributes::of_picture(source, link.end, limit);
                let end = group.as_ref().map_or(link.end, |group| group.end);
                (end, Atom::Picture(link, group))
            }),
            b'[' if let Some(value) = repeat::value(source, at, limit) => {
                Some((value.end, Atom::RecordValue(value)))
            }
            b'[' => {
                let note = (!scope.in_link && !scope.in_note && source[at..].starts_with(FOOTNOTE))
                    .then(|| {
                        notes
                            .get_or_insert_with(|| footnotes(source, at, limit))
                            .remove(&at)
                    })
                    .flatten();
                if let Some(note) = note {
                    Some((note.end, Atom::Footnote(note.text)))
                } else if scope.in_link {
                    None
                } else {
                    link(source, at, limit).and_then(|link| {
                        let kind = if bytes[link.target.start] == b'#' {
                            Kind::CrossReference
                        } else if link.text.is_empty() {
                            return None;
                        } else {
                            Kind::Link
                        };
                        Some((link.end, Atom::Link(kind, link)))
                    })
                }
            }
            b'{' if bytes.get(at + 1..at + 3) == Some(b"{=") => {
                formula_end(bytes, at).map(|end| (end, Atom::Formula))
            }
            b'{' if bytes.get(at + 1) == Some(&b'{') => {
                let end = at
                    + 2
                    + bytes[at + 2..]
                        .iter()
                        .take_while(|&&b| field_byte(b))
                        .count();
                (bytes.get(end..end + 2) == Some(b"}}") && field_name(&source[at + 2..end]))
                    .then_some((end + 2, Atom::Field))
            }
            _ if !scope.in_link => {
                bare_link(source, at, span.start, limit).map(|end| (end, Atom::Autolink))
            }
            _ => None,
        };
        if let Some((end, atom)) = found {
            let text = &source[at..end];
            let blocked = match atom {
                Atom::ScriptSpace | Atom::LineBreak => false,
                Atom::Code => text.contains(char::is_whitespace),
                _ => has_unescaped_space(text),
            };
            if blocked {
                pending.retain(|&(_, mark)| !mark.is_script());
            }
            pieces.push(Piece {
                span: at..end,
                atom,
            });
            at = end;
            continue;
        }
        // Brackets pair up, so that a piece can hold a place to fill in. Pieces
        // do not nest.
        if bytes[at] == b'[' && !scope.in_sheet {
            brackets.push(pieces.len());
            pieces.push(Piece {
                span: at..at + 1,
                atom: Atom::Marker(Opener::Piece, None),
            });
            at += 1;
            continue;
        }
        if bytes[at] == b']'
            && let Some(open) = brackets.pop()
        {
            at += 1;
            if let Some(attributes) = Attributes::of_piece(source, at - 1, limit) {
                pieces[open].atom = Atom::Marker(Opener::Piece, Some(pieces.len()));
                let span = attributes.start..attributes.end;
                at = span.end;
                pieces.push(Piece {
                    span,
                    atom: Atom::Attributes(attributes),
                });
                pending.retain(|&(before, _)| before < open);
                brackets.clear();
            }
            continue;
        }
        // A line to sign or fill in, not an underline.
        let blanks = bytes[at..limit].iter().take_while(|&&b| b == b'_').count();
        if blanks > 2 {
            at += blanks;
            continue;
        }
        let double = bytes.get(at + 1) == Some(&bytes[at]);
        let mark = match bytes[at] {
            b'*' if double => Opener::Bold,
            b'*' => Opener::Italic,
            b'_' if double => Opener::Underline,
            b'~' if double => Opener::Strike,
            b'~' => Opener::Subscript,
            b'^' => Opener::Superscript,
            b'=' if double => Opener::Highlight,
            _ => {
                let ch = source[at..limit].chars().next().unwrap();
                if ch.is_whitespace() {
                    pending.retain(|&(_, mark)| !mark.is_script());
                }
                at += ch.len_utf8();
                continue;
            }
        };
        let short_closer = match mark {
            Opener::Bold if bytes.get(at + 2) == Some(&b'*') => Some(Opener::Italic),
            Opener::Strike if bytes.get(at + 2) == Some(&b'~') => Some(Opener::Subscript),
            _ => None,
        };
        let matching = if nonspace_before(source, at, span.start) {
            pending.iter().rposition(|&(open, kind)| {
                pieces[open].span.end < at && (kind == mark || short_closer == Some(kind))
            })
        } else {
            None
        };
        if let Some(mut index) = matching {
            let (mut open, kind) = pending[index];
            // Of three signs the first is of the mark that goes on: `***one** two*`.
            if kind == mark
                && let Some(&(next, inner)) = pending.get(index + 1)
                && inner.sign() == kind.sign()
                && pieces[next].span.start == pieces[open].span.end
            {
                let start = pieces[open].span.start;
                let inner_end = start + inner.width();
                pieces[open] = Piece {
                    span: start..inner_end,
                    atom: Atom::Marker(inner, None),
                };
                pieces[next].span = inner_end..inner_end + kind.width();
                pending[index] = (open, inner);
                (index, open) = (index + 1, next);
            }
            let close = pieces.len();
            pieces[open].atom = Atom::Marker(kind, Some(close));
            pieces.push(Piece {
                span: at..at + kind.width(),
                atom: Atom::Token(Kind::Markup),
            });
            pending.truncate(index);
            brackets.truncate(brackets.partition_point(|&bracket| bracket < open));
            at += kind.width();
            continue;
        }
        let end = at + mark.width();
        if nonspace_after(source, end, limit) && !pending.iter().any(|&(_, kind)| kind == mark) {
            pending.push((pieces.len(), mark));
            pieces.push(Piece {
                span: at..end,
                atom: Atom::Marker(mark, None),
            });
        }
        at = end;
    }
    pieces
}

pub(crate) fn code_end(source: &str, at: usize, limit: usize, close: &mut usize) -> Option<usize> {
    if !nonspace_after(source, at + 1, limit) {
        return None;
    }
    if *close <= at {
        *close = source[at + 1..limit]
            .match_indices('`')
            .map(|(index, _)| at + 1 + index)
            .find(|&index| nonspace_before(source, index, at + 1))
            .unwrap_or(limit);
    }
    (*close < limit && *close > at + 1).then_some(*close + 1)
}

fn script_space_after(source: &str, at: usize, limit: usize) -> Option<char> {
    source[at..limit]
        .chars()
        .next()
        .filter(|ch| ch.is_whitespace() && !matches!(ch, '\r' | '\n'))
}

fn has_unescaped_space(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_whitespace() {
            return true;
        }
        if ch == '\\' && chars.peek().is_some_and(|&ch| !matches!(ch, '\r' | '\n')) {
            chars.next();
        }
    }
    false
}

fn nonspace_after(source: &str, at: usize, limit: usize) -> bool {
    source[at..limit]
        .chars()
        .next()
        .is_some_and(|ch| !ch.is_whitespace())
}

fn nonspace_before(source: &str, at: usize, start: usize) -> bool {
    source[start..at]
        .chars()
        .next_back()
        .is_some_and(|ch| !ch.is_whitespace())
}

/// The end of a bare web address or e-mail address that starts at `at`.
/// Either must start a word: the byte before it cannot continue one.
fn bare_link(source: &str, at: usize, start: usize, limit: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let before = (at > start).then(|| bytes[at - 1]);
    if before.is_some_and(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let rest = &source[at..limit];
    let email = || {
        (email_local(bytes[at]) && !before.is_some_and(email_local))
            .then(|| email(rest))
            .flatten()
    };
    url(rest).or_else(email).map(|len| at + len)
}

/// `https://` or `http://` and at least one more character, up to whitespace,
/// `<`, `>` or a backslash. Trailing punctuation and emphasis markers stay
/// outside, as does a closing parenthesis without an opener in the address.
fn url(rest: &str) -> Option<usize> {
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|scheme| rest.starts_with(scheme))?
        .len();
    let mut end = rest
        .find(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>' | '\\'))
        .unwrap_or(rest.len());
    loop {
        let url = &rest[..end];
        match url.as_bytes().last() {
            Some(
                b'.' | b',' | b';' | b':' | b'!' | b'?' | b'"' | b'\'' | b'*' | b'_' | b'~' | b'='
                | b'^',
            ) => end -= 1,
            Some(b')') if url.matches('(').count() < url.matches(')').count() => end -= 1,
            _ => break,
        }
    }
    (end > scheme).then_some(end)
}

/// Where an `Autolink` leads: its web address, or `mailto:` and its e-mail
/// address.
pub fn autolink_href(address: &str) -> std::borrow::Cow<'_, str> {
    if address.contains("://") {
        address.into()
    } else {
        format!("mailto:{address}").into()
    }
}

fn email_local(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'%' | b'+' | b'-')
}

/// `local@domain.tld`: local characters, then dot-separated labels of letters,
/// digits and hyphens, the last of two or more letters.
fn email(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let local = bytes.iter().take_while(|&&byte| email_local(byte)).count();
    if local == 0 || bytes.get(local) != Some(&b'@') {
        return None;
    }
    let domain = &rest[local + 1..];
    let len = domain
        .bytes()
        .take_while(|&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        .count();
    let domain = domain[..len].trim_end_matches(['.', '-']);
    let mut labels = domain.split('.');
    let tld = labels.next_back()?;
    (domain.contains('.')
        && labels.all(|label| !label.is_empty())
        && tld.len() >= 2
        && tld.bytes().all(|byte| byte.is_ascii_alphabetic()))
    .then_some(local + 1 + domain.len())
}

fn emit(source: &str, span: Range<usize>, pieces: &[Piece], scope: Scope, builder: &mut Builder) {
    let mut at = span.start;
    let mut groups = Vec::new();
    let mut script_depth = usize::from(scope.in_script);
    for (index, piece) in pieces.iter().enumerate() {
        let Piece { span, atom } = piece;
        if !matches!(atom, Atom::Marker(_, None))
            && !(script_depth == 0 && matches!(atom, Atom::ScriptSpace))
        {
            builder.leaf(Kind::Text, at..span.start);
            match atom {
                Atom::Marker(mark, Some(close)) => {
                    let node = builder.open(mark.kind(), span.start);
                    script_depth += usize::from(mark.is_script());
                    groups.push((*close, node, *mark));
                    builder.leaf(Kind::Markup, span.clone());
                }
                Atom::Token(kind) => builder.leaf(*kind, span.clone()),
                Atom::Attributes(attributes) => attributes.emit(span.start, builder),
                Atom::Code => {
                    let node = builder.open(Kind::Code, span.start);
                    builder.leaf(Kind::Markup, span.start..span.start + 1);
                    let code = span.start + 1..span.end - 1;
                    emit_code_text(source, code, scope.in_cell, builder);
                    builder.leaf(Kind::Markup, span.end - 1..span.end);
                    builder.close(node, span.end);
                }
                Atom::Link(kind, link) => {
                    let node = builder.open(*kind, span.start);
                    builder.leaf(Kind::Markup, span.start..link.text.start);
                    if !link.text.is_empty() {
                        let text = builder.open(Kind::LinkText, link.text.start);
                        let scope = Scope {
                            in_link: true,
                            in_script: script_depth > 0,
                            ..scope
                        };
                        parse(source, link.text.clone(), scope, builder);
                        builder.close(text, link.text.end);
                    }
                    emit_target(source, link, Kind::Title, builder);
                    builder.close(node, span.end);
                }
                Atom::Picture(link, group) => {
                    let node = builder.open(Kind::Picture, span.start);
                    builder.leaf(Kind::Markup, span.start..link.text.start);
                    emit_literal(source, link.text.clone(), Kind::Alt, builder);
                    emit_target(source, link, Kind::Title, builder);
                    if let Some(group) = group {
                        group.emit(link.end, builder);
                    }
                    builder.close(node, span.end);
                }
                Atom::Autolink => {
                    let node = builder.open(Kind::Autolink, span.start);
                    builder.leaf(Kind::Target, span.clone());
                    builder.close(node, span.end);
                }
                Atom::Footnote(text) => {
                    let node = builder.open(Kind::Footnote, span.start);
                    builder.leaf(Kind::Markup, span.start..text.start);
                    let scope = Scope {
                        in_note: true,
                        in_cell: scope.in_cell,
                        ..Scope::default()
                    };
                    // Each paragraph is read by itself, as every line is.
                    let bytes = &source.as_bytes()[..text.end];
                    let blank = |byte: &&u8| horizontal(**byte);
                    let mut at = text.start;
                    while let Some(mark) = next_break(bytes, at) {
                        let before = bytes[at..mark].iter().rev().take_while(blank).count();
                        let after = bytes[mark + 1..].iter().take_while(blank).count();
                        let next = mark + 1 + after;
                        parse(source, at..mark - before, scope, builder);
                        builder.leaf(Kind::LineBreak, mark - before..next);
                        at = next;
                    }
                    parse(source, at..text.end, scope, builder);
                    builder.leaf(Kind::Markup, text.end..span.end);
                    builder.close(node, span.end);
                }
                Atom::Field => enclosed(builder, Kind::Field, Kind::FieldName, span, 2, 2),
                Atom::Formula => {
                    let node = builder.open(Kind::Formula, span.start);
                    builder.leaf(Kind::Markup, span.start..span.start + 3);
                    let body = builder.open(Kind::FormulaBody, span.start + 3);
                    builder.close(body, span.end - 2);
                    builder.leaf(Kind::Markup, span.end - 2..span.end);
                    builder.close(node, span.end);
                }
                Atom::RecordValue(value) => {
                    let node = builder.open(Kind::RecordValue, span.start);
                    builder.leaf(Kind::Markup, span.start..value.record.start);
                    builder.leaf(Kind::RecordName, value.record.clone());
                    builder.leaf(Kind::Text, value.record.end..value.column.start);
                    builder.leaf(Kind::ColumnName, value.column.clone());
                    builder.leaf(Kind::Markup, value.column.end..span.end);
                    builder.close(node, span.end);
                }
                Atom::Escape | Atom::ScriptSpace => {
                    enclosed(builder, Kind::Escape, Kind::Text, span, 1, 0)
                }
                Atom::LineBreak => builder.leaf(Kind::LineBreak, span.clone()),
                Atom::Marker(_, None) => unreachable!(),
            }
            if groups.last().is_some_and(|&(close, _, _)| close == index) {
                let (_, node, mark) = groups.pop().unwrap();
                script_depth -= usize::from(mark.is_script());
                builder.close(node, span.end);
            }
            at = span.end;
        }
    }
    builder.leaf(Kind::Text, at..span.end);
}

fn emit_code_text(source: &str, span: Range<usize>, table_cell: bool, builder: &mut Builder) {
    let mut first = span.start;
    if table_cell {
        let bytes = &source.as_bytes()[..span.end];
        let mut at = first;
        while at < span.end {
            if escaped(bytes, at) {
                if bytes[at + 1] == b'|' {
                    builder.leaf(Kind::CodeText, first..at);
                    builder.leaf(Kind::Markup, at..at + 1);
                    first = at + 1;
                }
                at += 2;
            } else {
                at += 1;
            }
        }
    }
    builder.leaf(Kind::CodeText, first..span.end);
}

fn enclosed(
    builder: &mut Builder,
    kind: Kind,
    content: Kind,
    span: &Range<usize>,
    prefix: usize,
    suffix: usize,
) {
    let node = builder.open(kind, span.start);
    builder.leaf(Kind::Markup, span.start..span.start + prefix);
    builder.leaf(content, span.start + prefix..span.end - suffix);
    builder.leaf(Kind::Markup, span.end - suffix..span.end);
    builder.close(node, span.end);
}

pub(crate) fn emit_literal(source: &str, span: Range<usize>, kind: Kind, builder: &mut Builder) {
    let node = builder.open(kind, span.start);
    let bytes = &source.as_bytes()[..span.end];
    let mut first = span.start;
    let mut at = first;
    while at < span.end {
        if escaped(bytes, at) {
            builder.leaf(Kind::Text, first..at);
            enclosed(builder, Kind::Escape, Kind::Text, &(at..at + 2), 1, 0);
            at += 2;
            first = at;
        } else {
            at += 1;
        }
    }
    builder.leaf(Kind::Text, first..span.end);
    builder.close(node, span.end);
}

pub(crate) fn emit_target(source: &str, link: &Link, title_kind: Kind, builder: &mut Builder) {
    builder.leaf(Kind::Markup, link.text.end..link.target.start);
    builder.leaf(Kind::Target, link.target.clone());
    let mut at = link.target.end;
    if let Some(title) = &link.title {
        builder.leaf(Kind::Markup, at..title.start);
        emit_literal(source, title.clone(), title_kind, builder);
        at = title.end;
    }
    builder.leaf(Kind::Markup, at..link.end);
}
