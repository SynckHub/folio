use std::{cell::RefCell, collections::HashMap};

use html5ever::{
    QualName, local_name, namespace_url, ns, parse_document, parse_fragment, tendril::TendrilSink,
};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use url::Url;

use super::{
    Imported, PastedPicture,
    source::{BOLD, ITALIC, Line, Output, STRIKE, TableCell, UNDERLINE, html_space, link_target},
};

/// CF_HTML can supply a fragment separately from the document's styles and base URL.
pub fn import_html_fragment(
    html: &str,
    context: Option<&str>,
    source_url: Option<&str>,
) -> Option<Imported> {
    let (html, context) =
        inline_fragment(html).map_or((html, context), |fragment| (fragment, Some(html)));
    let table_fragment = table_fragment(html);
    let dom = parse_fragment(
        RcDom::default(),
        Default::default(),
        QualName::new(None, ns!(html), local_name!("body")),
        Vec::new(),
    )
    .one(table_fragment.as_deref().unwrap_or(html));
    let context =
        context.map(|html| parse_document(RcDom::default(), Default::default()).one(html));
    let mut settings = Settings {
        base: source_url.and_then(|url| Url::parse(url).ok()),
        ..Settings::default()
    };
    settings.read(&dom.document, 0);
    if let Some(context) = &context {
        settings.read(&context.document, 0);
    }
    let mut writer = Writer::new(&settings);
    writer.children(&dom.document, 0, 0)?;
    let mut imported = writer.out.into_import()?;
    imported.pictures = settings.pictures.take();
    Some(imported)
}

fn inline_fragment(html: &str) -> Option<&str> {
    let (_, fragment) = html.split_once("<!--StartFragment-->")?;
    Some(fragment.split_once("<!--EndFragment-->")?.0)
}

// A selection from a table can start at a row or cell, with the enclosing
// table outside the fragment. In body context HTML would discard those tags.
fn table_fragment(html: &str) -> Option<String> {
    let start = html.trim_start().strip_prefix('<')?;
    let tag = start
        .split(|ch: char| ch.is_ascii_whitespace() || ch == '>')
        .next()?;
    match tag.to_ascii_lowercase().as_str() {
        "td" | "th" => Some(format!("<table><tr>{html}</tr></table>")),
        "tr" | "thead" | "tbody" | "tfoot" => Some(format!("<table>{html}</table>")),
        _ => None,
    }
}

struct Writer<'a> {
    settings: &'a Settings,
    out: Output,
    word_item: bool,
}

impl<'a> Writer<'a> {
    fn new(settings: &'a Settings) -> Self {
        Self {
            settings,
            out: Output::default(),
            word_item: false,
        }
    }

    fn children(&mut self, node: &Handle, style: u8, depth: usize) -> Option<()> {
        let mut word = WordSequence::default();
        for child in node.children.borrow().iter() {
            if let Some(list) = WordItem::from_node(child) {
                self.word_item(child, list, &mut word, style, depth + 1)?;
            } else {
                if element(child).is_some_and(is_block) {
                    word = WordSequence::default();
                }
                self.node(child, style, depth + 1)?;
            }
        }
        Some(())
    }

