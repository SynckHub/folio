use craft_flow::{FBlock, Fmt, Inline, Kind, Para};

use super::{
    Imported, PastedPicture,
    source::{BOLD, ITALIC, Line, Output, STRIKE, TableCell, UNDERLINE, link_target},
};

pub fn import_rtf(bytes: &[u8]) -> Option<Imported> {
    craft_flow::begin_import();
    let document = craft_rtf::doc::parse(bytes).ok()?;
    let mut pictures = Vec::new();
    let mut imported = blocks(&document.blocks, &mut pictures).into_import()?;
    imported.pictures = pictures.into_iter().map(PastedPicture::Bytes).collect();
    Some(imported)
}

/// The bytes of the pictures, in order. Word describes a copy in HTML and RTF,
/// and only the RTF holds its pictures.
pub fn rtf_pictures(bytes: &[u8]) -> Vec<Vec<u8>> {
    import_rtf(bytes).map_or(Vec::new(), |imported| {
        imported
            .pictures
            .into_iter()
            .filter_map(|picture| match picture {
                PastedPicture::Bytes(bytes) => Some(bytes),
                PastedPicture::Address(_) => None,
            })
            .collect()
    })
}

fn blocks(blocks: &[FBlock], pictures: &mut Vec<Vec<u8>>) -> Output {
    let mut output = Output::default();
    let mut levels: Vec<Level> = Vec::new();
    for block in blocks {
        match block {
            FBlock::Para(paragraph) => {
                let mut lines = paragraph_lines(paragraph, pictures);
                if let Some(list) = paragraph.list {
                    while levels.last().is_some_and(|item| item.level > list.level) {
                        levels.pop();
                    }
                    let previous = levels
                        .last()
                        .copied()
                        .filter(|item| item.level == list.level);
                    if previous.is_some() {
                        levels.pop();
                    }
                    let continuing = previous
                        .filter(|item| item.start == list.start && item.ordered == list.ordered);
                    let ordinal = continuing
                        .map_or(i64::from(list.start), |item| item.ordinal.saturating_add(1));
                    let start = (list.ordered && continuing.is_none()).then_some(ordinal);
                    let indent = levels.iter().map(|l| l.width).sum();
                    let label = ordinal.to_string();
                    let width = output.item(
                        lines,
                        list.ordered,
                        start,
                        list.ordered.then_some(&label),
                        indent,
                    );
                    levels.push(Level {
                        level: list.level,
                        ordered: list.ordered,
                        start: list.start,
                        width,
                        ordinal,
                    });
                } else {
                    levels.clear();
                    if let Kind::Heading(level @ 1..=6) = paragraph.kind
                        && !lines[0].picture
                    {
                        lines[0].prefix(&"#".repeat(usize::from(level)), None, None);
                    }
                    output.lines.extend(lines);
                }
            }
            FBlock::Table(table) => {
                levels.clear();
                output.table(
                    table
                        .rows
                        .iter()
                        .map(|row| {
                            row.iter()
                                .map(|cell| TableCell {
                                    header: cell.header,
                                    colspan: cell.colspan.max(1) as usize,
                                    // The reader includes vertical continuation cells in each row.
                                    rowspan: 1,
                                    lines: self::blocks(&cell.blocks, pictures).finish(),
                                })
                                .collect()
                        })
                        .collect(),
                );
            }
        }
    }
    output
}

#[derive(Clone, Copy)]
struct Level {
    level: u8,
    ordered: bool,
    start: u32,
    width: usize,
    ordinal: i64,
}

fn paragraph_lines(paragraph: &Para, pictures: &mut Vec<Vec<u8>>) -> Vec<Line> {
    let mut output = Output::default();
    for runs in paragraph.inlines.chunk_by(|a, b| link(a) == link(b)) {
        if let Some(href) = link(&runs[0]) {
            let target = link_target(href, None);
            let mut label = Output::default();
            write_runs(&mut label, runs, pictures);
            label.end_paragraph();
            for (i, line) in label.lines.into_iter().enumerate() {
                if line.picture {
                    output.end(false);
                    output.lines.push(line);
                    continue;
                }
                if i > 0 {
                    output.end(true);
                }
                if !line.text.text.is_empty() {
                    output.line.link(line.text, href, target.as_deref(), None);
                }
            }
        } else {
            write_runs(&mut output, runs, pictures);
        }
    }
    output.end_paragraph();
    output.lines
}

fn link(inline: &Inline) -> Option<&str> {
    match inline {
        Inline::Text(_, format) => format.link.as_deref(),
        _ => None,
    }
}

fn write_runs(output: &mut Output, runs: &[Inline], pictures: &mut Vec<Vec<u8>>) {
    for inline in runs {
        match inline {
            Inline::Text(text, format)
            | Inline::Control {
                text, fmt: format, ..
            }
            | Inline::Field {
                result: text,
                fmt: format,
                ..
            }
            | Inline::Ruby {
                base: text,
                fmt: format,
                ..
            } => {
                output.push_lines(text, run_style(format));
            }
            Inline::Image(image) => {
                output.picture(pictures.len(), &image.alt, Some(image.w * 96. / 72.));
                pictures.push(image.data.to_vec());
            }
            Inline::Figure(text) | Inline::Equation { linear: text, .. } => {
                output.push_lines(text, 0)
            }
            _ => {}
        }
    }
}

fn run_style(format: &Fmt) -> u8 {
    (u8::from(format.bold) * BOLD)
        | (u8::from(format.italic) * ITALIC)
        | (u8::from(format.underline) * UNDERLINE)
        | (u8::from(format.strike) * STRIKE)
}
