//! The cells of a sheet of an old workbook, and all that is about them.

use std::{collections::BTreeMap, collections::HashMap, fmt::Write as _};

use sheet_format::{Cells, MAX_COLUMNS, MAX_ROWS, cell_name};

use super::{
    Book,
    formulas::{self, LAST, Words},
    records::{Data, Record},
    xml,
};

/// A sheet as it is written.
pub struct Sheet {
    pub text: String,
    /// Where its links lead to, outside of the workbook.
    pub targets: Vec<String>,
    /// By their cell: who wrote it, and what.
    pub comments: Vec<(String, String, String)>,
}

/// From 0, the row first.
type Place = (u16, u16);

#[derive(Default)]
struct Reader {
    rows: BTreeMap<u16, String>,
    cells: BTreeMap<Place, Cell>,
    /// Formulas of several cells, by the first of those that have it.
    shared: HashMap<Place, (Vec<u8>, Vec<u8>)>,
    columns: String,
    usual: (String, String),
    /// Whether the lines between the cells show, and whether the first ones stay in sight.
    shows_lines: bool,
    is_frozen: bool,
    pane: Option<(u16, u16)>,
    outline: String,
    merges: String,
    links: String,
    choices: String,
    conditions: Vec<Condition>,
    /// The cells that the next conditions are for, the first of them, and the number of the group.
    group: Option<(String, Place, u16)>,
    targets: Vec<String>,
    /// The texts of boxes by their number, and the box that the next one is of.
    boxes: HashMap<u16, String>,
    last_box: u16,
    notes: Vec<(Place, u16, String)>,
    last: Place,
}

struct Condition {
    /// The number of its group, and which it is of those.
    group: (u16, u16),
    area: String,
    about: String,
    look: usize,
    /// Whether those after it do not count where it is true.
    stops: bool,
}

#[derive(Default)]
struct Cell {
    look: u16,
    value: Value,
    formula: Option<Formula>,
}

#[derive(Default)]
enum Value {
    #[default]
    Nothing,
    Number(f64),
    Shared(u32),
    Text(String),
    Boolean(bool),
    Error(&'static str),
}

enum Formula {
    Own(Vec<u8>, Vec<u8>),
    /// That of another cell.
    Same(Place),
    /// One for several cells together.
    Array(Cells, Vec<u8>, Vec<u8>),
    /// What a sensitivity table calculates.
    Table(String),
}

pub fn read<'a>(records: impl Iterator<Item = Record<'a>>, book: &mut Book) -> Sheet {
    let mut reader = Reader {
        shows_lines: true,
        ..Reader::default()
    };
    // Charts in the sheet have records of their own between these.
    let mut depth = 0;
    for mut record in records {
        match record.kind {
            0x0809 => depth += 1,
            0x000A if depth <= 1 => break,
            0x000A => depth -= 1,
            _ if depth > 1 => {}
            kind => _ = reader.read(kind, &mut record.data, book),
        }
    }
    reader.write(&book.words)
}

/// `B2:C5` of rows and columns from 0. A sheet has more of them now, so what went to its end does
/// so again.
fn cells(rows: (u16, u16), columns: (u16, u16)) -> Cells {
    let own = |number: u16| u32::from(number) + 1;
    let is_all = |(first, last): (u16, u16), end: u16| first == 0 && last == end;
    Cells {
        row: own(rows.0),
        column: own(columns.0),
        last_row: match is_all(rows, LAST.0) {
            true => MAX_ROWS,
            false => own(rows.1),
        },
        last_column: match is_all(columns, LAST.1) {
            true => MAX_COLUMNS,
            false => own(columns.1),
        },
    }
}

fn range(data: &mut Data) -> Option<Cells> {
    Some(cells(
        (data.u16()?, data.u16()?),
        (data.u16()?, data.u16()?),
    ))
}