    fn node(&mut self, node: &Handle, style: u8, depth: usize) -> Option<()> {
        if depth > 128 {
            return None;
        }
        let tag = match &node.data {
            NodeData::Text { contents } => {
                if style & PREFORMATTED != 0 {
                    self.out.push_lines(&contents.borrow(), style);
                } else {
                    self.out.line.push(&contents.borrow(), style);
                }
                return Some(());
            }
            NodeData::Element { name, .. } => name.local.as_ref(),
            _ => return self.children(node, style, depth),
        };
        if matches!(tag, "head" | "script" | "style" | "template" | "title")
            || (self.word_item && is_word_marker(node))
        {
            return Some(());
        }
        let style = self.settings.style(node, tag, style);
        match tag {
            "br" => self.out.end(true),
            "ol" | "ul" => self.list(node, tag == "ol", style, depth)?,
            "table" => self.table(node, style, depth)?,
            "a" => self.link(node, style, depth)?,
            "img" => {
                if let Some(address) = attr(node, "src").filter(|src| is_local(src)) {
                    let width = attr(node, "width").and_then(|width| width.parse().ok());
                    // Pages count their visits with pictures of one pixel.
                    if width.is_some_and(|width: f32| width <= 1.) {
                        return Some(());
                    }
                    let mut pictures = self.settings.pictures.borrow_mut();
                    let alt = attr(node, "alt").unwrap_or_default();
                    self.out.picture(pictures.len(), &alt, width);
                    pictures.push(PastedPicture::Address(address));
                } else if let Some(alt) = attr(node, "alt").filter(|alt| !alt.is_empty()) {
                    self.out.line.push(&alt, style);
                } else if let Some(src) = attr(node, "src") {
                    self.out.line.push(&src, style);
                }
            }
            "pre" => {
                self.out.end(false);
                self.out.push_lines(&plain(node), 0);
                self.out.end(true);
            }
            _ if is_block(tag) => {
                self.out.end(false);
                let before = self.out.lines.len();
                self.children(node, style, depth)?;
                self.out.end(
                    self.out.lines.len() == before
                        && matches!(tag, "p" | "div" | "li")
                        && node
                            .children
                            .borrow()
                            .iter()
                            .all(|n| !element(n).is_some_and(is_block)),
                );
                let title = tag == "p" && attr(node, "class").as_deref() == Some("MsoTitle");
                if let Some(level) = heading_level(tag).or(title.then_some(1)) {
                    if self.out.lines.len() == before {
                        self.out.end(true);
                    }
                    if self.out.lines[before].picture {
                        return Some(());
                    }
                    self.out.lines[before].prefix(&"#".repeat(level), None, None);
                }
            }
            _ => self.children(node, style, depth)?,
        }
        Some(())
    }

    fn list(&mut self, node: &Handle, ordered: bool, style: u8, depth: usize) -> Option<()> {
        self.out.end(false);
        let reversed = attr(node, "reversed").is_some();
        let children = node.children.borrow();
        let mut ordinal = attr(node, "start")
            .and_then(|n| n.parse::<i64>().ok())
            .unwrap_or_else(|| {
                if reversed {
                    children
                        .iter()
                        .filter(|node| element(node) == Some("li"))
                        .count() as i64
                } else {
                    1
                }
            });
        for (i, child) in children
            .iter()
            .filter(|node| element(node) == Some("li"))
            .enumerate()
        {
            let explicit = attr(child, "value").and_then(|n| n.parse::<i64>().ok());
            ordinal = explicit.unwrap_or(ordinal);
            let start = (ordered && (i == 0 || explicit.is_some() || reversed || ordinal <= 1))
                .then_some(ordinal);
            let label = ordinal.to_string();
            let mut item = Self::new(self.settings);
            item.children(child, self.settings.style(child, "li", style), depth + 1)?;
            let lines = item.out.finish();
            self.out
                .item(lines, ordered, start, ordered.then_some(&label), 0);
            ordinal = ordinal.saturating_add(if reversed { -1 } else { 1 });
        }
        Some(())
    }

    fn word_item(
        &mut self,
        node: &Handle,
        list: WordItem,
        word: &mut WordSequence,
        style: u8,
        depth: usize,
    ) -> Option<()> {
        if depth > 128 {
            return None;
        }
        self.out.end(false);
        if word.id != list.instance {
            word.id.clone_from(&list.instance);
            word.levels.clear();
        }
        while word
            .levels
            .last()
            .is_some_and(|level| level.source_level > list.level)
        {
            word.levels.pop();
        }
        let previous = word
            .levels
            .last()
            .copied()
            .filter(|l| l.source_level == list.level);
        if previous.is_some() {
            word.levels.pop();
        }
        let definition = self
            .settings
            .word
            .get(&(list.id, list.level))
            .copied()
            .unwrap_or_default();
        let marker = word_marker(node, depth).unwrap_or_default();
        let observed = word_ordinal(&marker, definition.roman);
        let ordered = !definition.bullet
            && (marker.is_empty() || observed.is_some() || !bullet_marker(&marker));
        let ordinal = observed
            .or_else(|| previous.map(|l| l.ordinal.saturating_add(1)))
            .or(definition.start)
            .unwrap_or(1);
        let start = previous
            .map(|l| l.ordinal.saturating_add(1))
            .filter(|n| *n == ordinal)
            .is_none()
            .then_some(ordinal)
            .filter(|_| ordered);
        let mut item = Self::new(self.settings);
        item.word_item = true;
        item.children(node, self.settings.style(node, "p", style), depth)?;
        let label = word
            .levels
            .iter()
            .map(|l| l.ordinal)
            .chain([ordinal])
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(".");
        let indent = word.levels.iter().map(|l| l.width).sum();
        let width = self.out.item(
            item.out.finish(),
            ordered,
            start,
            ordered.then_some(&label),
            indent,
        );
        word.levels.push(WordLevel {
            source_level: list.level,
            ordinal,
            width,
        });
        Some(())
    }

