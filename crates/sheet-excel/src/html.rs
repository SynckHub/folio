//! Cells that another program, such as Excel or Google Sheets, copied as a
//! part of a page.
use crate::copying::CopiedFormula;
use std::{collections::HashMap, sync::Arc};

use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use sheet_core::{Clip, Copied};
use sheet_format::{Attribute, Cells, Emphasis, Input, Look, Marked, ONLY_MARKS, is_address};

/// Copied cells, if the page is a table and nothing else. `read` says what a
/// text means.
pub fn read_html(
    fragment: &str,
    context: Option<&str>,
    read: impl Fn(&str) -> Input,
) -> Option<Clip> {
    let mut page = Page::default();
    if let Some(context) = context {
        // Only its styles: the rest of the page was not copied.
        page.is_context = true;
        page = tokens(page, context);
        page.is_context = false;
    }
    let mut page = tokens(page, fragment);
    page.end_cell();
    if page.has_other || page.cells.is_empty() {
        return None;
    }
    let rules = rules(&page.styles);
    let height = page.cells.iter().map(|cell| cell.at.last_row).max()?;
    let width = page.cells.iter().map(|cell| cell.at.last_column).max()?;
    if u64::from(height) * u64::from(width) > 2_000_000 {
        return None;
    }
    let sizes = page.cells.iter().filter_map(|cell| {
        let size = css_of(cell, &rules).remove("font-size")?;
        points(&size)
    });
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for size in sizes {
        *counts.entry(size).or_default() += 1;
    }
    // The size of most of them is what they call a plain text.
    let plain = counts
        .into_iter()
        .max_by_key(|(size, count)| (*count, *size));
    let plain = plain.map(|(size, _)| size);

    let empty = Copied {
        look: Some(Look::default()),
        ..Copied::default()
    };
    let mut rows = vec![vec![empty; width as usize]; height as usize];
    let mut merges = Vec::new();
    for cell in &page.cells {
        let css = css_of(cell, &rules);
        let mut look = look_of(&css, plain);
        if cell.is_heading {
            look.set(Attribute::Bold, "yes");
        }
        let mut input = read(&cell.text);
        if let Some(number) = cell.number {
            input = match input {
                Input::Number(_, format) => Input::Number(number, format),
                Input::Boolean(value) => Input::Boolean(value),
                _ => Input::Number(number, None),
            };
        }
        let format = cell.format.clone().or_else(|| {
            let format = css.get("mso-number-format")?;
            Some(unescaped(format))
        });
        match format.as_deref().map(format_named) {
            Some(Some("@")) => input = Input::Text(cell.text.clone()),
            Some(Some(format)) => {
                let _ = look.try_set(Attribute::Format, format);
            }
            _ => {
                if let Input::Number(_, Some(format)) = &input {
                    look.set_spelled_format(format);
                }
            }
        }
        if cell.text.is_empty() {
            input = Input::Empty;
        }
        if let Input::Number(_, format) = &mut input {
            *format = look.get(Attribute::Format).map(str::to_string);
        }
        if !cell.at.is_single() && !css.get("mso-ignore").is_some_and(|v| v.contains("colspan")) {
            merges.push(cell.at);
        }
        let place = &mut rows[cell.at.row as usize - 1][cell.at.column as usize - 1];
        *place = Copied {
            value: input.clone(),
            input,
            look: Some(look),
        };
    }
    Some(Clip::new(rows, merges))
}

/// What one sees of a cell, besides its own look.
#[derive(Default)]
pub struct Seen {
    pub text: String,
    /// The look that it has because of a value.
    pub by_value: Option<Arc<Look>>,
    /// Where it leads to.
    pub link: Option<String>,
    pub formula: Option<CopiedFormula>,
}

