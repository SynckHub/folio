//! A sheet as a web page. The browser breaks the lines and makes the rows as high as they need.
//!
//! The file can come from anybody. All that it says is escaped, and of a look only colors,
//! numbers and known words get into the page.

use std::fmt::Write as _;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use folio_format::{
    Document, Kind as Syntax, PageFont, Resources, RunKind, Script, TextStyle, parse,
};
use folio_print::{Over, OverLook, OverPlace, Rect, paint_over, turned_room};
use sheet_core::{
    Block, Book, Id, Kind, Line, OnCells, ShownKind, Sign, Sparkline, Tab, UNDER,
    over::{COLUMN, Lies, ROW, lies},
    strokes,
};
use sheet_format::{Attribute, Emphasis, Look};
use sheet_links::windows::{ENGLISH, on_cells};

use crate::SheetPage;

/// More rows than these take a browser too long.
const MOST_ROWS: u32 = 5_000;
/// White space at the sides of a cell, and the room of an icon.
const PAD: f64 = 6.;
const ICON: f64 = 16.;
/// Points in a pixel, and pixels of a picture in a point.
const POINTS: f32 = 0.75;
const SHARP: f32 = 2. / POINTS;
const INK: &str = "#1f2328";
const LINK: &str = "#0b57d0";

const STYLE: &str = "\
body{margin:16px;font:13px/1.32 Inter,system-ui,sans-serif;color:#1f2328;background:#fff}\
h1{font-size:20px}h2{font-size:16px}h3,h4,h5,h6{font-size:14px}\
h1,h2,h3,h4,h5,h6,p{margin:0 0 8px;max-width:760px}p{white-space:pre-wrap}\
section{margin:0 0 24px}.charts{position:relative}\
table{table-layout:fixed;border-collapse:collapse;width:0;font-variant-numeric:tabular-nums}\
td{position:relative;height:16px;padding:4px 6px;white-space:pre;vertical-align:bottom}\
.lines td{border:1px solid #d6dbe0}\
tr.names td{font-weight:700;background:#f3f5f7;vertical-align:middle;position:sticky;top:0;z-index:2}\
tr.total td{font-weight:700;border-top:1px solid #1f2328}\
td.cut{overflow:hidden}td.wrap{white-space:pre-wrap;overflow-wrap:anywhere}\
td>svg{position:absolute}td>.over,.charts>.over{position:absolute;z-index:1;max-width:none}\
mark{background:#ffedac;color:inherit}code{background:#eceff3;font-family:ui-monospace,monospace}\
a{color:#0b57d0}img{display:block}";

pub fn page(book: &Book, tab: &Tab, resources: &dyn Resources) -> SheetPage {
    let mut page = SheetPage {
        html: format!("<!doctype html><meta charset=\"utf-8\"><style>{STYLE}</style>"),
        left_out: 0,
    };
    for block in &tab.blocks {
        match block {
            Block::Space(_) => {}
            Block::Broken(text, _) => {
                let _ = write!(page.html, "<p>{}</p>", escaped(text.trim()));
            }
            Block::Section(section) => {
                if let Some(text) = section.words() {
                    words(&mut page.html, &parse(text));
                    continue;
                }
                if let Kind::Buttons(_) = section.kind {
                    for (column, values) in book.chosen(section.id) {
                        let values = escaped(&values.join(", "));
                        let _ = write!(page.html, "<p><b>{}:</b> {values}</p>", escaped(&column));
                    }
                    continue;
                }
                let name = escaped(&section.name);
                let _ = write!(page.html, "<section><h3>{name}</h3>");
                match section.is_charts() {
                    true => charts(&mut page.html, book, section.id, resources),
                    false => page.left_out += table(&mut page.html, book, section.id, resources),
                }
                page.html += "</section>";
            }
        }
    }
    page
}

/// The rows or the columns that are seen, by their number, with their size if somebody chose one.
fn seen_lines(lines: &[Line], last: u32) -> Vec<(u32, Option<f64>)> {
    let mut lines = lines.iter().peekable();
    let mut seen = Vec::new();
    for at in 1..=last {
        while lines.next_if(|line| line.last < at).is_some() {}
        let line = lines.peek().filter(|line| line.first <= at);
        if line.is_none_or(|line| !line.hidden) {
            seen.push((at, line.and_then(|line| line.size)));
        }
    }
    seen
}

