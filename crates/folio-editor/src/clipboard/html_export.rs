//! A Rich Text copy as HTML, which other apps paste with its formatting.
//! Numbers go as text, as in a Word export: they stay right wherever the
//! passage lands.

use std::{fmt::Write as _, io::Cursor, ops::Range};

use base64::{Engine, prelude::BASE64_STANDARD};
use folio_format::{
    BlockAlignment, CellLine, ColumnAlignment, Crop, Fields, HouseStyle, Kind, Node, PageFont,
    Pattern, Script, TextColor, TextLook, TextStyle,
};

use super::child;
use crate::{
    figures::Figures,
    projection::{Block, Figure, Projection, TableCell, Treatment, unescape},
};

/// The width of the text on the page, in CSS pixels.
const TEXT_WIDTH: u32 = 624;
/// One level of indentation, in points, as in a Word export.
const INDENT: usize = 18;
const MONOSPACE: &str = "'Courier New',monospace";

/// The page that holds what the ranges, in source order, show.
pub(super) fn page(projection: &Projection, figures: &Figures, ranges: &[Range<usize>]) -> String {
    let mut writer = Writer {
        projection,
        figures,
        ranges,
        out: String::new(),
        open: Vec::new(),
        links: Vec::new(),
    };
    writer.write();
    let style = projection
        .package_fields
        .as_deref()
        .map(Fields::house_style)
        .unwrap_or_default();
    let font = style.font.name();
    let kind = match style.font.stand_in() {
        PageFont::Arial | PageFont::Calibri | PageFont::Inter | PageFont::Named(_) => "sans-serif",
        PageFont::CourierNew => "monospace",
        PageFont::TimesNewRoman
        | PageFont::Cambria
        | PageFont::Garamond
        | PageFont::Georgia
        | PageFont::SourceSerif => "serif",
    };
    let mut css = format!(
        "p,li,td,th,h1,h2,h3,h4,h5,h6{{font-family:'{font}',{kind};font-size:{}pt;line-height:{}%}}",
        style.size,
        (110. * style.line_spacing).round(),
    );
    for (index, size) in HouseStyle::HEADINGS.into_iter().enumerate() {
        let size = size * style.size / 12.;
        write!(css, "h{}{{font-size:{size}pt}}", index + 1).unwrap();
    }
    format!(
        "<html><head><meta charset=\"utf-8\"><style>{css}</style></head><body><!--StartFragment-->{}<!--EndFragment--></body></html>",
        writer.out
    )
}

/// What stays open until a block that is not part of it.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Quote,
    Code,
    /// A list of bullets at a depth, with its last item.
    Bullets(usize),
}

struct Writer<'a> {
    projection: &'a Projection,
    figures: &'a Figures,
    ranges: &'a [Range<usize>],
    out: String,
    open: Vec<Open>,
    /// The web links of the current root.
    links: Vec<(Range<usize>, String)>,
}