/// Cells for other programs, as Excel writes them. `seen` is by the row and the
/// column in the clip from 0.
pub fn write_html(clip: &Clip, seen: impl Fn(usize, usize) -> Seen) -> String {
    let mut html = String::from(
        "<html xmlns:x=\"urn:schemas-microsoft-com:office:excel\"><head><meta charset=\"utf-8\"></head>\
         <body><!--StartFragment--><table>",
    );
    for (row, cells) in clip.rows.iter().enumerate() {
        html += "<tr>";
        for (column, cell) in cells.iter().enumerate() {
            let at = (row as u32 + 1, column as u32 + 1);
            let mut spans = String::new();
            if let Some(merge) = clip.merges.iter().find(|merge| merge.contains(at.0, at.1)) {
                if (merge.row, merge.column) != at {
                    continue;
                }
                spans = format!(
                    " rowspan={} colspan={}",
                    merge.last_row - merge.row + 1,
                    merge.last_column - merge.column + 1
                );
            }
            let number = match &cell.value {
                Input::Number(number, _) => format!(" x:num=\"{number}\""),
                _ => String::new(),
            };
            let Seen {
                text: shown,
                by_value,
                link,
                formula,
            } = seen(row, column);
            let mut look = cell.look.clone().unwrap_or_default();
            for (attribute, value) in by_value.iter().flat_map(|look| look.iter()) {
                look.set(attribute, value);
            }
            let mut style = css_for(&look);
            // Digits that are a text stay one. A formula in such a cell would be a text too.
            if formula.is_none()
                && matches!(&cell.value, Input::Text(text) if Input::parse(text) != cell.value)
            {
                style += "mso-number-format:\"\\@\";";
            }
            let style = match &*style {
                "" => String::new(),
                style => format!(" style='{style}'"),
            };
            let mut text = match &cell.input {
                Input::Marked(marked) if marked.text() == shown => marked_html(marked),
                _ => escaped(&shown),
            };
            if !text.is_empty() {
                text = tagged(text, look.marks() & ONLY_MARKS);
            }
            // A section is nowhere else.
            if let Some(link) = link.filter(|link| is_address(link)) {
                text = format!("<a href=\"{}\">{text}</a>", escaped(&link));
            }
            let formula = formula.map_or_else(String::new, |formula| {
                let fills = formula
                    .fills
                    .map(|cells| format!(" x:arrayrange=\"{cells}\""));
                let text = formula
                    .text
                    .map(|text| format!(" x:fmla=\"={}\"", escaped(&text)));
                fills.unwrap_or_default() + &text.unwrap_or_default()
            });
            html += &format!("<td{spans}{number}{formula}{style}>{text}</td>");
        }
        html += "</tr>";
    }
    html + "</table><!--EndFragment--></body></html>"
}

fn marked_html(marked: &Marked) -> String {
    let text = marked.text();
    let mut html = String::new();
    let mut at = 0;
    for (range, emphasis) in marked.runs() {
        html += &escaped(&text[at..range.start]);
        html += &tagged(escaped(&text[range.clone()]), *emphasis);
        at = range.end;
    }
    html + &escaped(&text[at..])
}

/// Words with the tags of their marks around them.
fn tagged(words: String, emphasis: Emphasis) -> String {
    let tags = [
        (Emphasis::CODE, "code"),
        (Emphasis::SUBSCRIPT, "sub"),
        (Emphasis::SUPERSCRIPT, "sup"),
        (Emphasis::HIGHLIGHT, "mark"),
        (Emphasis::STRIKE, "s"),
        (Emphasis::UNDERLINE, "u"),
        (Emphasis::ITALIC, "i"),
        (Emphasis::BOLD, "b"),
    ];
    let tags = tags.iter().filter(|(one, _)| emphasis.has(*one));
    tags.fold(words, |words, (_, tag)| format!("<{tag}>{words}</{tag}>"))
}

fn escaped(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        match c {
            '&' => escaped += "&amp;",
            '<' => escaped += "&lt;",
            '>' => escaped += "&gt;",
            '"' => escaped += "&quot;",
            '\n' => escaped += "<br>",
            c => escaped.push(c),
        }
    }
    escaped
}

