//! Tables, with what the whole table says, its rows and its cells.

use std::fmt::Write as _;

use folio_format::{
    BlockAlignment, BoxLook, CellLook, ColumnAlignment, HouseStyle, Kind, Node, TableLines,
    TextColor, TextLook, TextSize, TextStyle, VerticalAlignment, is_dark, table::*,
};

use super::{
    BOX, BOX_EDGE, OpenBox, TABLE_HEADER_CELL, Writer,
    stand::{self, INDENT, leading, shade},
};
use crate::{DocxError, LossKind};

/// The line that a table has where nothing is said of it.
const LINE: &str = r#"w:val="single" w:sz="6" w:space="0" w:color="D6DBE0""#;

/// What is behind the headers of a table where nothing is said of it.
pub(crate) const HEADER_TINT: TextColor = TextColor::Rgb([0xf3, 0xf5, 0xf7]);

impl<'a> Writer<'a> {
    /// A box is a table with one cell, which holds lines, lists and tables and goes on on the next
    /// page as it does. Above and below it is the half of a line that is outside.
    pub(super) fn open_box(&mut self, look: &BoxLook, depth: usize) {
        self.flush_waiting();
        if look.corner > 0. {
            self.warn(LossKind::BoxCorners);
        }
        let indent = depth as i64 * INDENT;
        let width = (self.width - indent as f32 / 20.).max(1.);
        let twips = (width * 20.).round();
        let [up, side] = look.padding;
        write!(
            self.body,
            r#"<w:p><w:pPr><w:pStyle w:val="{BOX_EDGE}"/><w:keepNext/></w:pPr></w:p><w:tbl><w:tblPr><w:tblStyle w:val="{BOX}"/><w:tblW w:w="{twips}" w:type="dxa"/><w:tblInd w:w="{indent}" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar>"#
        )
        .unwrap();
        for (name, room) in [("top", up), ("left", side), ("bottom", up), ("right", side)] {
            let room = (room * 20.).round();
            write!(self.body, r#"<w:{name} w:w="{room}" w:type="dxa"/>"#).unwrap();
        }
        write!(
            self.body,
            r#"</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{twips}"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="{twips}" w:type="dxa"/><w:tcBorders>"#
        )
        .unwrap();
        for border in ["top", "left", "bottom", "right"] {
            stand::line(&mut self.body, border, look.border, 0);
        }
        self.body.push_str("</w:tcBorders>");
        if look.fill.is_some() {
            self.body.push_str(&shade(look.fill));
        }
        self.body.push_str("</w:tcPr>");
        self.boxed = Some(OpenBox {
            depth,
            width: self.width,
            start: self.body.len(),
        });
        self.width = (width - 2. * side).max(1.);
    }

    pub(super) fn close_box(&mut self) {
        self.flush_waiting();
        let Some(open) = self.boxed.take() else {
            return;
        };
        self.width = open.width;
        // There is always a line, and one after a table.
        if !self.body[open.start..].ends_with("</w:p>") {
            self.body.push_str("<w:p/>");
        }
        let after = crate::twips(self.usual.paragraph_spacing);
        write!(
            self.body,
            r#"</w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val="{BOX_EDGE}"/><w:spacing w:after="{after}"/></w:pPr></w:p>"#
        )
        .unwrap();
    }

    pub(super) fn table(
        &mut self,
        part: usize,
        table: Node<'a>,
        depth: usize,
    ) -> Result<(), DocxError> {
        self.flush_waiting();
        let own = look(table);
        let grid = grid(table);
        let columns = columns(&grid);
        let count = columns.len();
        let indent = (depth as i64 * INDENT) as usize;
        let mut measures: Vec<_> = columns
            .iter()
            .map(|column| ColumnMeasure::new(column.width))
            .collect();
        for cell in grid.iter().flatten().filter(|cell| cell.columns == 1) {
            measures[cell.column].measure("", 0., 0., false);
        }
        let room = (self.width - indent as f32 / 20.).max(1.);
        let widths: Vec<_> = column_widths(&measures, room, false)
            .into_iter()
            .map(|width| (width * 20.).round() as usize)
            .collect();
        // Word fits the columns to their content unless the document sizes them.
        let sized = columns.iter().any(|column| column.width.is_some());
        let (total, kind) = if sized {
            (widths.iter().sum(), "dxa")
        } else {
            (0, "auto")
        };
        write!(
            self.body,
            r#"<w:tbl><w:tblPr><w:tblW w:w="{total}" w:type="{kind}"/>"#
        )
        .unwrap();
        match own.place {
            Some(BlockAlignment::Center) => self.body.push_str(r#"<w:jc w:val="center"/>"#),
            Some(BlockAlignment::Right) => self.body.push_str(r#"<w:jc w:val="right"/>"#),
            _ => write!(self.body, r#"<w:tblInd w:w="{indent}" w:type="dxa"/>"#).unwrap(),
        }
        self.body.push_str("<w:tblBorders>");
        for border in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            let is_there = match own.lines {
                TableLines::All => true,
                TableLines::Rows => border == "insideH",
                TableLines::None => false,
            };
            match own.line {
                _ if !is_there => write!(self.body, r#"<w:{border} w:val="nil"/>"#).unwrap(),
                Some(line) => stand::line(&mut self.body, border, Some(line), 0),
                None => write!(self.body, "<w:{border} {LINE}/>").unwrap(),
            }
        }
        self.body.push_str("</w:tblBorders>");
        if sized {
            self.body.push_str(r#"<w:tblLayout w:type="fixed"/>"#);
        }
        let [up, side] = own.padding();
        self.body.push_str("<w:tblCellMar>");
        for (name, room) in [("top", up), ("left", side), ("bottom", up), ("right", side)] {
            let room = (room * 20.).round();
            write!(self.body, r#"<w:{name} w:w="{room}" w:type="dxa"/>"#).unwrap();
        }
        self.body.push_str("</w:tblCellMar></w:tblPr><w:tblGrid>");
        for width in &widths {
            write!(self.body, "<w:gridCol w:w=\"{width}\"/>").unwrap();
        }
        self.body.push_str("</w:tblGrid>");
        let house = HouseStyle {
            font: own.font.unwrap_or(self.house.font),
            size: own.size.map_or(self.house.size, TextSize::points),
            ..self.house
        };
        let usual = stand::text(self.usual, Kind::Cell, 0, None);
        let mut repeating_header = true;
        let lines = row_lines(&grid);
        let mut above: Vec<Vec<GridCell<'_>>> = Vec::new();
        for ((row, own_cells), lines) in table.children().zip(grid).zip(lines) {
            repeating_header &= row.kind() == Kind::HeaderRow;
            above.push(own_cells.clone());
            let mut own_cells = own_cells.into_iter().peekable();
            let cells: Vec<_> = cells(row).collect();
            self.body.push_str("<w:tr><w:trPr>");
            if cells.len() < count {
                let missing = count - cells.len();
                write!(self.body, "<w:gridAfter w:val=\"{missing}\"/>").unwrap();
            }
            self.body.push_str("<w:cantSplit/>");
            if let Some(height) = row_height(row) {
                let height = crate::twips(height);
                write!(self.body, r#"<w:trHeight w:val="{height}"/>"#).unwrap();
            }
            if repeating_header {
                self.body.push_str("<w:tblHeader/>");
            }
            self.body.push_str("</w:trPr>");
            for (index, &cell) in cells.iter().enumerate() {
                if cell.kind() == Kind::JoinedLeft {
                    continue;
                }
                let covered = 1 + cells[index + 1..]
                    .iter()
                    .take_while(|next| next.kind() == Kind::JoinedLeft)
                    .count();
                let merged = own_cells.next_if(|own| own.column == index);
                let header_cell = cell.kind() == Kind::HeaderCell;
                let width = widths[index..index + covered].iter().sum::<usize>();
                write!(
                    self.body,
                    r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>"#
                )
                .unwrap();
                if covered > 1 {
                    write!(self.body, r#"<w:gridSpan w:val="{covered}"/>"#).unwrap();
                }
                match merged {
                    None => self.body.push_str("<w:vMerge/>"),
                    Some(cell) if cell.rows > 1 => {
                        self.body.push_str(r#"<w:vMerge w:val="restart"/>"#);
                    }
                    Some(_) => {}
                }
                // What a joined cell looks like is said where it starts, for each of its rows.
                let first = merged.or_else(|| {
                    let mut open = above.iter().rev().flatten();
                    open.find(|own| own.column == index).copied()
                });
                let look = first.map_or(CellLook::default(), |own| own.look);
                let sides = [
                    ("top", lines.top[index]),
                    ("left", lines.sides[index]),
                    ("bottom", lines.bottom[index]),
                    ("right", lines.sides[index + covered]),
                ];
                if sides.iter().any(|(_, line)| line.is_some()) {
                    self.body.push_str("<w:tcBorders>");
                    for (side, line) in sides {
                        if let Some(line) = line {
                            stand::line(&mut self.body, side, line, 0);
                        }
                    }
                    self.body.push_str("</w:tcBorders>");
                }
                let tint = header_cell && own.tints_header();
                let tint = tint.then_some(HEADER_TINT);
                if let Some(fill) = look.fill.unwrap_or(tint) {
                    self.body.push_str(&shade(Some(fill)));
                }
                match look.vertical.unwrap_or_default() {
                    VerticalAlignment::Top => {}
                    VerticalAlignment::Middle => {
                        self.body.push_str(r#"<w:vAlign w:val="center"/>"#);
                    }
                    VerticalAlignment::Bottom => {
                        self.body.push_str(r#"<w:vAlign w:val="bottom"/>"#);
                    }
                }
                let open = self.open("p", merged.map(|cell| cell.node.span()).as_ref());
                write!(self.body, "</w:tcPr>{open}<w:pPr>").unwrap();
                let val = match merged.map(|cell| cell.alignment(&columns)) {
                    None | Some(ColumnAlignment::Left) => "left",
                    Some(ColumnAlignment::Center) => "center",
                    Some(ColumnAlignment::Right) => "right",
                };
                self.is_right_to_left =
                    merged.is_some_and(|cell| folio_format::is_right_to_left(cell.node.text()));
                // For Word the left is then the side where the text starts.
                let (bidi, val) = match val {
                    _ if !self.is_right_to_left => ("", val),
                    "right" => ("<w:bidi/>", "left"),
                    "left" if merged.is_some_and(|cell| cell.has_alignment(&columns)) => {
                        ("<w:bidi/>", "right")
                    }
                    _ => ("<w:bidi/>", val),
                };
                if header_cell && !repeating_header {
                    write!(self.body, r#"<w:pStyle w:val="{TABLE_HEADER_CELL}"/>"#).unwrap();
                }
                let tight = if house.font == self.usual.font {
                    self.no_space().to_owned()
                } else {
                    let line = leading(house.font, house.line_spacing);
                    format!(r#"<w:spacing w:after="0" w:line="{line}" w:lineRule="auto"/>"#)
                };
                write!(self.body, r#"{bidi}{tight}<w:jc w:val="{val}"/></w:pPr>"#).unwrap();
                let on_dark = look.fill.flatten().is_some_and(|fill| is_dark(fill.rgb()));
                let on_dark = on_dark.then_some(TextColor::Rgb([0xff; 3]));
                let shown = TextLook {
                    color: look
                        .color
                        .or(on_dark)
                        .or(self.ink)
                        .or(Some(self.house.color)),
                    font: Some(house.font),
                    size: TextSize::new(house.size),
                    bold: Some(look.bold.unwrap_or(header_cell)),
                    ..TextLook::default()
                };
                let mut contents = String::new();
                let own_room = if sized { width as f32 / 20. } else { room };
                let size = std::mem::replace(&mut self.width, (own_room - 2. * side).max(1.));
                self.inline(
                    &mut contents,
                    part,
                    cell,
                    TextStyle {
                        look: shown.beyond(usual),
                        ..TextStyle::default()
                    },
                )?;
                self.width = size;
                self.comments.place(&mut contents, cell.span().end);
                write!(self.body, "{contents}</w:p></w:tc>").unwrap();
            }
            self.body.push_str("</w:tr>");
        }
        self.body.push_str("</w:tbl>");
        Ok(())
    }
}