/// Gives how many rows are left out.
fn table(html: &mut String, book: &Book, id: Id, resources: &dyn Resources) -> u32 {
    let Ok(section) = book.section(id) else {
        return 0;
    };
    let is_grid = section.grid().is_some();
    let things = book.things(id);
    let (rows, columns) = match is_grid {
        // The empty ones after the last cell are only there to write in.
        true => {
            let used = book.used(id);
            let of_things = things.iter().map(|on| (on.at.last_row, on.at.last_column));
            of_things.fold(used, |used, on| (used.0.max(on.0), used.1.max(on.1)))
        }
        false => section.size(),
    };
    let left_out = rows.saturating_sub(MOST_ROWS);
    let filtered = book.rows_left_out(id);
    let mut rows = seen_lines(&book.row_lines(id), rows.min(MOST_ROWS));
    rows.retain(|(row, _)| !filtered.contains(row));
    let columns = seen_lines(&book.column_lines(id), columns);
    let columns: Vec<_> = columns
        .into_iter()
        .map(|(column, size)| {
            (
                column,
                size.unwrap_or_else(|| {
                    book.fitting_width(id, column, &mut |text, size, is_bold| {
                        folio_print::text_width(text, PageFont::Inter, size, is_bold)
                    })
                    .max(COLUMN)
                }),
            )
        })
        .collect();
    let has_lines = section.grid().is_none_or(|grid| !grid.plain);
    *html += match has_lines {
        true => "<table class=\"lines\"><colgroup>",
        false => "<table><colgroup>",
    };
    for (_, width) in &columns {
        let _ = write!(html, "<col style=\"width:{width}px\">");
    }
    *html += "</colgroup>";
    let merges = book.merges(id);
    for (row, height) in &rows {
        let height = height.filter(|height| *height != ROW);
        let height = height.map_or(String::new(), |height| {
            format!(" style=\"height:{height}px\"")
        });
        let names = if !is_grid && *row == 1 {
            " class=\"names\""
        } else {
            ""
        };
        let _ = write!(html, "<tr{names}{height}>");
        for (index, (column, width)) in columns.iter().enumerate() {
            let merge = merges.iter().find(|merge| merge.contains(*row, *column));
            let mut spans = String::new();
            if let Some(merge) = merge {
                let of_rows = rows.iter().map(|(row, _)| *row);
                let of_rows: Vec<_> = of_rows
                    .filter(|row| (merge.row..=merge.last_row).contains(row))
                    .collect();
                let of_columns = columns.iter().map(|(column, _)| *column);
                let of_columns: Vec<_> = of_columns
                    .filter(|column| (merge.column..=merge.last_column).contains(column))
                    .collect();
                // The first of them that is seen stands for all.
                if (of_rows[0], of_columns[0]) != (*row, *column) {
                    continue;
                }
                let (rows, columns) = (of_rows.len(), of_columns.len());
                spans = format!(" rowspan=\"{rows}\" colspan=\"{columns}\"");
            }
            let at = merge.map_or((*row, *column), |merge| (merge.row, merge.column));
            let next = columns.get(index + 1);
            let is_cut = next.is_some_and(|(next, _)| book.is_filled(id, *row, *next));
            let on = things.iter().filter(|on| (on.at.row, on.at.column) == at);
            let over: String = on.map(|on| over(book, id, on, resources)).collect();
            cell(html, book, (id, at.0, at.1), &spans, *width, is_cut, &over);
        }
        *html += "</tr>";
    }
    let totals: Vec<_> = columns
        .iter()
        .map(|(column, _)| book.column_total(id, *column, filtered, book.numbers()))
        .collect();
    if totals.iter().any(Option::is_some) {
        *html += "<tr class=\"total\">";
        for total in totals {
            let text = total.map_or(String::new(), |(_, text)| escaped(&text));
            let _ = write!(html, "<td style=\"text-align:right\">{text}</td>");
        }
        *html += "</tr>";
    }
    *html += "</table>";
    left_out
}