impl Writer<'_> {
    fn write(&mut self) {
        let (Some(first), Some(last)) = (self.ranges.first(), self.ranges.last()) else {
            return;
        };
        let roots = self.projection.root_at(first.start)..=self.projection.root_at(last.end);
        let mut rows: Vec<Block> = Vec::new();
        let mut passage = self.passage();
        for root in roots {
            let Some(node) = self.projection.syntax.block(root) else {
                break;
            };
            if !self.touches(&node.span()) {
                continue;
            }
            self.links = links(node);
            for block in self.projection.blocks(root, false) {
                if !self.touches(&block.source) {
                    continue;
                }
                if let Some(row) = &block.table {
                    if rows
                        .first()
                        .is_some_and(|first| first.table.as_ref().unwrap().start != row.start)
                    {
                        self.table(&std::mem::take(&mut rows));
                    }
                    rows.push(block);
                    continue;
                }
                self.table(&std::mem::take(&mut rows));
                // Part of one line joins the text where it is pasted.
                if std::mem::take(&mut passage) && !self.is_whole(&block) {
                    self.inline(&block, 0);
                } else {
                    self.block(&block);
                }
            }
            self.table(&std::mem::take(&mut rows));
        }
        self.close(0);
    }

    fn touches(&self, span: &Range<usize>) -> bool {
        self.ranges
            .iter()
            .any(|range| range.start < span.end && span.start < range.end)
    }

    /// Whether the copy is within one line, without its end.
    fn passage(&self) -> bool {
        let [range] = self.ranges else {
            return false;
        };
        !self.projection.source()[range.clone()].contains('\n')
    }

    /// Whether the copy has all that a heading or an item shows.
    fn is_whole(&self, block: &Block) -> bool {
        block.kind != Kind::Paragraph
            && self.starts(block)
            && self.ranges[0].end >= block.source_at(block.text.len())
    }

    /// Whether the copy has the first text of a block, and so its number.
    fn starts(&self, block: &Block) -> bool {
        let first = block.source_at(block.prefix_end);
        self.ranges
            .iter()
            .any(|range| range.start <= first && block.source.start < range.end)
    }

    /// Close what is open, down to a number of levels.
    fn close(&mut self, keep: usize) {
        while self.open.len() > keep {
            self.out.push_str(match self.open.pop().unwrap() {
                Open::Quote => "</blockquote>",
                Open::Code => "</pre>",
                Open::Bullets(_) => "</li></ul>",
            });
        }
    }

    fn block(&mut self, block: &Block) {
        match block.kind {
            Kind::Bullet => return self.bullet(block),
            Kind::CodeFence => {
                if block
                    .segments
                    .iter()
                    .any(|part| part.treatment == Treatment::Markup)
                {
                    return;
                }
                if self.open.last() == Some(&Open::Code) {
                    self.out.push('\n');
                } else {
                    self.close(0);
                    self.out.push_str("<pre style=\"margin:0\">");
                    self.open.push(Open::Code);
                }
                return self.inline(block, 0);
            }
            Kind::Quote => {
                if self.open != [Open::Quote] {
                    self.close(0);
                    write!(self.out, "<blockquote style=\"margin:0 0 0 {INDENT}pt\">").unwrap();
                    self.open.push(Open::Quote);
                }
            }
            _ => self.close(0),
        }
        match block.kind {
            // What they hold is copied as text.
            Kind::Header | Kind::Footer | Kind::TextBox => return,
            // Other programs get the lines once, as they show here.
            Kind::Repeat | Kind::Box | Kind::BlockEnd => return,
            Kind::Figure => return self.figure(block),
            Kind::HorizontalLine => return self.out.push_str("<hr>"),
            Kind::PageBreak => {
                return self.out.push_str(
                    "<p style=\"margin:0\"><br clear=\"all\" style=\"page-break-before:always\"></p>",
                );
            }
            Kind::Contents => {
                for line in self
                    .projection
                    .contents_at(block.source.start)
                    .iter()
                    .flat_map(|lines| lines.iter())
                {
                    let left = line.level.saturating_sub(1) * INDENT;
                    write!(self.out, "<p style=\"margin:0 0 0 {left}pt\">").unwrap();
                    escape(&mut self.out, &line.text);
                    self.out.push_str("</p>");
                }
                return;
            }
            _ => {}
        }
        let tag = match block.kind {
            Kind::Heading(level) => format!("h{level}"),
            _ => "p".to_owned(),
        };
        let numbered = block.hanging_end > 0 && self.starts(block);
        let item = numbered && !matches!(block.kind, Kind::Heading(_));
        let left = (block.indent + usize::from(item)) * INDENT;
        write!(self.out, "<{tag} style=\"margin:0 0 0 {left}pt").unwrap();
        if item {
            write!(self.out, ";text-indent:-{INDENT}pt").unwrap();
        }
        self.align(block.alignment);
        let look = block.stand.line;
        if let Some(fill) = look.fill {
            let [red, green, blue] = fill.rgb();
            write!(self.out, ";background:#{red:02X}{green:02X}{blue:02X}").unwrap();
        }
        for (side, line) in ["top", "right", "bottom", "left"].iter().zip(look.lines) {
            if line.is_some() {
                write!(self.out, ";border-{side}:{}", border(line)).unwrap();
            }
        }
        self.out.push_str("\">");
        if numbered {
            escape(&mut self.out, block.text[..block.hanging_end].trim_end());
            // Word reads this as a tab.
            self.out
                .push_str("<span style=\"mso-tab-count:1\">&nbsp;&nbsp;</span>");
        }
        let start = self.out.len();
        self.inline(block, block.hanging_end);
        if self.out.len() == start && !numbered {
            self.out.push_str("&nbsp;");
        }
        write!(self.out, "</{tag}>").unwrap();
    }

    fn bullet(&mut self, block: &Block) {
        let depth = block.indent;
        while let Some(&open) = self.open.last()
            && !matches!(open, Open::Bullets(above) if above <= depth)
        {
            self.close(self.open.len() - 1);
        }
        if self.open.last() == Some(&Open::Bullets(depth)) {
            self.out.push_str("</li>");
        } else {
            self.out
                .push_str("<ul style=\"margin-top:0;margin-bottom:0");
            if self.open.is_empty() && depth > 0 {
                write!(self.out, ";margin-left:{}pt", depth * INDENT).unwrap();
            }
            self.out.push_str("\">");
            self.open.push(Open::Bullets(depth));
        }
        self.out.push_str("<li style=\"margin:0");
        self.align(block.alignment);
        self.out.push_str("\">");
        self.inline(block, block.prefix_end);
    }

    fn align(&mut self, alignment: Option<BlockAlignment>) {
        self.out.push_str(match alignment {
            Some(BlockAlignment::Center) => ";text-align:center",
            Some(BlockAlignment::Right) => ";text-align:right",
            Some(BlockAlignment::Justify) => ";text-align:justify",
            None => "",
        });
    }

    fn figure(&mut self, block: &Block) {
        let figure = block.figure.as_ref().unwrap();
        let alt = unescape(&self.projection.source()[figure.alt.clone()]);
        self.out.push_str("<p style=\"margin:0");
        self.align(block.alignment);
        self.out.push_str("\">");
        self.image(figure, &alt);
        self.out.push_str("</p>");
        if !block.text.is_empty() {
            self.out.push_str("<p style=\"margin:0");
            self.align(block.alignment);
            self.out.push_str("\">");
            self.inline(block, 0);
            self.out.push_str("</p>");
        }
    }

    fn image(&mut self, figure: &Figure, alt: &str) {
        let Some((data, width, height)) = self.picture(&figure.path, figure.crop) else {
            return escape(&mut self.out, alt);
        };
        let own = [width, height].map(|side| side as f32 * 0.75);
        let [width, height] = match (figure.size, figure.width) {
            (Some(said), _) => folio_format::picture_size(Some(said), own).map(|side| side / 0.75),
            (None, part) => {
                let shown = part.map_or(width.min(TEXT_WIDTH), |part| {
                    TEXT_WIDTH * u32::from(part) / 100
                });
                [
                    shown as f32,
                    height as f32 * shown as f32 / width.max(1) as f32,
                ]
            }
        };
        let [width, height] = [width, height].map(|side| (side as u32).max(1));
        write!(
            self.out,
            "<img width=\"{width}\" height=\"{height}\" alt=\""
        )
        .unwrap();
        alt.chars().for_each(|ch| escape_char(&mut self.out, ch));
        write!(self.out, "\" src=\"{data}\">").unwrap();
    }

    /// A picture as a data URL, with its size in pixels.
    fn picture(&self, path: &str, crop: Crop) -> Option<(String, u32, u32)> {
        let mut bytes = self.figures.resources.as_ref()?.asset(path).ok()?;
        let format = image::guess_format(&bytes).ok()?;
        let (mut width, mut height) = image::ImageReader::with_format(Cursor::new(&bytes), format)
            .into_dimensions()
            .ok()?;
        let mime = match format {
            _ if !crop.is_none() => {
                let (at, size) = crop.pixels(width, height);
                (width, height) = size;
                let mut png = Cursor::new(Vec::new());
                image::load_from_memory_with_format(&bytes, format)
                    .ok()?
                    .crop_imm(at.0, at.1, width, height)
                    .write_to(&mut png, image::ImageFormat::Png)
                    .ok()?;
                bytes = png.into_inner();
                "image/png"
            }
            image::ImageFormat::Jpeg => "image/jpeg",
            image::ImageFormat::Gif => "image/gif",
            image::ImageFormat::Png => "image/png",
            // Word does not read WebP.
            _ => {
                let mut png = Cursor::new(Vec::new());
                image::load_from_memory_with_format(&bytes, format)
                    .ok()?
                    .write_to(&mut png, image::ImageFormat::Png)
                    .ok()?;
                bytes = png.into_inner();
                "image/png"
            }
        };
        if width == 0 {
            return None;
        }
        Some((
            format!("data:{mime};base64,{}", BASE64_STANDARD.encode(&bytes)),
            width,
            height,
        ))
    }

    fn table(&mut self, rows: &[Block]) {
        let cells = |row: usize| &rows[row].table.as_ref().unwrap().cells;
        let touched: Vec<&TableCell> = (0..rows.len())
            .flat_map(cells)
            .filter(|cell| cell.above.is_none() && self.touches(&cell.span))
            .collect();
        let (Some(first), Some(end)) = (
            touched.iter().map(|cell| cell.columns.start).min(),
            touched.iter().map(|cell| cell.columns.end).max(),
        ) else {
            return;
        };
        // What is copied inside one cell is text, not a table.
        if let [cell] = touched.as_slice()
            && self.passage()
            && self.ranges[0].start > cell.span.start
            && self.ranges[0].end < cell.span.end
        {
            return self.inline(&cell.block, 0);
        }
        self.close(0);
        write!(
            self.out,
            "<table border=\"1\" cellspacing=\"0\" cellpadding=\"0\" style=\"border-collapse:collapse;margin-left:{}pt\">",
            rows[0].indent * INDENT
        )
        .unwrap();
        for index in 0..rows.len() {
            self.out.push_str("<tr>");
            let mut column = first;
            for cell in cells(index) {
                if cell.columns.end <= first || cell.columns.start >= end {
                    continue;
                }
                // A row that is shorter in the source has no such places.
                self.empty_cells(column, cell.columns.start);
                column = cell.columns.end.min(end);
                let header = cell.block.kind == Kind::HeaderCell;
                if let Some(above) = &cell.above {
                    // A cell that is written above the copied rows is not in them.
                    if above.start < rows[0].source.start {
                        self.empty_cells(cell.columns.start.max(first), column);
                    }
                    continue;
                }
                let tag = if header { "th" } else { "td" };
                write!(self.out, "<{tag}").unwrap();
                let columns = column - cell.columns.start.max(first);
                if columns > 1 {
                    write!(self.out, " colspan=\"{columns}\"").unwrap();
                }
                let below = (index + 1..rows.len())
                    .take_while(|&row| {
                        cells(row).iter().any(|other| {
                            other.columns == cell.columns
                                && other
                                    .above
                                    .as_ref()
                                    .is_some_and(|above| above.start == cell.span.start)
                        })
                    })
                    .count();
                if below > 0 {
                    write!(self.out, " rowspan=\"{}\"", below + 1).unwrap();
                }
                let align = match cell.alignment {
                    ColumnAlignment::Left => "left",
                    ColumnAlignment::Center => "center",
                    ColumnAlignment::Right => "right",
                };
                let settings = &rows[index].table.as_ref().unwrap().columns;
                let width = settings[cell.columns.start]
                    .width
                    .filter(|_| cell.columns.len() == 1);
                if let Some(width) = width {
                    write!(self.out, " width=\"{width}%\"").unwrap();
                }
                let lines = |row: usize| &rows[row].table.as_ref().unwrap().lines;
                let sides = [
                    ("top", lines(index).top[cell.columns.start]),
                    ("right", lines(index).sides[cell.columns.end]),
                    ("bottom", lines(index + below).bottom[cell.columns.start]),
                    ("left", lines(index).sides[cell.columns.start]),
                ];
                let mut borders = String::new();
                for (side, line) in sides {
                    if let Some(line) = line {
                        write!(borders, ";border-{side}:{}", border(line)).unwrap()
                    }
                }
                write!(
                    self.out,
                    " valign=\"top\" style=\"border:0.5pt solid black{borders};padding:3pt 6pt;text-align:{align}{}\">",
                    match cell.fill {
                        Some(fill) => {
                            let [red, green, blue] = fill.rgb();
                            format!(";background:#{red:02X}{green:02X}{blue:02X}")
                        }
                        None if header => ";background:#F2F4F7".into(),
                        None => String::new(),
                    }
                )
                .unwrap();
                if self.touches(&cell.span) {
                    self.inline(&cell.block, 0);
                }
                write!(self.out, "</{tag}>").unwrap();
            }
            self.empty_cells(column, end);
            self.out.push_str("</tr>");
        }
        self.out.push_str("</table>");
    }

    fn empty_cells(&mut self, from: usize, to: usize) {
        for _ in from..to {
            self.out
                .push_str("<td style=\"border:0.5pt solid black\"></td>");
        }
    }

    /// The copied text of a block, from a place in what it shows.
    fn inline(&mut self, block: &Block, from: usize) {
        let mut link: Option<usize> = None;
        for segment in &block.segments {
            if segment.treatment == Treatment::Tag || segment.is_review_inlay() {
                continue;
            }
            let source = &segment.source;
            for range in self.ranges {
                let (start, end) = (source.start.max(range.start), source.end.min(range.end));
                if start >= end {
                    continue;
                }
                let display = if segment.atomic {
                    segment.display.clone()
                } else {
                    let origin = segment.display.start;
                    origin + start - source.start..origin + end - source.start
                };
                let display = display.start.max(from)..display.end;
                if display.is_empty() {
                    continue;
                }
                let target = self
                    .links
                    .iter()
                    .position(|(span, _)| span.start <= start && end <= span.end);
                if target != link {
                    if link.is_some() {
                        self.out.push_str("</a>");
                    }
                    if let Some(index) = target {
                        self.out.push_str("<a href=\"");
                        escape(&mut self.out, &self.links[index].1);
                        self.out.push_str("\">");
                    }
                    link = target;
                }
                if segment.treatment == Treatment::Picture {
                    let mut pictures = block.pictures.iter();
                    if let Some((_, figure)) = pictures.find(|(at, _)| *at == source.start) {
                        let alt = unescape(&self.projection.source()[figure.alt.clone()]);
                        self.image(figure, &alt);
                    }
                    continue;
                }
                let code = block.kind == Kind::CodeFence;
                let mut style = segment.style;
                // A heading cell is bold of itself.
                style.bold &= block.kind != Kind::HeaderCell;
                styled(&mut self.out, &block.text[display], style, code);
            }
        }
        if link.is_some() {
            self.out.push_str("</a>");
        }
    }
}

