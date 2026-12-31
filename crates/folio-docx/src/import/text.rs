use folio_format::{
    BlockAlignment, Kind, Measure, RunKind, Script, TAB_STOP, TabAlignment, TabFill, TabStop,
    TextLook, TextSize, TextStyle, commands::order_marks, parse,
};

use std::fmt::Write as _;

use super::{MAX_SOURCE_BYTES, SOURCE_LIMIT, comments::Marker, form::Form, house::most_of};
use crate::{DocxError, LossKind, LossLocation};

const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

/// Signs that nobody writes. In the text of a header they are the number of the page, and how
/// many pages there are.
pub(super) const NUMBERS: [(char, &str); 2] =
    [('\u{10fff0}', "{{page}}"), ('\u{10fff1}', "{{pages}}")];

#[derive(Clone)]
pub(super) enum Inline {
    Text(String, TextStyle),
    Comment(Marker),
    Link(Vec<Inline>, String),
    /// The source of a footnote, with the comments on its text.
    Note(String, Vec<(usize, Marker)>),
    Break,
    Page,
    /// Something that stands apart, as its lines in Folio, and whether it is in the text.
    Apart(String, bool),
    FieldStart,
    FieldSeparator,
    FieldEnd,
    Instruction(String),
    Image(Image),
}

/// A picture that stands in the text.
#[derive(Clone)]
pub(super) struct Image {
    pub path: String,
    pub alt: String,
    /// In points.
    pub size: Option<(f32, f32)>,
    pub crop: folio_format::Crop,
    /// The side of the page where it stands, if it is not a part of its line.
    pub align: Option<&'static str>,
}

impl Image {
    /// As it is among the words of a line.
    fn write(&self, out: &mut String) {
        let alt = literal(&self.alt).replace('|', "\\|");
        write!(out, "![{alt}]({})", self.path).unwrap();
        let mut words = Vec::new();
        if let Some((width, height)) = self.size {
            let [width, height] = [width, height].map(Measure::of_points);
            words.push(format!("box={width}x{height}"));
        }
        if !self.crop.is_none() {
            words.push(format!("crop={}", self.crop));
        }
        if !words.is_empty() {
            write!(out, "{{{}}}", words.join(" ")).unwrap();
        }
    }
}

pub(super) fn push_text(out: &mut Vec<Inline>, text: &str, style: TextStyle) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text(previous, existing)) = out.last_mut()
        && *existing == style
    {
        previous.push_str(text);
    } else {
        out.push(Inline::Text(text.into(), style));
    }
}

/// Whether this before a line is its number.
pub fn literal_number(token: &str) -> bool {
    parse(&format!("{token} x"))
        .block(0)
        .and_then(|block| block.number())
        .is_some_and(|number| number == folio_format::Number::Literal(token))
}

#[derive(Default)]
pub(super) struct Changes {
    pub style: bool,
    pub link: bool,
}