fn css_for(look: &Look) -> String {
    let mut css = String::new();
    for (attribute, value) in look.iter() {
        let on = value == "yes";
        let side = |name: &str| {
            let (style, color) = value.split_once(' ').unwrap_or((value, "windowtext"));
            let line = match style {
                "medium" => "1pt solid",
                "thick" => "2pt solid",
                "double" => "2pt double",
                "dotted" => ".5pt dotted",
                "dashed" => ".5pt dashed",
                _ => ".5pt solid",
            };
            match style {
                "none" => String::new(),
                _ => format!("border{name}:{line} {color};"),
            }
        };
        css += &match attribute {
            Attribute::Bold if on => "font-weight:700;".into(),
            Attribute::Italic if on => "font-style:italic;".into(),
            Attribute::Underline if on => "text-decoration:underline;".into(),
            Attribute::Strike if on => "text-decoration:line-through;".into(),
            Attribute::Wrap if on => "white-space:normal;".into(),
            Attribute::Size => format!("font-size:{value}pt;"),
            Attribute::Color if value != "none" => format!("color:{value};"),
            Attribute::Fill if value != "none" => format!("background:{value};"),
            Attribute::Align if ["left", "center", "right", "justify"].contains(&value) => {
                format!("text-align:{value};")
            }
            Attribute::Vertical => format!("vertical-align:{value};"),
            // It counts the other way round.
            Attribute::Turn => match value.parse::<i32>() {
                Ok(degrees) => format!("mso-rotate:{};", -degrees),
                Err(_) => String::new(),
            },
            Attribute::Border => side(""),
            Attribute::Top => side("-top"),
            Attribute::Right => side("-right"),
            Attribute::Bottom => side("-bottom"),
            Attribute::Left => side("-left"),
            Attribute::Format if value != "none" => {
                let mut format = String::new();
                for c in value.chars() {
                    match c {
                        '"' | '\'' | '<' | '&' => format += &format!("\\{:04x}", c as u32),
                        c if c.is_ascii_punctuation() || c == ' ' => {
                            format.push('\\');
                            format.push(c);
                        }
                        c => format.push(c),
                    }
                }
                format!("mso-number-format:\"{format}\";")
            }
            _ => String::new(),
        };
    }
    css
}

fn tokens(page: Page, html: &str) -> Page {
    let mut buffer = BufferQueue::default();
    buffer.push_back(html.into());
    let mut tokenizer = Tokenizer::new(page, Default::default());
    let _ = tokenizer.feed(&mut buffer);
    tokenizer.end();
    tokenizer.sink
}

struct PageCell {
    at: Cells,
    text: String,
    class: String,
    style: String,
    is_heading: bool,
    /// The number behind what it shows, and its format, if they are said.
    number: Option<f64>,
    format: Option<String>,
}

#[derive(Default)]
struct Page {
    cells: Vec<PageCell>,
    open: Option<PageCell>,
    row: u32,
    column: u32,
    /// How many more rows a cell above takes, by column.
    taken: HashMap<u32, u32>,
    styles: String,
    in_style: bool,
    /// What a browser does not show.
    in_head: bool,
    is_context: bool,
    has_other: bool,
    row_class: String,
}

impl Page {
    fn end_cell(&mut self) {
        if let Some(mut cell) = self.open.take() {
            cell.text = cell.text.trim_matches([' ', '\n']).replace('\u{a0}', " ");
            self.cells.push(cell);
        }
    }