    fn link(&mut self, node: &Handle, style: u8, depth: usize) -> Option<()> {
        let Some(href) = attr(node, "href").filter(|href| !href.trim().is_empty()) else {
            return self.children(node, style, depth);
        };
        let mut label = Self::new(self.settings);
        label.children(node, style, depth)?;
        let mut label = label.out.finish();
        if label.is_empty() {
            let mut line = Line::default();
            line.push(&href, style);
            line.set_marks(0);
            label.push(line);
        }
        let target = link_target(&href, self.settings.base.as_ref());
        for (i, line) in label.into_iter().enumerate() {
            if line.picture {
                self.out.end(false);
                self.out.lines.push(line);
                continue;
            }
            if i > 0 {
                self.out.end(true);
            }
            if !line.text.text.is_empty() {
                self.out.line.link(
                    line.text,
                    &href,
                    target.as_deref(),
                    attr(node, "title").as_deref(),
                );
            }
        }
        self.out.line.pending_space = plain(node).ends_with(html_space);
        Some(())
    }

    fn table(&mut self, node: &Handle, style: u8, depth: usize) -> Option<()> {
        self.out.end(false);
        let mut rows = Vec::new();
        for child in node.children.borrow().iter() {
            match element(child) {
                Some("thead" | "tbody" | "tfoot") => {
                    let children = child.children.borrow();
                    let group = children.iter().filter(|n| element(n) == Some("tr"));
                    let count = group.clone().count();
                    for (i, row) in group.enumerate() {
                        rows.push(self.row(
                            row,
                            element(child) == Some("thead"),
                            count - i,
                            style,
                            depth + 2,
                        )?);
                    }
                }
                Some("caption") => {
                    self.out.table(std::mem::take(&mut rows));
                    self.node(child, style, depth + 1)?;
                }
                _ => self.node(child, style, depth + 1)?,
            }
        }
        self.out.table(rows);
        Some(())
    }

    fn row(
        &self,
        row: &Handle,
        header: bool,
        remaining: usize,
        style: u8,
        depth: usize,
    ) -> Option<Vec<TableCell>> {
        let mut cells = Vec::new();
        for cell in row.children.borrow().iter() {
            if let Some(tag @ ("th" | "td")) = element(cell) {
                let mut content = Self::new(self.settings);
                content.children(cell, self.settings.style(cell, tag, style), depth + 1)?;
                let rowspan = match span(cell, "rowspan", 65534) {
                    0 => remaining,
                    span => span.min(remaining),
                };
                cells.push(TableCell {
                    header: header || tag == "th",
                    colspan: span(cell, "colspan", 1000).max(1),
                    rowspan,
                    lines: content.out.finish(),
                });
            }
        }
        Some(cells)
    }
}

fn span(node: &Handle, key: &str, max: usize) -> usize {
    let Some(value) = attr(node, key) else {
        return 1;
    };
    let value = value.trim_start_matches([' ', '\t', '\n', '\r', '\x0c']);
    let value = value.strip_prefix('+').unwrap_or(value);
    let end = value.bytes().take_while(u8::is_ascii_digit).count();
    if end == 0 {
        return 1;
    }
    value[..end].parse::<usize>().unwrap_or(max).min(max)
}

/// Whether an address gives a picture without the web.
fn is_local(address: &str) -> bool {
    address.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("data") || scheme.eq_ignore_ascii_case("file")
    })
}

fn element(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.as_ref()),
        _ => None,
    }
}

fn attr(node: &Handle, key: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    attrs
        .borrow()
        .iter()
        .find(|attr| attr.name.local.as_ref() == key)
        .map(|attr| attr.value.to_string())
}