fn styled(out: &mut String, text: &str, style: TextStyle, preformatted: bool) {
    let highlight = "<span style=\"background:yellow;mso-highlight:yellow\">";
    let code = format!("<span style=\"font-family:{MONOSPACE}\">");
    let look = look_style(style.look);
    let look = format!("<span style=\"{look}\">");
    let tags = [
        (!style.look.is_empty(), look.as_str(), "</span>"),
        (style.bold, "<b>", "</b>"),
        (style.italic, "<i>", "</i>"),
        (style.underline, "<u>", "</u>"),
        (style.strike, "<s>", "</s>"),
        (style.script == Script::Super, "<sup>", "</sup>"),
        (style.script == Script::Sub, "<sub>", "</sub>"),
        (style.highlight, highlight, "</span>"),
        (style.code && !preformatted, &code, "</span>"),
    ];
    for (_, open, _) in tags.iter().filter(|tag| tag.0) {
        out.push_str(open);
    }
    if preformatted {
        for ch in text.chars() {
            escape_char(out, ch);
        }
    } else {
        escape(out, text);
    }
    for (_, _, close) in tags.iter().rev().filter(|tag| tag.0) {
        out.push_str(close);
    }
}

fn look_style(look: TextLook) -> String {
    let mut style = String::new();
    if let Some(color) = look.color {
        let [red, green, blue] = color.rgb();
        write!(style, "color:#{red:02X}{green:02X}{blue:02X};").unwrap();
    }
    if let Some(fill) = look.fill {
        let [red, green, blue] = fill.rgb();
        write!(style, "background:#{red:02X}{green:02X}{blue:02X};").unwrap();
    }
    if look.small_caps {
        style.push_str("font-variant:small-caps;");
    }
    if let Some(font) = look.font {
        write!(style, "font-family:'{}';", font.name()).unwrap();
    }
    if let Some(size) = look.size {
        write!(style, "font-size:{size}pt;").unwrap();
    }
    style
}