/// Several, as they are written, and the first cell of them all.
fn ranges(data: &mut Data) -> Option<(String, Place)> {
    let all = (0..data.u16()?).map(|_| range(data));
    let all: Vec<Cells> = all.collect::<Option<_>>()?;
    let row = all.iter().map(|cells| cells.row).min()?;
    let column = all.iter().map(|cells| cells.column).min()?;
    let texts: Vec<String> = all.iter().map(ToString::to_string).collect();
    Some((texts.join(" "), ((row - 1) as u16, (column - 1) as u16)))
}

/// A number in four bytes.
fn short_number(bits: u32) -> f64 {
    let number = match bits & 2 {
        0 => f64::from_bits(u64::from(bits & !3) << 32),
        _ => f64::from(bits as i32 >> 2),
    };
    if bits & 1 == 1 { number / 100. } else { number }
}

impl Reader {
    fn put(&mut self, place: Place, look: u16, value: Value) {
        let cell = Cell {
            look,
            value,
            formula: None,
        };
        self.cells.insert(place, cell);
    }

    fn read(&mut self, kind: u16, data: &mut Data, book: &mut Book) -> Option<()> {
        match kind {
            // Cells with one value each.
            0x0201 | 0x0203 | 0x0204 | 0x0205 | 0x027E | 0x00FD | 0x00D6 => {
                let (place, look) = ((data.u16()?, data.u16()?), data.u16()?);
                let value = match kind {
                    0x0203 => Value::Number(data.f64()?),
                    0x027E => Value::Number(short_number(data.u32()?)),
                    0x00FD => Value::Shared(data.u32()?),
                    0x0204 => Value::Text(data.text()?),
                    0x00D6 => {
                        let text = data.text()?;
                        let runs = (0..data.u16()?).map(|_| Some((data.u16()?, data.u16()?)));
                        let runs: Vec<_> = runs.collect::<Option<_>>()?;
                        Value::Shared(book.add(&text, &runs))
                    }
                    0x0205 => {
                        let (value, is_error) = (data.u8()?, data.u8()? != 0);
                        match is_error {
                            true => Value::Error(formulas::error(value)?),
                            false => Value::Boolean(value != 0),
                        }
                    }
                    _ => Value::Nothing,
                };
                self.put(place, look, value);
            }
            // Several cells in a row, with the last column at the end.
            0x00BD | 0x00BE => {
                let (row, mut column) = (data.u16()?, data.u16()?);
                let size = if kind == 0x00BD { 6 } else { 2 };
                let all = data.rest();
                for cell in all.get(..all.len().checked_sub(2)?)?.chunks_exact(size) {
                    let mut cell = Data::of(cell);
                    let look = cell.u16()?;
                    let value = cell.u32().map(short_number);
                    self.put(
                        (row, column),
                        look,
                        value.map_or(Value::Nothing, Value::Number),
                    );
                    column = column.checked_add(1)?;
                }
            }
            0x0006 => self.formula(data)?,
            0x0207 => {
                let text = data.text()?;
                self.cells.get_mut(&self.last)?.value = Value::Text(text);
            }
            0x04BC => {
                data.take(8)?;
                let steps = data.u16()?.into();
                let steps = data.take(steps)?;
                self.shared.insert(self.last, (steps, data.rest().into()));
            }
            0x0221 => {
                let area = self.small_range(data)?;
                data.take(6)?;
                let steps = data.u16()?.into();
                let steps = data.take(steps)?;
                let formula = Formula::Array(area, steps, data.rest().into());
                self.cells.get_mut(&self.last)?.formula = Some(formula);
            }
            0x0236 => {
                let area = self.small_range(data)?;
                let about = data.u16()?;
                let input = |data: &mut Data| {
                    let (row, column) = (data.u16()?, data.u16()?);
                    Some(cell_of((row, column)))
                };
                let (first, second) = (input(data)?, input(data)?);
                let is_of_row = u8::from(about & 0x04 != 0);
                let mut text = format!("t=\"dataTable\" ref=\"{area}\" ");
                _ = match about & 0x08 {
                    0 => write!(text, "dtr=\"{is_of_row}\" r1=\"{first}\""),
                    _ => write!(text, "dt2D=\"1\" dtr=\"1\" r1=\"{first}\" r2=\"{second}\""),
                };
                self.cells.get_mut(&self.last)?.formula = Some(Formula::Table(text));
            }
            _ => self.about_cells(kind, data, book)?,
        }
        Some(())
    }