    fn start(&mut self, tag: &Tag) {
        let attribute = |name: &str| {
            let mut all = tag.attrs.iter();
            all.find(|attribute| attribute.name.local.as_ref() == name)
                .map(|attribute| attribute.value.to_string())
        };
        match &*tag.name {
            "style" => self.in_style = true,
            "title" | "xml" | "script" => self.in_head = true,
            "tr" => {
                self.end_cell();
                self.row += 1;
                self.column = 0;
                self.taken.retain(|_, rows| {
                    *rows -= 1;
                    *rows > 0
                });
                self.row_class = attribute("class").unwrap_or_default();
            }
            "td" | "th" => {
                self.end_cell();
                if self.row == 0 {
                    self.row = 1;
                }
                self.column += 1;
                while self.taken.contains_key(&self.column) {
                    self.column += 1;
                }
                let span = |name| {
                    let span = attribute(name).and_then(|span| span.trim().parse().ok());
                    span.unwrap_or(1u32).clamp(1, 20_000)
                };
                let (rows, columns) = (span("rowspan"), span("colspan"));
                let at = Cells {
                    row: self.row,
                    column: self.column,
                    last_row: self.row + rows - 1,
                    last_column: self.column + columns - 1,
                };
                for column in at.column..=at.last_column {
                    if rows > 1 {
                        self.taken.insert(column, rows);
                    }
                }
                self.column = at.last_column;
                let mut style = attribute("style").unwrap_or_default();
                for (name, property) in [
                    ("align", "text-align"),
                    ("valign", "vertical-align"),
                    ("bgcolor", "background-color"),
                ] {
                    if let Some(value) = attribute(name) {
                        style = format!("{property}:{value};{style}");
                    }
                }
                self.open = Some(PageCell {
                    at,
                    class: attribute("class").unwrap_or_default(),
                    style,
                    is_heading: tag.name.as_ref() == "th",
                    number: attribute("x:num")
                        .or_else(|| {
                            let value = attribute("data-sheets-value")?;
                            Some(member(&value, "3")?.to_owned())
                        })
                        .and_then(|number| number.trim().parse().ok()),
                    format: attribute("data-sheets-numberformat")
                        .and_then(|format| quoted_member(&format, "2")),
                    text: String::new(),
                });
            }
            "br" => {
                if let Some(cell) = &mut self.open {
                    cell.text = cell.text.trim_end_matches(' ').to_owned() + "\n";
                }
            }
            "b" | "strong" => self.add_style("font-weight:bold"),
            "i" | "em" => self.add_style("font-style:italic"),
            "u" => self.add_style("text-decoration:underline"),
            "s" | "strike" | "del" => self.add_style("text-decoration:line-through"),
            "font" => {
                if let Some(color) = attribute("color") {
                    self.add_style(&format!("color:{color}"));
                }
            }
            "span" | "div" | "p" | "a" => {
                if let Some(style) = attribute("style") {
                    self.add_style(&style);
                }
            }
            "img" => self.has_other |= !self.is_context,
            _ => {}
        }
    }

    /// The first words of a cell say how all of it looks.
    fn add_style(&mut self, style: &str) {
        if let Some(cell) = &mut self.open
            && cell.text.trim().is_empty()
        {
            cell.style = format!("{};{style}", cell.style);
        }
    }

    fn text(&mut self, text: &str) {
        if self.in_style {
            self.styles += text;
            return;
        }
        if self.in_head {
            return;
        }
        let Some(cell) = &mut self.open else {
            self.has_other |= !self.is_context && !text.trim().is_empty();
            return;
        };
        for c in text.chars() {
            if matches!(c, ' ' | '\n' | '\r' | '\t') {
                if !cell.text.is_empty() && !cell.text.ends_with([' ', '\n']) {
                    cell.text.push(' ');
                }
            } else {
                cell.text.push(c);
            }
        }
    }
}

impl TokenSink for Page {
    type Handle = ();