/// Text as HTML, with every space kept.
fn escape(out: &mut String, text: &str) {
    let mut spaces = false;
    for ch in text.chars() {
        match ch {
            ' ' if spaces => out.push_str("&nbsp;"),
            '\n' => out.push_str("<br>"),
            '\t' => out.push_str("<span style=\"mso-tab-count:1\">&nbsp;&nbsp;&nbsp; </span>"),
            _ => escape_char(out, ch),
        }
        spaces = ch == ' ';
    }
}

fn escape_char(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\u{a0}' => out.push_str("&nbsp;"),
        _ => out.push(ch),
    }
}

/// The links to the web, by the source they cover. A link inside the document
/// goes nowhere elsewhere.
fn links(root: Node<'_>) -> Vec<(Range<usize>, String)> {
    std::iter::once(root)
        .chain(root.descendants())
        .filter_map(|node| {
            let target = child(node, Kind::Target)?;
            let href = match node.kind() {
                Kind::Link => unescape(target.text()),
                Kind::Autolink => folio_format::autolink_href(target.text()).into_owned(),
                _ => return None,
            };
            let scheme = href.split_once(':')?.0.to_ascii_lowercase();
            matches!(scheme.as_str(), "http" | "https" | "mailto" | "tel")
                .then(|| (node.span(), href))
        })
        .collect()
}