fn cell(
    html: &mut String,
    book: &Book,
    (id, row, column): (Id, u32, u32),
    spans: &str,
    width: f64,
    is_cut: bool,
    over: &str,
) {
    let section = book.section(id).ok();
    let of = section.and_then(|section| section.columns().get(column as usize - 1));
    let is_name = section.is_some_and(|section| section.grid().is_none()) && row == 1;
    let shown = book.shown(id, row, column);
    let mut look = match is_name {
        true => Look::default(),
        false => book.look_of_style(shown.style),
    };
    if let Some(by_value) = &shown.by_value {
        look.extend(by_value);
    }
    let mut text = String::new();
    let mut drawing = String::new();
    if let Some(is_ticked) = shown.is_ticked {
        text += if is_ticked { "\u{2611}" } else { "\u{2610}" };
    } else if let Some(chart) = book.sparkline(id, row, column) {
        let ink = look.get(Attribute::Color).and_then(color).unwrap_or(LINK);
        drawing = small_chart(chart, ink);
    } else if !is_name && row > 1 && of.is_some_and(|column| column.look.is_file()) {
        // A document is known by its name.
        let name = shown.text.rsplit(['/', '\\']).next();
        text += &escaped(name.unwrap_or_default());
    } else {
        for (words, emphasis) in shown.words() {
            text += &tagged(escaped(words), emphasis);
        }
        text = tagged(text, look.marks());
    }
    let mut style = style_of(&look);
    if look.get(Attribute::Color).is_none()
        && let Some(color) = shown.color.as_deref().and_then(color)
    {
        let _ = write!(style, "color:{color};");
    }
    let align = look.get(Attribute::Align);
    if align.is_none_or(|align| align == "none") {
        let kind = match is_name {
            true => book.shown(id, 2, column).kind,
            false => shown.kind,
        };
        style += match kind {
            ShownKind::Number => "text-align:right;",
            ShownKind::YesNo | ShownKind::Error => "text-align:center;",
            ShownKind::Text | ShownKind::Empty => "",
        };
    }
    match book.sign(id, row, column) {
        Some(Sign::Bar {
            color: of,
            from,
            to,
        }) => {
            if let Some(of) = color(of) {
                let (from, to) = (from * 100., to * 100.);
                let _ = write!(
                    style,
                    "background-image:linear-gradient(90deg,transparent {from}%,{of}80 {from}%,\
                     {of}80 {to}%,transparent {to}%);"
                );
            }
        }
        Some(Sign::Icon(icon, of)) => {
            drawing = icon_svg(&icon.forms(), color(of).unwrap_or(INK));
            let _ = write!(style, "padding-left:{}px;", PAD + ICON);
        }
        None => {}
    }
    if let Some(link) = book.link(id, row, column).filter(|link| is_address(link)) {
        let link = escaped(&link);
        text =
            format!("<a href=\"{link}\" target=\"_blank\" rel=\"noopener noreferrer\">{text}</a>");
    }
    let wraps = look.has(Attribute::Wrap) || align == Some("justify");
    let class = match (wraps, is_cut && shown.kind == ShownKind::Text) {
        (true, _) => " class=\"wrap\"",
        (false, true) => " class=\"cut\"",
        _ => "",
    };
    // A long text would make the column wider in some browsers.
    let _ = write!(style, "max-width:{width}px;");
    let _ = write!(
        html,
        "<td{spans}{class} style=\"{style}\">{drawing}{text}{over}</td>"
    );
}