impl Changes {
    pub(super) fn record(&self, losses: &mut crate::Losses, location: &LossLocation) {
        if self.style {
            losses.add(location, LossKind::InlineFormattingOmitted);
        }
        if self.link {
            losses.add(location, LossKind::LinkAcrossBreak);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Context {
    Prose,
    Heading,
    Item,
    Quote,
    Cell,
    Note,
}

pub(super) fn clear_bold(items: &mut [Inline]) {
    for item in items {
        match item {
            Inline::Text(_, style) => style.bold = false,
            Inline::Link(label, _) => clear_bold(label),
            _ => {}
        }
    }
}

pub(super) fn source(
    items: &[Inline],
    mut context: Context,
    indent: &str,
    changes: &mut Changes,
) -> Result<String, DocxError> {
    let mut result = String::new();
    let mut rest = items;
    loop {
        let end = rest
            .iter()
            .position(|item| matches!(item, Inline::Break))
            .unwrap_or(rest.len());
        let line = with_looks_around_words(&rest[..end]);
        let line = &line[..];
        let boundary = rest.get(end);
        let mut line_source = String::new();
        render(line, context, false, &mut line_source, changes);
        if line_source.len() > MAX_LINE_BYTES {
            return Err(SOURCE_LIMIT);
        }
        if !line_matches(line, context, &line_source) {
            changes.style = true;
            line_source.clear();
            let restyled = without_styles(line);
            render(&restyled, context, false, &mut line_source, changes);
            if !line_matches(line, context, &line_source) {
                changes.link |= line.iter().any(|item| matches!(item, Inline::Link(..)));
                line_source.clear();
                escape(
                    &line_text(line),
                    context,
                    true,
                    false,
                    false,
                    &mut line_source,
                );
            }
        }
        // Three and more are a line to write on.
        if line_source.contains("\\_\\_\\_") {
            let simple = with_plain_blanks(&line_source);
            if line_matches(line, context, &simple)
                && looks(&simple, context) == looks(&line_source, context)
            {
                line_source = simple;
            }
        }
        let ordered = with_marks_in_order(&line_source);
        if let Some(ordered) = ordered
            && line_matches(line, context, &ordered)
            && looks(&ordered, context) == looks(&line_source, context)
        {
            line_source = ordered;
        }
        if matches!(context, Context::Prose | Context::Cell)
            || context == Context::Item && !result.is_empty()
        {
            let trim = line_source.len() - line_source.trim_start_matches([' ', '\t']).len();
            line_source.drain(..trim);
        }
        if context == Context::Cell {
            let trim = line_source.trim_end_matches([' ', '\t']).len();
            line_source.truncate(trim);
        }
        if context == Context::Quote {
            result.push_str("> ");
        }
        result.push_str(&line_source);
        if result.len() > MAX_SOURCE_BYTES {
            return Err(SOURCE_LIMIT);
        }
        if boundary.is_none() {
            break;
        }
        if context == Context::Cell {
            if !result.is_empty() && !result.ends_with(' ') {
                result.push(' ');
            }
            result.push_str("\\ ");
        } else {
            result.push('\n');
            result.push_str(indent);
        }
        if matches!(context, Context::Heading | Context::Item) {
            context = Context::Prose;
        }
        rest = &rest[end + 1..];
    }
    Ok(result)
}

/// `None` if they are already.
fn with_marks_in_order(line: &str) -> Option<String> {
    let edits = order_marks(&parse(line), &[0..line.len()]);
    if edits.is_empty() {
        return None;
    }
    let mut ordered = line.to_owned();
    for (span, text) in edits.iter().rev() {
        ordered.replace_range(span.clone(), text);
    }
    Some(ordered)
}

/// Without the escapes of each three `_` or more.
fn with_plain_blanks(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(at) = rest.find("\\_") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let count = (0..)
            .take_while(|count| rest[2 * count..].starts_with("\\_"))
            .count();
        let mark = if count > 2 { "_" } else { "\\_" };
        out.push_str(&mark.repeat(count));
        rest = &rest[2 * count..];
    }
    out + rest
}

/// The parts of a line that look alike.
fn looks(source: &str, context: Context) -> Vec<(String, TextStyle)> {
    let source = match context {
        Context::Cell => format!("| {source} |"),
        _ => format!("x{source}"),
    };
    let parsed = parse(&source);
    let mut all: Vec<(String, TextStyle)> = Vec::new();
    for run in parsed.blocks().flat_map(|block| block.visible_runs()) {
        let RunKind::Visible(style) = run.kind else {
            continue;
        };
        let text = &source[run.source];
        match all.last_mut() {
            Some((before, last)) if *last == style => before.push_str(text),
            _ => all.push((text.to_owned(), style)),
        }
    }
    all
}

/// Where a tab goes from `x`, from the margin.
fn stop_after(form: &Form, x: f32) -> (f32, TabStop) {
    let next = form.tabs.iter().find(|(at, _)| *at > x + 0.5).copied();
    // Where the other lines start is a stop too.
    let left = Some((form.left, TabStop::default()));
    let left = left.filter(|(at, _)| form.first < 0. && *at > x + 0.5);
    let next = match (next, left) {
        (Some(next), Some(left)) if left.0 < next.0 => Some(left),
        (next, left) => next.or(left),
    };
    next.unwrap_or_else(|| {
        let at = ((x / TAB_STOP + 0.01).floor() + 1.) * TAB_STOP;
        (at, TabStop::default())
    })
}

fn width(text: &str, style: &TextStyle, house: folio_format::HouseStyle) -> f32 {
    let font = style.look.font.unwrap_or(house.font);
    let size = style.look.size.map_or(house.size, TextSize::points);
    folio_print::text_width(text, font, size, style.bold)
}

/// A line of Folio starts at its first letter: the space that Word has before it becomes the
/// place where the line starts, in a page that is `room` wide.
pub(super) fn start_at_first_letter(
    items: &mut Vec<Inline>,
    house: folio_format::HouseStyle,
    form: &mut Form,
    room: f32,
) {
    let is_space = |ch: char| matches!(ch, ' ' | '\t');
    if matches!(
        form.alignment,
        Some(BlockAlignment::Center | BlockAlignment::Right)
    ) {
        return;
    }
    let mut x = form.left + form.first;
    let mut last = TabStop::default();
    let mut is_moved = false;
    let mut after = 0;
    for item in items.iter_mut() {
        if matches!(item, Inline::Comment(_)) {
            after += 1;
            continue;
        }
        let Inline::Text(text, style) = item else {
            break;
        };
        // One to sign on stays.
        if style.underline && text.starts_with(is_space) {
            break;
        }
        let length = text.len() - text.trim_start_matches(is_space).len();
        for part in text[..length].split_inclusive('\t') {
            x += width(part.trim_end_matches('\t'), style, house);
            if part.ends_with('\t') {
                (x, last) = stop_after(form, x);
            }
            is_moved = true;
        }
        text.drain(..length);
        if !text.is_empty() {
            break;
        }
        after += 1;
    }
    if !is_moved || after == items.len() {
        return;
    }
    items.retain(|item| !matches!(item, Inline::Text(text, _) if text.is_empty()));
    let rest = plain(items);
    let head = rest.split('\t').next().unwrap_or("");
    match last.alignment {
        TabAlignment::Left | TabAlignment::Decimal => form.first = x - form.left,
        alignment if head.len() < rest.len() => {
            let style = items.iter().find_map(|item| match item {
                Inline::Text(_, style) => Some(*style),
                _ => None,
            });
            let part = if alignment == TabAlignment::Center {
                0.5
            } else {
                1.
            };
            let own = width(head, &style.unwrap_or_default(), house) * part;
            form.first = (x - own).max(0.) - form.left;
        }
        TabAlignment::Center => {
            (form.left, form.first) = ((2. * x - room).max(0.), 0.);
            form.right = (room - 2. * x).max(0.);
            form.alignment = Some(BlockAlignment::Center);
        }
        TabAlignment::Right => {
            (form.left, form.first) = (0., 0.);
            form.right = (room - x).max(0.);
            form.alignment = Some(BlockAlignment::Right);
        }
    }
}

/// Underlined space is a line to write on: `_` for spaces, and for tabs a tab stop with a line.
/// `start` is where the text starts, in points from the margin.
pub(super) fn lines_to_write_on(
    items: Vec<Inline>,
    house: folio_format::HouseStyle,
    start: f32,
    form: &mut Form,
) -> Vec<Inline> {
    let is_blank = |text: &str| !text.is_empty() && text.trim().is_empty();
    let is_line = |item: &Inline| matches!(item, Inline::Text(text, style) if style.underline && text.contains('\t'));
    let has_tabs = items.iter().any(is_line);
    let mut out = Vec::new();
    let mut x = start;
    let mut own: Vec<(f32, TabStop)> = Vec::new();
    // Whether what was written last is such a line, and whether the text that comes next ends at
    // its stop.
    let (mut is_open, mut ends_there) = (false, false);
    for item in items {
        let Inline::Text(text, style) = item else {
            is_open = false;
            out.push(item);
            continue;
        };
        let plain = TextStyle {
            underline: false,
            ..style
        };
        let mut parts = text.split('\t').peekable();
        while let Some(part) = parts.next() {
            let is_before_tab = has_tabs && parts.peek().is_some();
            if style.underline && is_blank(part) && (is_before_tab || is_open) {
                // The line of the tab beside it is there, too.
            } else if style.underline && part.len() > 2 {
                let first = part.len() - part.trim_start().len();
                let last = part.trim_end().len().max(first);
                for (part, style) in [
                    (&part[..first], plain),
                    (&part[first..last], style),
                    (&part[last..], plain),
                ] {
                    let count = part.chars().count();
                    match is_blank(part) && count > 2 {
                        true => push_text(&mut out, &"_".repeat((count / 2).max(3)), style),
                        false => push_text(&mut out, part, style),
                    }
                }
            } else {
                push_text(&mut out, part, style);
            }
            if !part.is_empty() {
                is_open &= is_blank(part);
            }
            if has_tabs && !ends_there && !part.is_empty() {
                x += width(part, &style, house);
            }
            if parts.peek().is_none() {
                continue;
            }
            if has_tabs {
                let (at, mut stop) = stop_after(form, x);
                x = at;
                ends_there = stop.alignment != Default::default();
                if style.underline {
                    stop.fill = Some(TabFill::Underline);
                    if is_open && let Some(last) = own.last_mut() {
                        *last = (at, stop);
                        continue;
                    }
                }
                own.push((at, stop));
            }
            is_open = style.underline;
            push_text(&mut out, "\t", plain);
        }
    }
    if has_tabs {
        // No line starts with a tab, so there the signs themselves are the line.
        if let Some(Inline::Text(text, style)) = out.first_mut()
            && text.starts_with('\t')
            && own
                .first()
                .is_some_and(|(_, stop)| stop.fill == Some(TabFill::Underline))
        {
            let (at, _) = own.remove(0);
            let count = (at - start) / width("_", style, house);
            text.replace_range(..1, &"_".repeat((count.round() as usize).clamp(3, 200)));
        }
        form.tabs = own;
    }
    out
}

/// The space around words has no look: a piece starts and ends at a word, and
/// goes on over the space between two that look alike.
fn with_looks_around_words(items: &[Inline]) -> Vec<Inline> {
    let mut parts = Vec::new();
    for item in items {
        match item {
            Inline::Text(text, style) if !style.look.is_empty() => {
                let start = text.len() - text.trim_start().len();
                let end = text.trim_end().len().max(start);
                let plain = TextStyle {
                    look: TextLook::default(),
                    ..*style
                };
                for (text, style) in [
                    (&text[..start], plain),
                    (&text[start..end], *style),
                    (&text[end..], plain),
                ] {
                    if !text.is_empty() {
                        parts.push(Inline::Text(text.into(), style));
                    }
                }
            }
            item => parts.push(item.clone()),
        }
    }
    let mut result: Vec<Inline> = Vec::new();
    let mut space = 0;
    let mut last = TextLook::default();
    for item in parts {
        if matches!(&item, Inline::Text(text, _) if text.trim().is_empty()) {
            space += 1;
            result.push(item);
            continue;
        }
        let look = own_look(&item);
        if look == last {
            let start = result.len() - space;
            for item in &mut result[start..] {
                if let Inline::Text(_, style) = item {
                    style.look = look;
                }
            }
        }
        (space, last) = (0, look);
        result.push(item);
    }
    let mut merged = Vec::new();
    for item in result {
        match item {
            Inline::Text(text, style) => push_text(&mut merged, &text, style),
            item => merged.push(item),
        }
    }
    merged
}

fn own_look(item: &Inline) -> TextLook {
    match item {
        Inline::Text(_, style) => style.look,
        Inline::Link(label, _) => label.first().map(own_look).unwrap_or_default(),
        _ => TextLook::default(),
    }
}

/// How most of the text of a line looks, whether all of it is bold, and how long it is. What is
/// not on all of it, small capitals and a colour behind it, stays with its pieces.
pub(super) fn whole_look(items: &[Inline]) -> (TextLook, bool, usize) {
    let mut parts = Vec::new();
    for item in items {
        match item {
            Inline::Text(text, style) => parts.push((text, style)),
            Inline::Link(label, _) => {
                parts.extend(label.iter().filter_map(|item| match item {
                    Inline::Text(text, style) => Some((text, style)),
                    _ => None,
                }));
            }
            _ => {}
        }
    }
    let length = |text: &str| text.chars().filter(|sign| !sign.is_whitespace()).count();
    parts.retain(|(text, style)| length(text) > 0 && !style.code);
    let each = || parts.iter().map(|(text, style)| (style.look, length(text)));
    let look = TextLook {
        color: most_of(each().filter_map(|(look, count)| Some((look.color?, count)))),
        font: most_of(each().filter_map(|(look, count)| Some((look.font?, count)))),
        size: most_of(each().filter_map(|(look, count)| Some((look.size?, count)))),
        fill: None,
        small_caps: !parts.is_empty() && each().all(|(look, _)| look.small_caps),
        language: parts
            .first()
            .and_then(|(_, style)| style.look.language)
            .filter(|own| each().all(|(look, _)| look.language == Some(*own))),
        bold: None,
    };
    let is_bold = !parts.is_empty() && parts.iter().all(|(_, style)| style.bold);
    // A picture alone still has a place.
    let pictures = items.iter().filter(|item| matches!(item, Inline::Image(_)));
    let length = each().map(|(_, count)| count).sum::<usize>() + pictures.count();
    (look, is_bold, length)
}

/// Leaves in each piece only what its line does not have.
pub(super) fn relative(items: &mut [Inline], line: TextLook) {
    for item in items {
        match item {
            Inline::Text(_, style) => {
                style.look = match style.code {
                    true => TextLook::default(),
                    false => style.look.beyond(line),
                };
            }
            Inline::Link(label, _) => relative(label, line),
            _ => {}
        }
    }
}

/// The parts of the look that all of the line has, taken from its text.
fn take_look(items: &mut [Inline]) -> TextLook {
    let common = |a: TextLook, b: TextLook| TextLook {
        color: a.color.filter(|_| a.color == b.color),
        font: a.font.filter(|_| a.font == b.font),
        size: a.size.filter(|_| a.size == b.size),
        fill: None,
        small_caps: a.small_caps && b.small_caps,
        language: a.language.filter(|_| a.language == b.language),
        bold: None,
    };
    let look = items
        .iter()
        .filter(|item| !matches!(item, Inline::Text(text, _) if text.trim().is_empty()))
        .map(own_look)
        .reduce(common)
        .unwrap_or_default();
    drop_look(items, look);
    look
}

fn drop_look(items: &mut [Inline], look: TextLook) {
    for item in items {
        match item {
            Inline::Text(_, style) => style.look = style.look.beyond(look),
            Inline::Link(label, _) => drop_look(label, look),
            _ => {}
        }
    }
}

pub(super) fn without_color(mut items: Vec<Inline>) -> Vec<Inline> {
    for item in &mut items {
        if let Inline::Text(_, style) = item {
            style.look.color = None;
        }
    }
    items
}

fn render(
    items: &[Inline],
    context: Context,
    in_link: bool,
    out: &mut String,
    changes: &mut Changes,
) {
    if in_link {
        return render_piece(items, context, true, false, out, changes);
    }
    for piece in items.chunk_by(|a, b| own_look(a) == own_look(b)) {
        let look = own_look(&piece[0]);
        if look.is_empty() {
            let start = std::ptr::eq(piece.as_ptr(), items.as_ptr());
            render_piece(piece, context, false, start, out, changes);
        } else {
            let mut piece = piece.to_vec();
            drop_look(&mut piece, look);
            out.push('[');
            render_piece(&piece, context, false, false, out, changes);
            write!(out, "]{{{look}}}").unwrap();
        }
    }
}

/// Text of one look. What does not start the line may stand in brackets.
fn render_piece(
    items: &[Inline],
    context: Context,
    in_link: bool,
    line_start: bool,
    out: &mut String,
    changes: &mut Changes,
) {
    if let [Inline::Text(text, style)] = items
        && *style == TextStyle::default()
        && !in_link
        && line_start
    {
        if !matches!(context, Context::Cell)
            && !text.contains('|')
            && !text.starts_with('\u{feff}')
            && !text.contains(NUMBERS.map(|(sign, _)| sign))
            && plain_paragraph(text)
        {
            // Keep punctuation that already parses as ordinary text.
            out.push_str(text);
        } else {
            escape(text, context, true, false, false, out);
        }
        return;
    }

    let mut markers = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match item {
            Inline::Text(text, style) => {
                let desired = marks(*style);
                let start = text.len() - text.trim_start_matches(char::is_whitespace).len();
                let end = text.trim_end_matches(char::is_whitespace).len().max(start);
                let next = match items.get(index + 1) {
                    Some(Inline::Text(_, next)) => marks(*next),
                    _ => Vec::new(),
                };
                if start > 0 {
                    // No mark can stand after the spaces at the end of a line.
                    let is_end = end == start && index + 1 == items.len();
                    let retained = match is_end {
                        true => 0,
                        false => across_space(&markers, &desired),
                    };
                    changes.style |= !is_end && is_seen(&desired[retained..]);
                    close(out, &mut markers, retained);
                    out.push_str(&text[..start]);
                }
                if end > start {
                    let wanted = common(&markers, &desired);
                    close(out, &mut markers, wanted);
                    for &mark in &desired[wanted..] {
                        out.push_str(mark);
                        markers.push(mark);
                    }
                    let body = &text[start..end];
                    if style.code && !body.contains('`') {
                        out.push('`');
                        if context == Context::Cell {
                            out.push_str(&body.replace('|', "\\|"));
                        } else {
                            out.push_str(body);
                        }
                        out.push('`');
                    } else {
                        changes.style |= style.code;
                        let start_of_line = index == 0 && line_start && markers.is_empty();
                        // A bracket could end the link or piece it stands in.
                        let in_link = in_link || !line_start;
                        if body.ends_with('!')
                            && matches!(items.get(index + 1), Some(Inline::Link(..)))
                        {
                            escape(
                                &body[..body.len() - 1],
                                context,
                                start_of_line,
                                in_link,
                                style.script != Script::Normal,
                                out,
                            );
                            out.push_str("\\!");
                        } else {
                            escape(
                                body,
                                context,
                                start_of_line,
                                in_link,
                                style.script != Script::Normal,
                                out,
                            );
                        }
                    }
                }
                if end < text.len() {
                    let retained = across_space(&markers, &next);
                    changes.style |= is_seen(&desired[retained..]);
                    close(out, &mut markers, retained);
                    out.push_str(&text[end..]);
                }
            }
            Inline::Link(label, target) => {
                close(out, &mut markers, 0);
                if in_link
                    || label.is_empty()
                    || !label.iter().all(|item| matches!(item, Inline::Text(..)))
                {
                    changes.link = true;
                    let label = plain(label).replace(['\n', '\u{c}'], " ");
                    escape(&label, context, false, false, false, out);
                } else if let [Inline::Text(text, style)] = &label[..]
                    && *style == TextStyle::default()
                    && bare_address(out, text, target)
                {
                    // A hyperlink showing its own address is a bare address.
                    out.push_str(text);
                } else {
                    out.push('[');
                    let mut label = label.clone();
                    drop_look(&mut label, own_look(item));
                    render(&label, context, true, out, changes);
                    out.push_str("](");
                    out.push_str(target);
                    out.push(')');
                }
            }
            Inline::Note(source, _) => {
                close(out, &mut markers, 0);
                out.push_str(source);
            }
            Inline::Image(image) => {
                close(out, &mut markers, 0);
                image.write(out);
            }
            Inline::Comment(_) => {}
            Inline::Break
            | Inline::Page
            | Inline::Apart(..)
            | Inline::FieldStart
            | Inline::FieldSeparator
            | Inline::FieldEnd
            | Inline::Instruction(_) => {
                unreachable!("structural inline was split before rendering")
            }
        }
    }
    close(out, &mut markers, 0);
}

fn without_styles(items: &[Inline]) -> Vec<Inline> {
    let mut result = Vec::new();
    for item in items {
        match item {
            Inline::Text(text, _) => push_text(&mut result, text, TextStyle::default()),
            Inline::Link(label, target) => {
                result.push(Inline::Link(without_styles(label), target.clone()))
            }
            Inline::Note(..) | Inline::Image(_) => result.push(item.clone()),
            _ => {}
        }
    }
    result
}

fn line_text(items: &[Inline]) -> String {
    plain(items).replace(['\n', '\u{c}'], " ")
}

fn line_matches(items: &[Inline], context: Context, source: &str) -> bool {
    let expected = line_text(items);
    let mut source = std::borrow::Cow::from(source);
    for (sign, field) in NUMBERS.iter().filter(|(sign, _)| expected.contains(*sign)) {
        source = source.replace(field, sign.encode_utf8(&mut [0; 4])).into();
    }
    let trim = |text: &str| match context {
        Context::Prose => text.len() - text.trim_start_matches([' ', '\t']).len(),
        _ => 0,
    };
    // Nobody sees the spaces at the end of a line, and no mark can stand after them.
    let expected = expected[trim(&expected)..].trim_end_matches([' ', '\t']);
    if expected.is_empty() {
        let has_picture = items.iter().any(|item| matches!(item, Inline::Image(_)));
        return has_picture || source.trim_matches([' ', '\t']).is_empty();
    }
    let scaffold = match context {
        Context::Prose => format!("\n{source}"),
        Context::Heading => format!("# {source}"),
        Context::Item => format!("1. {source}"),
        Context::Quote => format!("> {source}"),
        Context::Note => format!("x{source}"),
        Context::Cell => format!("| {source} |"),
    };
    let parsed = parse(&scaffold);
    let Some(block) = parsed.blocks().find(|node| node.kind() != Kind::Blank) else {
        return false;
    };
    let kind = match context {
        Context::Prose | Context::Note => Kind::Paragraph,
        Context::Heading => Kind::Heading(1),
        Context::Item => Kind::Clause,
        Context::Quote => Kind::Quote,
        Context::Cell => Kind::Table,
    };
    if block.kind() != kind {
        return false;
    }
    let projected: String = block
        .visible_runs()
        .iter()
        .filter(|run| matches!(run.kind, RunKind::Visible(_)))
        .map(|run| &scaffold[run.source.clone()])
        .collect();
    let projected = projected.trim_end_matches([' ', '\t']);
    if context == Context::Item {
        projected.strip_prefix("1. ") == Some(expected)
    } else if context == Context::Note {
        projected.strip_prefix('x') == Some(expected)
    } else if context == Context::Cell {
        projected == expected.trim_matches([' ', '\t'])
    } else {
        projected == expected
    }
}

fn marks(style: TextStyle) -> Vec<&'static str> {
    [
        (style.bold, "**"),
        (style.italic, "*"),
        (style.underline, "__"),
        (style.strike, "~~"),
        (style.highlight, "=="),
        (style.script != Script::Normal, script_mark(style.script)),
    ]
    .into_iter()
    .filter_map(|(on, mark)| on.then_some(mark))
    .collect()
}