/// A line at the side of a cell, as a style sheet says it.
fn border(line: Option<CellLine>) -> String {
    let Some(line) = line else {
        return "none".into();
    };
    let style = match line.style.pattern {
        Pattern::Solid => "solid",
        Pattern::Double => "double",
        Pattern::Dotted => "dotted",
        Pattern::Dashed => "dashed",
    };
    let [red, green, blue] = line.color.map_or([0; 3], TextColor::rgb);
    let width = line.style.width();
    format!("{width}pt {style} #{red:02X}{green:02X}{blue:02X}")
}

#[cfg(test)]
mod tests {
    use std::{io, rc::Rc};

    use super::*;

    fn copied(source: &str, ranges: &[Range<usize>]) -> String {
        let page = page(&Projection::new(source), &Figures::default(), ranges);
        let (_, body) = page.split_once("<!--StartFragment-->").unwrap();
        let body = body.split_once("<!--EndFragment-->").unwrap().0;
        assert_eq!(body.matches('<').count(), body.matches('>').count());
        body.to_owned()
    }

    fn whole(source: &str) -> Range<usize> {
        0..source.len()
    }

    fn all(source: &str) -> String {
        copied(source, &[whole(source)])
    }

    #[test]
    fn headings_clauses_bullets_and_styles_keep_their_shape() {
        assert_eq!(
            all("# Sale\n#. **Price** & tax\n   #. Due\n\n- One\n  - Two\n- Three\n"),
            concat!(
                "<h1 style=\"margin:0 0 0 0pt\">Sale</h1>",
                "<p style=\"margin:0 0 0 18pt;text-indent:-18pt\">1.<span style=\"mso-tab-count:1\">&nbsp;&nbsp;</span><b>Price</b> &amp; tax</p>",
                "<p style=\"margin:0 0 0 36pt;text-indent:-18pt\">1.1<span style=\"mso-tab-count:1\">&nbsp;&nbsp;</span>Due</p>",
                "<p style=\"margin:0 0 0 0pt\">&nbsp;</p>",
                "<ul style=\"margin-top:0;margin-bottom:0\"><li style=\"margin:0\">One",
                "<ul style=\"margin-top:0;margin-bottom:0\"><li style=\"margin:0\">Two</li></ul></li>",
                "<li style=\"margin:0\">Three</li></ul>",
            )
        );
        assert_eq!(
            all("See [the *terms*](https://example.test/?a=1&b=2) {align=right}\n"),
            "<p style=\"margin:0 0 0 0pt;text-align:right\">See <a href=\"https://example.test/?a=1&amp;b=2\">the <i>terms</i></a></p>"
        );
        assert_eq!(
            all("> One\n> Two\n```\na  <b>\n```\n[line]\n"),
            concat!(
                "<blockquote style=\"margin:0 0 0 18pt\"><p style=\"margin:0 0 0 0pt\">One</p>",
                "<p style=\"margin:0 0 0 0pt\">Two</p></blockquote>",
                "<pre style=\"margin:0\">a  &lt;b&gt;</pre><hr>",
            )
        );
    }