fn style_of(look: &Look) -> String {
    let mut css = String::new();
    for (attribute, value) in look.iter() {
        let side = |name: &str| {
            let (line, of) = value.split_once(' ').unwrap_or((value, INK));
            let line = match line {
                "thin" => "1px solid",
                "medium" => "2px solid",
                "thick" => "3px solid",
                "double" => "3px double",
                "dotted" => "1px dotted",
                "dashed" => "1px dashed",
                _ => return String::new(),
            };
            format!("border-{name}:{line} {};", color(of).unwrap_or(INK))
        };
        let on = value == "yes";
        let number = value
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite());
        css += &match attribute {
            Attribute::Bold if on => "font-weight:700;".into(),
            Attribute::Italic if on => "font-style:italic;".into(),
            Attribute::Color => color(value).map_or_else(String::new, |of| format!("color:{of};")),
            Attribute::Fill => {
                color(value).map_or_else(String::new, |of| format!("background-color:{of};"))
            }
            Attribute::Align => match value {
                "left" | "center" | "right" | "justify" => format!("text-align:{value};"),
                "across" => "text-align:center;".into(),
                _ => String::new(),
            },
            Attribute::Vertical => match value {
                "top" | "middle" => format!("vertical-align:{value};"),
                _ => String::new(),
            },
            Attribute::Size => match number {
                Some(points) => format!("font-size:{:.1}px;", points / 11. * 13.),
                None => String::new(),
            },
            Attribute::Indent => match number {
                Some(steps) => format!("padding-left:{}px;", PAD + steps * 9.),
                None => String::new(),
            },
            Attribute::Turn => match number {
                Some(degrees) if degrees >= 45. => "writing-mode:vertical-rl;".into(),
                Some(degrees) if degrees <= -45. => "writing-mode:sideways-lr;".into(),
                _ => String::new(),
            },
            Attribute::Top => side("top"),
            Attribute::Right => side("right"),
            Attribute::Bottom => side("bottom"),
            Attribute::Left => side("left"),
            _ => String::new(),
        };
    }
    let line = [
        (Attribute::Underline, "underline"),
        (Attribute::Strike, "line-through"),
    ];
    let line: Vec<_> = line
        .iter()
        .filter(|(attribute, _)| look.has(*attribute))
        .map(|(_, name)| *name)
        .collect();
    if !line.is_empty() {
        let _ = write!(css, "text-decoration:{};", line.join(" "));
    }
    css
}

/// Nothing but a color as `#1f2328` gets into the page.
fn color(text: &str) -> Option<&str> {
    let digits = text.strip_prefix('#')?;
    let is_color = digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    is_color.then_some(text)
}

/// A place in the folio cannot be opened from here.
fn is_address(link: &str) -> bool {
    let link = link.to_ascii_lowercase();
    let known = ["https://", "http://", "mailto:"];
    known.iter().any(|start| link.starts_with(start))
}

fn points(form: &[(f32, f32)]) -> String {
    let points = form.iter().map(|(x, y)| format!("{x:.3},{y:.3}"));
    points.collect::<Vec<_>>().join(" ")
}

fn icon_svg(forms: &[Vec<(f32, f32)>], ink: &str) -> String {
    let forms: String = forms
        .iter()
        .map(|form| format!("<polygon points=\"{}\"/>", points(form)))
        .collect();
    format!(
        "<svg viewBox=\"0 0 1 1\" width=\"12\" height=\"12\" style=\"left:{PAD}px;bottom:6px\" \
         fill=\"{ink}\">{forms}</svg>"
    )
}

fn small_chart(chart: &Sparkline, ink: &str) -> String {
    let mut parts = String::new();
    for stroke in strokes(chart) {
        let (points, ink) = (
            points(&stroke.points),
            if stroke.is_under { UNDER } else { ink },
        );
        parts += &match stroke.is_line {
            true => format!(
                "<polyline points=\"{points}\" fill=\"none\" stroke=\"{ink}\" \
                 stroke-width=\"1.5\" vector-effect=\"non-scaling-stroke\"/>"
            ),
            false => format!("<polygon points=\"{points}\" fill=\"{ink}\"/>"),
        };
    }
    format!(
        "<svg viewBox=\"0 0 1 1\" preserveAspectRatio=\"none\" \
         style=\"left:3px;top:3px;width:calc(100% - 6px);height:calc(100% - 6px);\
         overflow:visible\">{parts}</svg>"
    )
}

/// What lies on the cells, from the corner of its first cell.
fn over(book: &Book, id: Id, on: &OnCells, resources: &dyn Resources) -> String {
    let [columns, rows] = book.axes(id);
    let axes = sheet_core::over::Axes {
        columns: &columns,
        rows: &rows,
    };
    let Some(lies) = lies(axes, on, 1.) else {
        return String::new();
    };
    let corner = (columns.start(on.at.column), rows.start(on.at.row));
    let lies = lies.moved((-corner.0, -corner.1));
    let point = |at: (f64, f64)| (at.0 as f32 * POINTS, at.1 as f32 * POINTS);
    let place = match lies {
        Lies::Line(from, to) => OverPlace::Line([point(from), point(to)]),
        Lies::Room(from, to) => {
            let (from, to) = (point(from), point(to));
            OverPlace::Room(Rect {
                left: from.0,
                top: from.1,
                width: to.0 - from.0,
                height: to.1 - from.1,
            })
        }
    };
    let over = Over {
        thing: on.thing.clone(),
        place,
        seen: on_cells(book, &on.thing, ENGLISH),
    };
    picture(over, resources)
}