fn script_mark(script: Script) -> &'static str {
    match script {
        Script::Normal => "",
        Script::Super => "^",
        Script::Sub => "~",
    }
}

/// Whether one of these is there to see on a space.
fn is_seen(marks: &[&str]) -> bool {
    marks.iter().any(|mark| matches!(*mark, "__" | "~~" | "=="))
}

fn across_space(left: &[&str], right: &[&str]) -> usize {
    let count = common(left, right);
    count - usize::from(matches!(left[..count].last(), Some(&("^" | "~"))))
}

fn common(left: &[&str], right: &[&str]) -> usize {
    left.iter().zip(right).take_while(|(a, b)| a == b).count()
}

fn close(out: &mut String, markers: &mut Vec<&str>, keep: usize) {
    for marker in markers.drain(keep..).rev() {
        out.push_str(marker);
    }
}

/// Whether `text`, written after `out`, reads back as one `Autolink` to `target`.
fn bare_address(out: &str, text: &str, target: &str) -> bool {
    let before = out.chars().next_back().map_or(String::new(), String::from);
    let parsed = parse(&format!("{before}{text}"));
    parsed.block(0).is_some_and(|block| {
        block.children().any(|node| {
            node.kind() == Kind::Autolink
                && node.span() == (before.len()..before.len() + text.len())
        })
    }) && folio_format::autolink_href(text) == target
}