    #[test]
    fn part_of_a_line_joins_the_text_where_it_is_pasted() {
        let source = "Pay **the full price** now.\n# Sale of shares\n#. Notice\n";
        let at = |text: &str| source.find(text).unwrap()..source.find(text).unwrap() + text.len();
        assert_eq!(copied(source, &[at("full price")]), "<b>full price</b>");
        assert_eq!(copied(source, &[at("shares")]), "shares");
        let heading = copied(source, &[at("Sale of shares")]);
        assert_eq!(
            heading,
            "<h1 style=\"margin:0 0 0 0pt\">Sale of shares</h1>"
        );
        assert!(copied(source, &[at("Notice")]).contains(">1.<"));
        assert_eq!(copied(source, &[at("otice")]), "otice");
    }

    /// The cells of each row, with their spans and text.
    fn rows(html: &str) -> Vec<Vec<String>> {
        html.split("<tr>")
            .skip(1)
            .map(|row| {
                row.split("<t")
                    .skip(1)
                    .map(|cell| {
                        let (tag, text) = cell.split_once('>').unwrap();
                        let spans: String = tag
                            .split(' ')
                            .filter(|part| part.contains("span="))
                            .map(|part| format!("{part} "))
                            .collect();
                        format!("{}:{spans}{}", &tag[..1], text.split("</t").next().unwrap())
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn tables_keep_their_joined_cells_and_parts_of_them_their_columns() {
        let source = "|= Fee {from=Fees} |= Due {align=right} |< |\n| A \\ **B** | 1 | 2 |\n|^ | 3 | 4 |\nEnd\n";
        let html = all(source);
        assert_eq!(
            rows(&html),
            [
                vec!["h:Fee", "h:colspan=\"2\" Due"],
                vec!["d:rowspan=\"2\" A<br><b>B</b>", "d:1", "d:2"],
                vec!["d:3", "d:4"],
            ]
            .map(|row| row.into_iter().map(str::to_owned).collect::<Vec<_>>())
        );
        assert!(html.contains("text-align:right"));
        let looked = all("| A {fill=accent bottom=\"double red\"} | B {border=none} |\n");
        assert!(
            looked.contains("border-bottom:2.25pt double #C62828"),
            "{looked}"
        );
        assert!(looked.contains(";background:#1F4E79") && looked.contains("border-left:none"));
        assert!(html.ends_with("</table><p style=\"margin:0 0 0 0pt\">End</p>"));
        // From the middle of the first row to the middle of the last.
        let part = source.find("Due").unwrap()..source.find(" 4").unwrap();
        assert_eq!(
            rows(&copied(source, &[part])),
            [
                vec!["h:", "h:colspan=\"2\" Due"],
                vec!["d:rowspan=\"2\" A<br><b>B</b>", "d:1", "d:2"],
                vec!["d:3", "d:"],
            ]
            .map(|row| row.into_iter().map(str::to_owned).collect::<Vec<_>>())
        );
        // Two rows below the start of the merged cell, and columns only.
        let part = source.find("1 |").unwrap()..source.find(" 4").unwrap();
        assert_eq!(
            rows(&copied(source, &[part])),
            [vec!["d:1", "d:2"], vec!["d:3", "d:"]]
                .map(|row| row.into_iter().map(str::to_owned).collect::<Vec<_>>())
        );
        let at = source.find("**B").unwrap() + 2;
        assert_eq!(
            copied(
                source,
                &[Range {
                    start: at,
                    end: at + 1
                }]
            ),
            "<b>B</b>"
        );
    }

    struct Asset(Vec<u8>);

    impl folio_format::Resources for Asset {
        fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn a_picture_goes_with_its_size_and_caption() {
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::new(200, 100)
            .write_to(&mut png, image::ImageFormat::WebP)
            .unwrap();
        let mut figures = Figures::default();
        figures.resources = Some(Rc::new(Asset(png.into_inner())));
        let source = "![A \"seal\"](assets/a.webp \"Signed\") {width=50%}\n";
        let html = page(&Projection::new(source), &figures, &[whole(source)]);
        assert!(html.contains("<img width=\"312\" height=\"156\" alt=\"A &quot;seal&quot;\" src=\"data:image/png;base64,iVBORw0KGgo"));
        assert!(html.contains(">Signed</p>"));
        // In a header it is among the words, and the header itself is no text.
        let source = "[header]\n  ![Logo](assets/a.webp){box=2.54x0} Alder {fill=#112233}\n";
        let html = page(&Projection::new(source), &figures, &[whole(source)]);
        assert!(
            html.contains("<img width=\"96\" height=\"48\" alt=\"Logo\""),
            "{html}"
        );
        assert!(html.contains(";background:#112233\">"), "{html}");
        assert!(!html.to_lowercase().contains("header"), "{html}");
    }

    /// Folio reads back what it wrote, as it reads what other apps write.
    #[test]
    fn a_copy_reads_back_as_the_same_text() {
        for source in [
            "# Sale\n**Price** and *tax*, ~~not~~ __fees__.\n\nLast",
            "- One\n  - Two\n- Three",
            "|= A |= B |\n| 1 \\ x | 2 |\n| 3 |< |",
        ] {
            let html = page(
                &Projection::new(source),
                &Figures::default(),
                &[whole(source)],
            );
            let read = folio_format::clipboard::import_html_fragment(&html, None, None).unwrap();
            assert_eq!(read.text, source);
        }
    }

    /// Writes the page of a document, to look at it in another program.
    #[test]
    #[ignore = "needs FOLIO_COPY_SOURCE and FOLIO_COPY_HTML"]
    fn write_a_copy() {
        let source = std::fs::read_to_string(std::env::var("FOLIO_COPY_SOURCE").unwrap()).unwrap();
        let html = page(
            &Projection::new(&source),
            &Figures::default(),
            &[whole(&source)],
        );
        std::fs::write(std::env::var("FOLIO_COPY_HTML").unwrap(), html).unwrap();
    }
}