fn heading_level(tag: &str) -> Option<usize> {
    match tag {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

fn is_block(tag: &str) -> bool {
    heading_level(tag).is_some()
        || matches!(
            tag,
            "p" | "div"
                | "section"
                | "blockquote"
                | "article"
                | "header"
                | "footer"
                | "address"
                | "figure"
                | "figcaption"
                | "dl"
                | "dt"
                | "dd"
                | "caption"
                | "table"
                | "ol"
                | "ul"
                | "pre"
        )
}

fn plain(node: &Handle) -> String {
    let mut out = String::new();
    let mut nodes = vec![node.clone()];
    while let Some(node) = nodes.pop() {
        match &node.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            _ if element(&node) == Some("br") => out.push('\n'),
            _ => nodes.extend(node.children.borrow().iter().rev().cloned()),
        }
    }
    out
}

fn declarations(css: &str) -> impl Iterator<Item = (&str, &str)> {
    css.split(';')
        .filter_map(|s| s.split_once(':'))
        .map(|(key, value)| {
            (
                key.trim(),
                value.trim().trim_end_matches("!important").trim(),
            )
        })
}

const PREFORMATTED: u8 = 16;

fn apply_style(css: &str, mut style: u8) -> u8 {
    let css = css.to_ascii_lowercase();
    for (key, value) in declarations(&css) {
        match key {
            "font-weight"
                if matches!(value, "bold" | "bolder")
                    || value.parse::<u16>().is_ok_and(|weight| weight >= 600) =>
            {
                style |= BOLD
            }
            "font-weight" if value == "normal" || value.parse::<u16>().is_ok() => style &= !BOLD,
            "font-style" if matches!(value, "italic" | "oblique") => style |= ITALIC,
            "font-style" if value == "normal" => style &= !ITALIC,
            "white-space" if matches!(value, "pre" | "pre-wrap" | "break-spaces") => {
                style |= PREFORMATTED
            }
            "white-space" if matches!(value, "normal" | "nowrap") => style &= !PREFORMATTED,
            "text-decoration" | "text-decoration-line" => {
                for part in value.split_ascii_whitespace() {
                    style |= match part {
                        "underline" => UNDERLINE,
                        "line-through" => STRIKE,
                        _ => 0,
                    };
                }
            }
            _ => {}
        }
    }
    style
}

#[derive(Default)]
struct Settings {
    base: Option<Url>,
    word: HashMap<(String, usize), WordDefinition>,
    styles: Vec<StyleRule>,
    pictures: RefCell<Vec<PastedPicture>>,
}

#[derive(Copy, Clone, Default)]
struct WordDefinition {
    bullet: bool,
    roman: bool,
    start: Option<i64>,
}

struct StyleRule {
    tag: String,
    class: Option<String>,
    declarations: String,
}

impl Settings {
    fn style(&self, node: &Handle, tag: &str, mut style: u8) -> u8 {
        style |= match tag {
            "b" | "strong" => BOLD,
            "i" | "em" => ITALIC,
            "u" => UNDERLINE,
            "s" | "strike" | "del" => STRIKE,
            _ => 0,
        };
        let classes = attr(node, "class").unwrap_or_default();
        for rule in &self.styles {
            if (rule.tag.is_empty() || rule.tag == tag)
                && rule
                    .class
                    .as_deref()
                    .is_none_or(|class| classes.split_ascii_whitespace().any(|name| name == class))
            {
                style = apply_style(&rule.declarations, style);
            }
        }
        attr(node, "style").map_or(style, |css| apply_style(&css, style))
    }

    fn read(&mut self, node: &Handle, depth: usize) {
        if depth > 128 {
            return;
        }
        match element(node) {
            Some("base") if self.base.is_none() => {
                self.base = attr(node, "href").and_then(|href| Url::parse(&href).ok())
            }
            Some("style") => {
                let css = plain(node);
                for rule in css.split('}') {
                    let Some((selector, properties)) =
                        rule.trim().trim_start_matches("<!--").split_once('{')
                    else {
                        continue;
                    };
                    let selector = selector.trim();
                    if let Some((id, level)) = selector
                        .strip_prefix("@list ")
                        .and_then(|s| s.split_once(":level"))
                    {
                        let Ok(level) = level.trim().parse::<usize>() else {
                            continue;
                        };
                        let mut definition = WordDefinition::default();
                        for (key, value) in declarations(properties) {
                            match key {
                                "mso-level-number-format" => {
                                    let format = value.to_ascii_lowercase();
                                    definition.bullet = format == "bullet";
                                    definition.roman = matches!(
                                        format.as_str(),
                                        "roman-lower"
                                            | "roman-upper"
                                            | "lower-roman"
                                            | "upper-roman"
                                    );
                                }
                                "mso-level-start-at" => definition.start = value.parse().ok(),
                                _ => {}
                            }
                        }
                        self.word
                            .insert((id.to_ascii_lowercase(), level), definition);
                    } else {
                        // Clipboard writers commonly emit `span.s1` and `p.p1`.
                        // Other selectors have no effect without a CSS cascade.
                        for selector in selector.split(',').map(str::trim) {
                            let (tag, class) = selector
                                .split_once('.')
                                .map_or((selector, None), |(tag, class)| (tag, Some(class)));
                            let identifier = |value: &str| {
                                !value.is_empty()
                                    && value.bytes().all(|c| {
                                        c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
                                    })
                            };
                            if (identifier(tag) || tag.is_empty() && class.is_some())
                                && class.is_none_or(identifier)
                            {
                                self.styles.push(StyleRule {
                                    tag: tag.to_ascii_lowercase(),
                                    class: class.map(str::to_owned),
                                    declarations: properties.to_owned(),
                                });
                            }
                        }
                    }
                }
                self.styles.sort_by_key(|rule| rule.class.is_some());
            }
            _ => {}
        }
        for child in node.children.borrow().iter() {
            self.read(child, depth + 1);
        }
    }
}

struct WordItem {
    id: String,
    level: usize,
    instance: String,
}

impl WordItem {
    fn from_node(node: &Handle) -> Option<Self> {
        let tag = element(node)?;
        if !matches!(tag, "p" | "div") && heading_level(tag).is_none() {
            return None;
        }
        let css = attr(node, "style")?.to_ascii_lowercase();
        let (_, list) = declarations(&css).find(|(key, _)| *key == "mso-list")?;
        let mut words = list.split_ascii_whitespace();
        let id = words.next()?.to_owned();
        let level = words.next()?.strip_prefix("level")?.parse().ok()?;
        let instance = words.next().unwrap_or(&id).to_owned();
        Some(WordItem {
            id,
            level,
            instance,
        })
    }
}

#[derive(Default)]
struct WordSequence {
    id: String,
    levels: Vec<WordLevel>,
}

#[derive(Copy, Clone)]
struct WordLevel {
    source_level: usize,
    width: usize,
    ordinal: i64,
}

fn is_word_marker(node: &Handle) -> bool {
    attr(node, "style").is_some_and(|css| {
        declarations(&css).any(|(key, value)| {
            key.eq_ignore_ascii_case("mso-list") && value.eq_ignore_ascii_case("ignore")
        })
    })
}

fn word_marker(node: &Handle, depth: usize) -> Option<String> {
    if depth > 128 {
        return None;
    }
    if is_word_marker(node) {
        return Some(plain(node).trim().to_owned());
    }
    if let NodeData::Comment { contents } = &node.data
        && let Some(span) = contents
            .strip_prefix("[if !supportLists]>")
            .and_then(|s| s.strip_suffix("<![endif]"))
    {
        let dom = parse_fragment(
            RcDom::default(),
            Default::default(),
            QualName::new(None, ns!(html), local_name!("body")),
            Vec::new(),
        )
        .one(span);
        return word_marker(&dom.document, depth + 1);
    }

    node.children
        .borrow()
        .iter()
        .find_map(|child| word_marker(child, depth + 1))
}

fn bullet_marker(marker: &str) -> bool {
    marker.chars().count() == 1
        && marker
            .chars()
            .next()
            .is_some_and(|ch| !ch.is_alphanumeric())
}

fn word_ordinal(marker: &str, roman: bool) -> Option<i64> {
    let part = marker.trim_matches(['.', '(', ')']).rsplit('.').next()?;
    if part.is_empty() {
        return None;
    }
    if roman {
        let (_, total) = part
            .bytes()
            .rev()
            .try_fold((0, 0i64), |(previous, total), digit| {
                let value = match digit.to_ascii_lowercase() {
                    b'i' => 1,
                    b'v' => 5,
                    b'x' => 10,
                    b'l' => 50,
                    b'c' => 100,
                    b'd' => 500,
                    b'm' => 1000,
                    _ => return None,
                };
                Some((
                    previous.max(value),
                    if value < previous {
                        total - value
                    } else {
                        total + value
                    },
                ))
            })?;
        return Some(total);
    }
    part.parse().ok().or_else(|| {
        if let [letter] = part.as_bytes()
            && letter.is_ascii_alphabetic()
        {
            Some(i64::from(letter.to_ascii_lowercase() - b'a' + 1))
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::import_html_fragment;

    #[test]
    fn merged_cells_and_their_lines_keep_their_shape() {
        let html = concat!(
            "<table><thead><tr><th colspan='2'>Payment</th><th>Due</th></tr></thead>",
            "<tr><td rowspan='2'>Seller<br><a href='https://example.test/terms'>Terms</a></td>",
            "<td>Fees</td><td>Friday</td></tr><tr><td>Costs</td><td>Monday</td></tr></table>",
        );
        let result = import_html_fragment(html, None, None).unwrap();
        assert_eq!(
            result.text,
            "|= Payment |< |= Due |\n| Seller \\ [Terms](https://example.test/terms) | Fees | Friday |\n|^ | Costs | Monday |"
        );
    }

    #[test]
    fn spans_cover_whole_ranges_and_stop_at_the_end_of_their_row_group() {
        let html = concat!(
            "<table><tbody><tr><td>A</td><td colspan='2' rowspan='0'>B</td>",
            "<td rowspan='999999999999999999999'>C</td></tr>",
            "<tr><td colspan='  +2'>D</td><td rowspan='-1'>E</td></tr>",
            "<tr></tr></tbody><tbody><tr><td colspan='0'>F</td><td>G</td></tr></tbody></table>",
        );
        let result = import_html_fragment(html, None, None).unwrap();
        assert_eq!(
            result.text,
            "| A | B |< | C | | | |\n| |^ |< |^ | D |< | E |\n| |^ |< |^ | | | |\n| F | G | | | | | |"
        );
    }

    #[test]
    fn excessive_padding_keeps_every_original_cell_line() {
        let html = format!(
            "<table><tr><td colspan='1000'>A<br>B</td></tr>{}</table>",
            "<tr><td>C</td></tr>".repeat(1050)
        );
        let result = import_html_fragment(&html, None, None).unwrap();
        assert_eq!(result.text, format!("| A \\ B |{}", "\n| C |".repeat(1050)));
    }

    #[test]
    fn word_pictures_get_lines_of_their_own_and_follow_their_table() {
        use crate::clipboard::PastedPicture;
        let picture = |n, alt| {
            format!(
                "<!--[if gte vml 1]><v:shape><v:imagedata src=\"file:///C:/T/image00{n}.png\"/></v:shape><![endif]--><![if !vml]><img width=156 height=96\nsrc=\"file:///C:/T/clip_image00{n}.png\" alt=\"{alt}\" v:shapes=\"P\"><![endif]>"
            )
        };
        let html = format!(
            concat!(
                "<p class=MsoTitle>Report<o:p></o:p></p><p class=MsoNormal><span>{}</span></p>",
                "<p class=MsoNormal>Seen {} here</p><table class=MsoTableGrid><tr>",
                "<td><p class=MsoNormal>Seal {}</p></td><td><p class=MsoNormal>Two</p></td></tr></table>",
                "<p class=MsoNormal>End</p>",
            ),
            picture(1, "A chart\n\nAI-generated"),
            picture(2, ""),
            picture(3, "Seal"),
        );
        let result = import_html_fragment(&html, None, None).unwrap();
        assert_eq!(
            result.text,
            concat!(
                "# Report\n![A chart AI-generated](assets/pasted-1) {width=25%}\n",
                "Seen\n![](assets/pasted-2) {width=25%}\nhere\n| Seal | Two |\n",
                "![Seal](assets/pasted-3) {width=25%}\nEnd",
            )
        );
        let address = |n| PastedPicture::Address(format!("file:///C:/T/clip_image00{n}.png"));
        assert_eq!(result.pictures, [1, 2, 3].map(address));
        let document = crate::parse(&result.text);
        let figures = document
            .blocks()
            .filter(|block| block.kind() == crate::Kind::Figure);
        assert_eq!(figures.count(), 3);
    }

    #[test]
    fn roman_word_marker_keeps_the_ordinal_of_a_partial_list() {
        let context = "<style>@list l0:level1 {mso-level-number-format:roman-lower}</style>";
        let html = "<p style='mso-list:l0 level1 lfo1'><span style='mso-list:Ignore'>iv. </span>Notices</p><p style='mso-list:l0 level1 lfo1'><span style='mso-list:Ignore'>v. </span>Completion</p>";
        let result = import_html_fragment(html, Some(context), None).unwrap();
        assert_eq!(result.text, "#. Notices {start=4}\n#. Completion");
    }
}