    /// With columns of one byte.
    fn small_range(&self, data: &mut Data) -> Option<Cells> {
        let rows = (data.u16()?, data.u16()?);
        Some(cells(rows, (data.u8()?.into(), data.u8()?.into())))
    }

    fn formula(&mut self, data: &mut Data) -> Option<()> {
        let (place, look) = ((data.u16()?, data.u16()?), data.u16()?);
        let shown = data.take(8)?;
        let value = match shown[..] {
            // A text comes in the next record.
            [0 | 3, .., 0xFF, 0xFF] => Value::Text(String::new()),
            [1, _, value, .., 0xFF, 0xFF] => Value::Boolean(value != 0),
            [2, _, code, .., 0xFF, 0xFF] => Value::Error(formulas::error(code)?),
            _ => Value::Number(Data::of(&shown).f64()?),
        };
        data.take(6)?;
        let steps = data.u16()?.into();
        let steps = data.take(steps)?;
        self.put(place, look, value);
        self.last = place;
        let mut there = Data::of(steps.get(1..)?);
        self.cells.get_mut(&place)?.formula = match steps[0] {
            0x01 => Some(Formula::Same((there.u16()?, there.u16()?))),
            0x02 => None,
            _ => Some(Formula::Own(steps, data.rest().into())),
        };
        Some(())
    }