fn plain_paragraph(text: &str) -> bool {
    let parsed = parse(text);
    let Some(block) = parsed
        .block(0)
        .filter(|block| block.kind() == Kind::Paragraph)
    else {
        return false;
    };
    let mut at = 0;
    for run in block.visible_runs() {
        if let RunKind::Visible(style) = run.kind {
            if style != TextStyle::default() || run.source.start != at {
                return false;
            }
            at = run.source.end;
        }
    }
    at == text.len()
}

fn escape(
    text: &str,
    context: Context,
    line_start: bool,
    in_link: bool,
    script: bool,
    out: &mut String,
) {
    let line_start = line_start && context != Context::Note;
    let numeric_dot = if line_start
        && text.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && let Some((token, _)) = text.split_once(' ')
        && literal_number(token)
    {
        token.find('.')
    } else {
        None
    };
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if let Some((_, field)) = NUMBERS.iter().find(|(sign, _)| *sign == ch) {
            out.push_str(field);
            continue;
        }
        let next = chars.peek().map(|&(_, ch)| ch);
        let rest = &text[at..];
        let structural = line_start && at == 0;
        let escape = match ch {
            '\\' => true,
            '*' | '`' | '^' | '~' => true,
            '_' | '=' => next == Some(ch) || text[..at].ends_with(ch),
            '[' | ']' => in_link || ch == '[',
            // What could be a field or a group of words.
            '{' => {
                matches!(next, Some('{' | '#'))
                    || rest
                        .split('}')
                        .next()
                        .is_some_and(|text| text.contains('='))
            }
            '|' => matches!(context, Context::Cell | Context::Prose),
            '#' => {
                structural
                    && (rest.starts_with("#. ") || rest.trim_start_matches('#').starts_with(' '))
            }
            '(' => {
                structural
                    && rest
                        .split_once(' ')
                        .is_some_and(|(token, _)| literal_number(token))
            }
            '-' => structural && rest.starts_with("- "),
            ':' => structural && (rest.starts_with("::: ") || rest.trim_end() == ":::"),
            '>' => structural && rest.starts_with("> "),
            '.' => numeric_dot == Some(at),
            _ => script && ch.is_whitespace() && !matches!(ch, '\r' | '\n'),
        };
        if escape {
            out.push('\\');
        }
        out.push(ch);
    }
}