/// Around a thing there is room for its border.
const AROUND: f32 = 3.;

fn picture(mut over: Over, resources: &dyn Resources) -> String {
    let room = turned_room(over.place.rect(), Over::turn_of(&over.thing));
    let (left, top) = (room.left - AROUND, room.top - AROUND);
    let size = (room.width + 2. * AROUND, room.height + 2. * AROUND);
    over.place = over.place.moved((-left, -top));
    let look = OverLook::PAPER;
    let Ok(image) = paint_over(&over, size, SHARP, &look, resources, true) else {
        return String::new();
    };
    let mut png = std::io::Cursor::new(Vec::new());
    if image.write_to(&mut png, image::ImageFormat::Png).is_err() {
        return String::new();
    }
    let alt = over.thing.attributes.get("alt").unwrap_or_default();
    format!(
        "<img class=\"over\" alt=\"{}\" src=\"data:image/png;base64,{}\" \
         style=\"left:{}px;top:{}px;width:{}px;height:{}px\">",
        escaped(alt),
        STANDARD.encode(png.into_inner()),
        left / POINTS,
        top / POINTS,
        size.0 / POINTS,
        size.1 / POINTS,
    )
}

/// The charts of a section of them, where they stand in the app.
fn charts(html: &mut String, book: &Book, id: Id, resources: &dyn Resources) {
    let things = book.things(id);
    let bottoms = things.iter().map(|on| {
        let size = on.thing.attributes.pixels("height");
        on.thing.attributes.inset().unwrap_or_default()[1] + size.unwrap_or_default()
    });
    let height = bottoms.fold(0., f64::max);
    let _ = write!(html, "<div class=\"charts\" style=\"height:{height}px\">");
    for on in &things {
        *html += &over(book, id, on, resources);
    }
    *html += "</div>";
}

/// The texts between the tables.
fn words(html: &mut String, document: &Document) {
    for block in document.blocks() {
        let tag = match block.kind() {
            Syntax::Blank | Syntax::Bom => continue,
            Syntax::Heading(level) => format!("h{}", level.clamp(1, 6)),
            _ => "p".into(),
        };
        let mut text = String::new();
        for run in block.visible_runs() {
            match run.kind {
                RunKind::Visible(style) => {
                    let words = escaped(&document.source()[run.source]);
                    text += &tagged(words, emphasis_of(style));
                }
                RunKind::Break => text += "<br>",
                RunKind::Hidden => {}
            }
        }
        let _ = write!(html, "<{tag}>{}</{tag}>", text.trim_end());
    }
}

fn emphasis_of(style: TextStyle) -> Emphasis {
    let all = [
        (style.bold, Emphasis::BOLD),
        (style.italic, Emphasis::ITALIC),
        (style.underline, Emphasis::UNDERLINE),
        (style.strike, Emphasis::STRIKE),
        (style.highlight, Emphasis::HIGHLIGHT),
        (style.code, Emphasis::CODE),
        (style.script == Script::Super, Emphasis::SUPERSCRIPT),
        (style.script == Script::Sub, Emphasis::SUBSCRIPT),
    ];
    let has = all.into_iter().filter(|(has, _)| *has);
    has.fold(Emphasis::NONE, |all, (_, one)| all.with(one))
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
    if words.is_empty() {
        return words;
    }
    let tags = tags.iter().filter(|(one, _)| emphasis.has(*one));
    tags.fold(words, |words, (_, tag)| format!("<{tag}>{words}</{tag}>"))
}

fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped += "&amp;",
            '<' => escaped += "&lt;",
            '>' => escaped += "&gt;",
            '"' => escaped += "&quot;",
            '\'' => escaped += "&#39;",
            c => escaped.push(c),
        }
    }
    escaped
}