    fn about_cells(&mut self, kind: u16, data: &mut Data, book: &mut Book) -> Option<()> {
        match kind {
            0x0208 => {
                let row = data.u16()?;
                data.take(4)?;
                let height = f64::from(data.u16()? & 0x7FFF) / 20.;
                data.take(4)?;
                let about = data.u32()?;
                let mut text = format!(" ht=\"{height}\"");
                for (is_so, name) in [
                    (about & 0x10 != 0, "collapsed"),
                    (about & 0x20 != 0, "hidden"),
                    (about & 0x40 != 0, "customHeight"),
                    (about & 0x80 != 0, "customFormat"),
                ] {
                    if is_so {
                        _ = write!(text, " {name}=\"1\"");
                    }
                }
                let (level, look) = (about & 7, about >> 16 & 0xFFF);
                _ = write!(text, " outlineLevel=\"{level}\" s=\"{look}\"");
                self.rows.insert(row, text);
            }
            0x007D => {
                let (first, last) = (data.u16()?, data.u16()?);
                let width = f64::from(data.u16()?) / 256.;
                let (look, about) = (data.u16()?, data.u16()?);
                let last = match last >= LAST.1 {
                    true => MAX_COLUMNS,
                    false => u32::from(last) + 1,
                };
                _ = write!(
                    self.columns,
                    "<col min=\"{}\" max=\"{}\" width=\"{width}\" customWidth=\"{}\" style=\"{look}\" \
                     hidden=\"{}\" outlineLevel=\"{}\" collapsed=\"{}\"/>",
                    u32::from(first) + 1,
                    last,
                    about >> 1 & 1,
                    about & 1,
                    about >> 8 & 7,
                    about >> 12 & 1
                );
            }
            0x0055 => self.usual.0 = format!(" baseColWidth=\"{}\"", data.u16()?),
            0x0099 => {
                let width = f64::from(data.u16()?) / 256.;
                self.usual.0 = format!(" defaultColWidth=\"{width}\"");
            }
            0x0225 => {
                data.u16()?;
                let height = f64::from(data.u16()?) / 20.;
                self.usual.1 = format!(" defaultRowHeight=\"{height}\"");
            }
            0x0081 => {
                let about = data.u16()?;
                self.outline = format!(
                    "<sheetPr><outlinePr summaryBelow=\"{}\" summaryRight=\"{}\"/></sheetPr>",
                    about >> 6 & 1,
                    about >> 7 & 1
                );
            }
            0x023E => {
                let about = data.u16()?;
                self.shows_lines = about & 0x02 != 0;
                self.is_frozen = about & 0x08 != 0;
            }
            0x0041 => self.pane = Some((data.u16()?, data.u16()?)),
            0x00E5 => {
                for _ in 0..data.u16()? {
                    _ = write!(self.merges, "<mergeCell ref=\"{}\"/>", range(data)?);
                }
            }
            0x01B8 => self.link(data)?,
            // A box, with its number in the first of its parts.
            0x005D => {
                data.take(6)?;
                self.last_box = data.u16()?;
            }
            0x01B6 => {
                let about = data.rest();
                let length = u16::from_le_bytes(about.get(10..12)?.try_into().ok()?);
                let is_wide = data.u8()? & 1 == 1;
                let text = data.letters(length.into(), is_wide)?;
                self.boxes.insert(self.last_box, text);
            }
            0x001C => {
                let place = (data.u16()?, data.u16()?);
                data.u16()?;
                let number = data.u16()?;
                self.notes.push((place, number, data.text()?));
            }
            0x01BE => self.choice(data, &book.words)?,
            0x01B0 => {
                data.u16()?;
                let number = data.u16()? >> 1;
                data.take(8)?;
                let (area, first) = ranges(data)?;
                self.group = Some((area, first, number));
            }
            // More about one of them.
            0x087B => {
                data.take(12)?;
                if data.u32()? != 0 {
                    return None;
                }
                let group = (data.u16()?, data.u16()?);
                data.take(4)?;
                let stops = data.u8()? & 2 != 0;
                let mut all = self.conditions.iter_mut();
                let condition = all.find(|condition| condition.group == group)?;
                condition.stops = stops;
                if data.u8()? != 0 {
                    let length = data.u32()? as usize;
                    let look = data.take(length)?;
                    book.looks
                        .mean_conditional(condition.look, &mut Data::of(&look))?;
                }
            }
            0x01B1 => self.condition(data, book)?,
            _ => {}
        }
        Some(())
    }

    fn link(&mut self, data: &mut Data) -> Option<()> {
        let area = range(data)?;
        data.take(20)?;
        let about = data.u32()?;
        let text = |data: &mut Data| {
            let length = data.u32()?.try_into().ok()?;
            let text = data.letters(length, true)?;
            Some(text.trim_end_matches('\0').to_owned())
        };
        // What it shows, and the frame of a page.
        for is_there in [0x10, 0x80] {
            if about & is_there != 0 {
                text(data)?;
            }
        }
        let target = match about & 0x101 {
            0x101 => Some(text(data)?),
            0x001 => {
                let kind = data.take(16)?;
                match kind[0] {
                    0xE0 => {
                        let length = data.u32()? as usize;
                        let mut address = Data::of(data.rest().get(..length)?);
                        // There can be more after it, which is of no use here.
                        let units = std::iter::from_fn(|| address.u16().filter(|unit| *unit != 0));
                        Some(String::from_utf16_lossy(&units.collect::<Vec<_>>()))
                    }
                    // A file, where a place in the workbook cannot follow.
                    _ => {
                        let up = data.u16()?;
                        let length = data.u32()? as usize;
                        let path = data.take(length)?;
                        let (path, _, _) = encoding_rs::WINDOWS_1252.decode(&path);
                        let path = path.trim_end_matches('\0').replace('\\', "/");
                        let target = "../".repeat(up.into()) + &path;
                        let number = self.target(target);
                        _ = write!(
                            self.links,
                            "<hyperlink ref=\"{area}\" r:id=\"rId{number}\"/>"
                        );
                        return Some(());
                    }
                }
            }
            _ => None,
        };
        let place = if about & 0x08 != 0 { text(data) } else { None };
        let place = place.map(|place| format!(" location=\"{}\"", xml(&place)));
        let number = target.map(|target| format!(" r:id=\"rId{}\"", self.target(target)));
        _ = write!(
            self.links,
            "<hyperlink ref=\"{area}\"{}{}/>",
            number.unwrap_or_default(),
            place.unwrap_or_default()
        );
        Some(())
    }