pub(super) fn plain(items: &[Inline]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            Inline::Text(text, _) => out.push_str(text),
            Inline::Link(items, _) => out.push_str(&plain(items)),
            Inline::Break => out.push('\n'),
            Inline::Page => out.push('\u{c}'),
            Inline::Image(image) => out.push_str(&image.alt),
            Inline::Note(source, _) => out.push_str(source),
            Inline::Comment(_)
            | Inline::Apart(..)
            | Inline::FieldStart
            | Inline::FieldSeparator
            | Inline::FieldEnd
            | Inline::Instruction(_) => {}
        }
    }
    out
}

pub(super) fn literal(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if matches!(ch, '\\' | '[' | ']' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub(super) fn target(url: &str) -> String {
    let mut out = String::new();
    for ch in url.chars() {
        match ch {
            ' ' => out.push_str("%20"),
            '\t' => out.push_str("%09"),
            ch => {
                if matches!(ch, '\\' | '(' | ')' | '"' | '|') {
                    out.push('\\');
                }
                out.push(ch);
            }
        }
    }
    out
}

/// Where a text of another program goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextPlace {
    /// Lines of its own.
    Line,
    /// After a bullet or a number.
    Item,
    /// In a cell of a table.
    Cell,
}

/// Folio Text that shows these words with their looks and their links. A line ending in them is
/// one here, or a line of the cell. Only lines of their own can have an `align`.
pub fn write_text(
    runs: &[(String, TextStyle, Option<String>)],
    place: TextPlace,
    align: Option<&str>,
) -> String {
    let mut lines = vec![Vec::new()];
    for (text, style, link) in runs {
        for (index, words) in text.split('\n').enumerate() {
            if index > 0 {
                lines.push(Vec::new());
            }
            let items = lines.last_mut().expect("there is one");
            match link {
                Some(link) if !words.is_empty() => {
                    let mut label = Vec::new();
                    push_text(&mut label, words, *style);
                    items.push(Inline::Link(label, target(link)));
                }
                _ => push_text(items, words, *style),
            }
        }
    }
    let write = |items: &[Inline], context| {
        source(items, context, "", &mut Changes::default()).unwrap_or_else(|_| plain(items))
    };
    let context = match place {
        TextPlace::Line => Context::Prose,
        TextPlace::Item => Context::Item,
        TextPlace::Cell => Context::Cell,
    };
    if place != TextPlace::Line {
        let mut items = Vec::new();
        for (index, line) in lines.into_iter().enumerate() {
            if index > 0 {
                items.push(Inline::Break);
            }
            items.extend(line);
        }
        return write(&items, context);
    }
    let lines = lines.iter().map(|items| {
        let mut items = with_looks_around_words(items);
        let look = take_look(&mut items);
        let text = write(&items, context);
        let align = align.map(|align| format!("align={align}"));
        let look = (!look.is_empty()).then(|| look.to_string());
        let words: Vec<_> = align.into_iter().chain(look).collect();
        match text.is_empty() || words.is_empty() {
            true => text,
            false => format!("{} {{{}}}", text.trim_end_matches(' '), words.join(" ")),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The words of an item, and the language that they are marked with.
pub(super) fn marked(item: &mut Inline) -> Option<super::languages::Part<'_>> {
    match item {
        Inline::Text(text, style) => Some((text.as_str(), &mut style.look.language)),
        _ => None,
    }
}