    fn process_token(&mut self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => {
                if !self.is_context || &*tag.name == "style" {
                    self.start(&tag);
                }
            }
            Token::TagToken(tag) => match &*tag.name {
                "style" => self.in_style = false,
                "title" | "xml" | "script" => self.in_head = false,
                "td" | "th" | "tr" | "table" => self.end_cell(),
                _ => {}
            },
            Token::CharacterTokens(text) => self.text(&text),
            // Excel puts its styles in a comment of the page.
            Token::CommentToken(text) if self.in_style => self.styles += &text,
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

type Css = HashMap<String, String>;

/// What each class says. Only plain rules are read, as Excel writes them.
fn rules(styles: &str) -> HashMap<String, Css> {
    let mut rules: HashMap<String, Css> = HashMap::new();
    let styles = styles.replace("<!--", " ").replace("-->", " ");
    for rule in styles.split('}') {
        let Some((names, body)) = rule.split_once('{') else {
            continue;
        };
        for name in names.split(',') {
            let name = name.trim().rsplit(['.', ' ']).next().unwrap_or_default();
            let of = rules.entry(name.to_lowercase()).or_default();
            declarations(body, of);
        }
    }
    rules
}

fn declarations(body: &str, css: &mut Css) {
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    let ends = body.char_indices().filter(|(_, c)| {
        let was_escaped = escaped;
        escaped = *c == '\\' && !was_escaped;
        if was_escaped {
            return false;
        }
        match quote {
            Some(open) => {
                if open == *c {
                    quote = None;
                }
                false
            }
            None => {
                if matches!(c, '"' | '\'') {
                    quote = Some(*c);
                }
                *c == ';'
            }
        }
    });
    let ends: Vec<usize> = ends.map(|(at, _)| at).chain([body.len()]).collect();
    for end in ends {
        if let Some((name, value)) = body[start..end].split_once(':') {
            let value = value.trim().to_string();
            let name = name.trim().to_lowercase();
            // One is underlined and struck.
            if name.starts_with("text-decoration")
                && let Some(there) = css.get_mut(&name)
            {
                *there = format!("{there} {value}");
            } else {
                css.insert(name, value);
            }
        }
        start = (end + 1).min(body.len());
    }
}

fn css_of(cell: &PageCell, rules: &HashMap<String, Css>) -> Css {
    let mut css = Css::new();
    let classes = cell.class.split_whitespace().map(str::to_lowercase);
    for name in std::iter::once("td".to_string()).chain(classes) {
        if let Some(rule) = rules.get(&name) {
            css.extend(
                rule.iter()
                    .map(|(name, value)| (name.clone(), value.clone())),
            );
        }
    }
    declarations(&cell.style, &mut css);
    css
}

fn look_of(css: &Css, plain: Option<u32>) -> Look {
    let mut look = Look::default();
    let mut set = |attribute, value: &str| {
        // What cannot be said here is left out.
        let _ = look.try_set(attribute, value);
    };
    let get = |name: &str| css.get(name).map(|value| value.to_lowercase());
    if get("font-weight").is_some_and(|weight| {
        weight == "bold" || weight.parse::<u32>().is_ok_and(|weight| weight >= 600)
    }) {
        set(Attribute::Bold, "yes");
    }
    if get("font-style").is_some_and(|style| style == "italic") {
        set(Attribute::Italic, "yes");
    }
    let line = get("text-decoration").or_else(|| get("text-decoration-line"));
    let line = line.unwrap_or_default();
    if line.contains("underline") {
        set(Attribute::Underline, "yes");
    }
    if line.contains("line-through") {
        set(Attribute::Strike, "yes");
    }
    if let Some(size) = get("font-size").and_then(|size| points(&size))
        && Some(size) != plain
    {
        set(Attribute::Size, &size.to_string());
    }
    if let Some(color) = get("color").and_then(|color| hex(&color))
        && color != "#000000"
    {
        set(Attribute::Color, &color);
    }
    let fill = get("background-color").or_else(|| get("background"));
    if let Some(fill) = fill.and_then(|fill| hex(&fill))
        && fill != "#ffffff"
    {
        set(Attribute::Fill, &fill);
    }
    if let Some(align) = get("text-align")
        && ["left", "center", "right", "justify"].contains(&&*align)
    {
        set(Attribute::Align, &align);
    }
    if let Some(vertical) = get("vertical-align")
        && ["top", "middle"].contains(&&*vertical)
    {
        set(Attribute::Vertical, &vertical);
    }
    if let Some(degrees) = get("mso-rotate").and_then(|degrees| degrees.trim().parse::<i32>().ok())
        && (-90..=90).contains(&degrees)
        && degrees != 0
    {
        set(Attribute::Turn, &(-degrees).to_string());
    }
    if get("white-space").is_some_and(|space| space.starts_with("normal")) {
        set(Attribute::Wrap, "yes");
    }
    for (name, side) in [
        ("top", Attribute::Top),
        ("right", Attribute::Right),
        ("bottom", Attribute::Bottom),
        ("left", Attribute::Left),
    ] {
        let line = get(&format!("border-{name}")).or_else(|| get("border"));
        if let Some(line) = line.and_then(|line| border(&line)) {
            set(side, &line);
        }
    }
    look
}

/// `.5pt solid windowtext` as `thin`.
fn border(line: &str) -> Option<String> {
    let mut width = 1.0;
    let mut style = None;
    let mut color = None;
    for part in split_css(line) {
        let digits = part.trim_end_matches(char::is_alphabetic);
        if let Ok(size) = digits.parse::<f32>() {
            width = if part.ends_with("px") {
                size * 0.75
            } else {
                size
            };
        } else if ["solid", "double", "dotted", "dashed", "hairline", "none"].contains(&&*part) {
            style = Some(part);
        } else {
            color = hex(&part);
        }
    }
    let style = match style.as_deref()? {
        "none" => return None,
        _ if width == 0.0 => return None,
        "double" => "double",
        "dotted" | "hairline" => "dotted",
        "dashed" => "dashed",
        _ if width >= 2.0 => "thick",
        _ if width >= 1.0 && line.contains("pt") => "medium",
        _ => "thin",
    };
    Some(match color.filter(|color| color != "#000000") {
        Some(color) => format!("{style} {color}"),
        None => style.into(),
    })
}

/// The words of a value; `rgb(1, 2, 3)` is one.
fn split_css(text: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut inside = false;
    for c in text.chars() {
        match c {
            '(' => inside = true,
            ')' => inside = false,
            _ => {}
        }
        if c.is_whitespace() {
            if !inside {
                words.push(String::new());
            }
        } else if let Some(word) = words.last_mut() {
            word.push(c);
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

fn points(size: &str) -> Option<u32> {
    let size = size.trim();
    let points = match size.strip_suffix("px") {
        Some(pixels) => pixels.trim().parse::<f32>().ok()? * 0.75,
        None => size.strip_suffix("pt")?.trim().parse().ok()?,
    };
    Some(points.round() as u32).filter(|size| (1..=409).contains(size))
}

/// The names that Excel writes in a style, which are not the colours of a sheet.
const CSS_COLORS: [(&str, &str); 17] = [
    ("aqua", "#00ffff"),
    ("black", "#000000"),
    ("blue", "#0000ff"),
    ("fuchsia", "#ff00ff"),
    ("gray", "#808080"),
    ("green", "#008000"),
    ("lime", "#00ff00"),
    ("maroon", "#800000"),
    ("navy", "#000080"),
    ("olive", "#808000"),
    ("orange", "#ffa500"),
    ("purple", "#800080"),
    ("red", "#ff0000"),
    ("silver", "#c0c0c0"),
    ("teal", "#008080"),
    ("white", "#ffffff"),
    ("yellow", "#ffff00"),
];

fn hex(color: &str) -> Option<String> {
    let word = split_css(color).into_iter().next()?;
    if let Some(inner) = word.strip_prefix("rgb(").and_then(|c| c.strip_suffix(')')) {
        let parts: Vec<u8> = inner.split(',').filter_map(|p| p.parse().ok()).collect();
        let [r, g, b] = parts[..] else {
            return None;
        };
        return Some(format!("#{r:02x}{g:02x}{b:02x}"));
    }
    if word == "windowtext" {
        return Some("#000000".into());
    }
    if word == "none" || word == "transparent" || word == "window" {
        return None;
    }
    let named = CSS_COLORS.iter().find(|(name, _)| *name == word);
    let mut look = Look::default();
    look.try_set(Attribute::Color, named.map_or(&word, |(_, hex)| hex))
        .ok()?;
    look.get(Attribute::Color).map(str::to_string)
}

/// A number format as Excel writes it in a style: `"\#\,\#\#0\.00"`, where
/// `\0022` is a sign by its number.
fn unescaped(format: &str) -> String {
    let format = format.trim();
    let format = format
        .strip_prefix(['"', '\''])
        .and_then(|format| format.strip_suffix(['"', '\'']))
        .unwrap_or(format);
    let mut text = String::new();
    let mut rest = format;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c != '\\' {
            text.push(c);
            continue;
        }
        let code = rest
            .get(..4)
            .filter(|code| code.starts_with('0') && code.bytes().all(|b| b.is_ascii_hexdigit()));
        let sign = code.and_then(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?));
        match sign {
            Some(sign) => {
                text.push(sign);
                rest = &rest[4..];
            }
            None => {
                if let Some(c) = rest.chars().next() {
                    text.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
    }
    text
}

/// The formats that have a name. `None` for the plain one.
fn format_named(format: &str) -> Option<&str> {
    Some(match format {
        "" | "General" => return None,
        "Text" => "@",
        "Fixed" => "0.00",
        "Standard" => "#,##0.00",
        "Percent" => "0.00%",
        "Scientific" => "0.00E+00",
        "Short Date" => "yyyy-mm-dd",
        "Medium Date" => "d-mmm-yy",
        "Long Date" => "d mmmm yyyy",
        "Short Time" => "hh:mm",
        "Medium Time" => "h:mm AM/PM",
        "Long Time" => "h:mm:ss AM/PM",
        format => format,
    })
}

/// A number in the data that Google Sheets writes: `{"1":3,"3":0.25}`.
fn member<'a>(json: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = json.split_once(&format!("\"{name}\":"))?;
    let end = rest.find([',', '}'])?;
    Some(rest[..end].trim())
}

fn quoted_member(json: &str, name: &str) -> Option<String> {
    let (_, rest) = json.split_once(&format!("\"{name}\":\""))?;
    let mut end = 0;
    let bytes = rest.as_bytes();
    while *bytes.get(end)? != b'"' {
        end += if bytes[end] == b'\\' { 2 } else { 1 };
    }
    Some(rest[..end].replace("\\\"", "\"").replace("\\\\", "\\"))
}

#[cfg(test)]
mod tests {
    use sheet_format::{Attribute, Input};

    use super::{Seen, read_html, write_html};

    /// As Excel for Mac and for Windows write what one copies.
    const EXCEL: &str = r#"<html xmlns:x="urn:schemas-microsoft-com:office:excel">
<head><style>
<!--table
	{mso-displayed-decimal-separator:"\.";}
td
	{padding-top:1px; color:black; font-size:12.0pt; font-weight:400; font-family:Calibri, sans-serif; mso-number-format:General; text-align:general; vertical-align:bottom; border:none; white-space:nowrap;}
.xl65
	{font-weight:700; background:#FFFF00; mso-pattern:black none;}
.xl66
	{mso-number-format:"\0022£\0022\#\,\#\#0\.00"; border-top:.5pt solid windowtext; border-bottom:2.0pt double windowtext;}
.xl67
	{mso-number-format:"0\.0%"; color:red; font-style:italic; white-space:normal;}
.xl68
	{mso-number-format:"\@";}
-->
</style></head>
<body>
<table border=0 cellpadding=0 cellspacing=0 width=174>
<!--StartFragment-->
 <col width=87 span=2>
 <tr height=21>
  <td height=21 class=xl65 width=87>Rent &amp;
  rates</td>
  <td class=xl66 align=right x:num="1234.567">£1,234.57</td>
 </tr>
 <tr>
  <td class=xl68>007</td>
  <td class=xl67 align=right>12.5%</td>
 </tr>
 <tr>
  <td colspan=2 rowspan=2 style="text-align:center">Both<br>
   lines</td>
 </tr>
 <tr></tr>
 <tr><td colspan=2 style='mso-ignore:colspan'>A long text over the next</td></tr>
<!--EndFragment-->
</table></body></html>"#;

    #[test]
    fn cells_of_excel_keep_their_values_and_looks() {
        let clip = read_html(EXCEL, None, Input::parse).unwrap();
        let cell = |row: usize, column: usize| {
            let cell = &clip.rows[row - 1][column - 1];
            let look = cell.look.as_ref().map(|look| {
                let parts = look.iter().map(|(a, v)| format!("{}={v}", a.name()));
                parts.collect::<Vec<_>>().join(" ")
            });
            (cell.input.write(), look.unwrap_or_default())
        };
        assert_eq!(clip.rows.len(), 5);
        assert_eq!(
            cell(1, 1),
            ("Rent & rates".into(), "bold=yes fill=#ffff00".into())
        );
        assert_eq!(
            cell(1, 2),
            (
                "1234.567".into(),
                "align=right top=thin bottom=double format=\"£\"#,##0.00".into()
            )
        );
        assert_eq!(clip.rows[1][0].input, Input::Text("007".into()));
        assert_eq!(
            cell(2, 2),
            (
                "0.125".into(),
                "italic=yes color=#ff0000 align=right wrap=yes format=0.0%".into()
            )
        );
        assert_eq!(clip.rows[2][0].input, Input::Text("Both\nlines".into()));
        assert_eq!(cell(5, 1).0, "A long text over the next");
        let merges: Vec<_> = clip.merges.iter().map(ToString::to_string).collect();
        assert_eq!(merges, ["A3:B4"]);
    }

    #[test]
    fn windows_gives_the_styles_apart_from_the_cells() {
        let (context, fragment) = EXCEL.split_once("<!--StartFragment-->").unwrap();
        let fragment = fragment.split_once("<!--EndFragment-->").unwrap().0;
        let clip = read_html(fragment, Some(context), Input::parse).unwrap();
        assert_eq!(clip, read_html(EXCEL, None, Input::parse).unwrap());
    }

    #[test]
    fn google_sheets_says_the_number_behind_what_it_shows() {
        let html = r#"<google-sheets-html-origin><style type="text/css"><!--td {border: 1px solid #cccccc;}--></style><table><tbody><tr style="height:21px;"><td style="overflow:hidden;padding:2px 3px;font-weight:bold;" data-sheets-value="{&quot;1&quot;:2,&quot;2&quot;:&quot;Rate&quot;}">Rate</td><td style="background-color:rgb(255, 0, 16);" data-sheets-value="{&quot;1&quot;:3,&quot;3&quot;:0.12345}" data-sheets-numberformat="{&quot;1&quot;:2,&quot;2&quot;:&quot;0.0%&quot;,&quot;3&quot;:1}">12.3%</td></tr></tbody></table>"#;
        let clip = read_html(html, None, Input::parse).unwrap();
        let [rate, value] = &clip.rows[0][..] else {
            panic!("two cells");
        };
        assert_eq!(rate.input, Input::Text("Rate".into()));
        let look = value.look.as_ref().unwrap();
        assert_eq!(look.get(Attribute::Format), Some("0.0%"));
        assert_eq!(look.get(Attribute::Fill), Some("#ff0010"));
        assert!(matches!(value.input, Input::Number(number, _) if number == 0.12345));
    }

    #[test]
    fn what_is_copied_is_read_the_same() {
        let clip = read_html(EXCEL, None, Input::parse).unwrap();
        let html = write_html(&clip, |row, column| Seen {
            text: match &clip.rows[row][column].value {
                Input::Number(..) => "1.2".into(),
                value => value.write().trim_start_matches('\'').replace("\\n", "\n"),
            },
            link: Some("https://example.com/?a=1&b='2'".into()),
            ..Seen::default()
        });
        let link = "<a href=\"https://example.com/?a=1&amp;b='2'\">";
        assert!(html.contains(link), "{html}");
        assert_eq!(read_html(&html, None, Input::parse).unwrap(), clip);
    }

    #[test]
    fn a_page_with_more_than_a_table_is_not_cells() {
        for html in [
            "<p>One</p>",
            "<p>Before</p><table><tr><td>1</td></tr></table>",
            "",
        ] {
            assert_eq!(read_html(html, None, Input::parse), None, "{html}");
        }
    }
}