    fn target(&mut self, target: String) -> usize {
        self.targets.push(target);
        self.targets.len()
    }

    fn choice(&mut self, data: &mut Data, words: &Words) -> Option<()> {
        let about = data.u32()?;
        for _ in 0..4 {
            data.text()?;
        }
        let mut steps = [Vec::new(), Vec::new()];
        for steps in &mut steps {
            let length = data.u16()?.into();
            data.u16()?;
            *steps = data.take(length)?;
        }
        let (area, first) = ranges(data)?;
        let kinds = [
            "none",
            "whole",
            "decimal",
            "list",
            "date",
            "time",
            "textLength",
            "custom",
        ];
        let kind = kinds[(about & 7) as usize];
        let operators = [
            "between",
            "notBetween",
            "equal",
            "notEqual",
            "greaterThan",
            "lessThan",
            "greaterThanOrEqual",
            "lessThanOrEqual",
        ];
        let operator = operators.get((about >> 20 & 0xF) as usize)?;
        let mut text = String::new();
        for (steps, name) in steps.iter().zip(["formula1", "formula2"]) {
            if steps.is_empty() {
                continue;
            }
            let formula = words.formula(steps, &mut Data::default(), first)?;
            // The items of a list have nothing between them that can be seen.
            let formula = formula.replace('\0', ",");
            _ = write!(text, "<{name}>{}</{name}>", xml(&formula));
        }
        _ = write!(
            self.choices,
            "<dataValidation type=\"{kind}\" operator=\"{operator}\" allowBlank=\"{}\" \
             sqref=\"{area}\">{text}</dataValidation>",
            about >> 8 & 1
        );
        Some(())
    }

    fn condition(&mut self, data: &mut Data, book: &mut Book) -> Option<()> {
        let (area, first, number) = self.group.clone()?;
        let (kind, operator) = (data.u8()?, data.u8()?);
        let lengths = [data.u16()?, data.u16()?];
        let look = book.looks.add_conditional(data)?;
        let operators = [
            "between",
            "notBetween",
            "equal",
            "notEqual",
            "greaterThan",
            "lessThan",
            "greaterThanOrEqual",
            "lessThanOrEqual",
        ];
        let kind = match kind {
            1 => {
                let operator = operators.get(usize::from(operator).checked_sub(1)?)?;
                format!("type=\"cellIs\" operator=\"{operator}\"")
            }
            _ => "type=\"expression\"".into(),
        };
        let mut text = String::new();
        for length in lengths.into_iter().filter(|length| *length > 0) {
            let steps = data.take(length.into())?;
            let formula = book.words.formula(&steps, &mut Data::default(), first)?;
            _ = write!(text, "<formula>{}</formula>", xml(&formula));
        }
        let before = self.conditions.iter();
        let before = before.filter(|condition| condition.group.0 == number);
        self.conditions.push(Condition {
            group: (number, before.count() as u16),
            area,
            about: format!("{kind}>{text}"),
            look,
            stops: true,
        });
        Some(())
    }

    fn write(self, words: &Words) -> Sheet {
        let mut text = self.outline.clone();
        _ = write!(
            text,
            "<sheetViews><sheetView workbookViewId=\"0\" showGridLines=\"{}\">",
            u8::from(self.shows_lines)
        );
        if let Some((columns, rows)) = self.pane.filter(|_| self.is_frozen) {
            _ = write!(
                text,
                "<pane xSplit=\"{columns}\" ySplit=\"{rows}\" topLeftCell=\"{}\" state=\"frozen\"/>",
                cell_of((rows, columns))
            );
        }
        text += "</sheetView></sheetViews>";
        let (width, height) = &self.usual;
        _ = write!(text, "<sheetFormatPr{width}{height}/>");
        if !self.columns.is_empty() {
            _ = write!(text, "<cols>{}</cols>", self.columns);
        }
        text += "<sheetData>";
        let mut rows = self.rows.clone();
        for (row, _) in self.cells.keys() {
            rows.entry(*row).or_default();
        }
        for (row, about) in &rows {
            _ = write!(text, "<row r=\"{}\"{about}>", u32::from(*row) + 1);
            for (place, cell) in self.cells.range((*row, 0)..=(*row, u16::MAX)) {
                self.write_cell(*place, cell, words, &mut text);
            }
            text += "</row>";
        }
        text += "</sheetData>";
        let conditions = self.conditions.iter().zip(1..);
        let conditions: String = conditions
            .map(|(condition, priority)| {
                format!(
                    "<conditionalFormatting sqref=\"{}\"><cfRule dxfId=\"{}\" stopIfTrue=\"{}\" \
                     priority=\"{priority}\" {}</cfRule></conditionalFormatting>",
                    condition.area,
                    condition.look,
                    u8::from(condition.stops),
                    condition.about
                )
            })
            .collect();
        for (all, name) in [
            (&self.merges, "mergeCells"),
            (&conditions, ""),
            (&self.choices, "dataValidations"),
            (&self.links, "hyperlinks"),
        ] {
            match name {
                _ if all.is_empty() => {}
                "" => text += all,
                _ => _ = write!(text, "<{name}>{all}</{name}>"),
            }
        }
        let notes = self
            .notes
            .into_iter()
            .filter_map(|(place, number, author)| {
                Some((cell_of(place), author, self.boxes.get(&number)?.clone()))
            });
        Sheet {
            text,
            comments: notes.collect(),
            targets: self.targets,
        }
    }

    fn write_cell(&self, place: Place, cell: &Cell, words: &Words, text: &mut String) {
        let (kind, value) = match &cell.value {
            Value::Nothing => ("", String::new()),
            Value::Number(number) => ("", number.to_string()),
            Value::Shared(number) => (" t=\"s\"", number.to_string()),
            Value::Text(text) => (" t=\"str\"", xml(text).into_owned()),
            Value::Boolean(value) => (" t=\"b\"", u8::from(*value).to_string()),
            Value::Error(error) => (" t=\"e\"", (*error).to_owned()),
        };
        let name = cell_of(place);
        _ = write!(text, "<c r=\"{name}\" s=\"{}\"{kind}>", cell.look);
        let formula = |steps: &[u8], extra: &[u8]| {
            let formula = words.formula(steps, &mut Data::of(extra), place)?;
            Some(xml(&formula).into_owned())
        };
        let written = match &cell.formula {
            Some(Formula::Own(steps, extra)) => {
                formula(steps, extra).map(|formula| format!("<f>{formula}</f>"))
            }
            Some(Formula::Same(there)) => self
                .shared
                .get(there)
                .and_then(|(steps, extra)| formula(steps, extra))
                .map(|formula| format!("<f>{formula}</f>")),
            Some(Formula::Array(area, steps, extra)) => formula(steps, extra)
                .map(|formula| format!("<f t=\"array\" ref=\"{area}\">{formula}</f>")),
            Some(Formula::Table(about)) => Some(format!("<f {about}/>")),
            None => None,
        };
        *text += &written.unwrap_or_default();
        if !value.is_empty() {
            _ = write!(text, "<v>{value}</v>");
        }
        *text += "</c>";
    }
}

fn cell_of((row, column): Place) -> String {
    cell_name(u32::from(row) + 1, u32::from(column) + 1)
}
