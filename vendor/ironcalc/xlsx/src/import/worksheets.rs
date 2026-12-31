#![allow(clippy::unwrap_used)]

use ironcalc_base::expressions::parser::{
    new_parser_english, static_analysis::add_implicit_intersection, Parser,
};
use std::{
    collections::HashMap,
    io::{BufReader, Cursor, Read},
    num::ParseIntError,
};

use super::xml::XmlNode;
use ironcalc_base::{
    expressions::{
        parser::{stringify::to_stored_formula, DefinedNameS},
        token::{get_error_by_english_name, Error},
        types::CellReferenceRC,
        utils::{column_to_number, is_valid_column_number, is_valid_row, parse_reference_a1},
    },
    types::{
        ArrayKind, Cell, Col, Color, Comment, DefinedName, Dxf, FormulaValue, Link, MergedCell,
        Outline, SheetState, SpillValue, StoredFormula, Table, Theme, Worksheet,
    },
    SensitivityTable, SparklineKind,
};
use thiserror::Error;

use crate::{error::XlsxError, util::at_once};

use super::{
    auto_filter::load_auto_filter,
    conditional_formatting::load_conditional_formatting,
    external::{calls_unknown_function, ExternalBooks},
    shared_strings::{
        decode_xlsx_escapes, AddedStrings, SharedStringTable, SheetStrings, WordLooks,
    },
    sheet_data::{read_sheet_data, SheetDataXml},
    tables::load_table,
    util::{get_attribute, get_bool_false, get_color, resolve_target},
    value_metadata::ValueMetadata,
};

pub(crate) struct Sheet {
    pub(crate) name: String,
    pub(crate) sheet_id: u32,
    pub(crate) id: String,
    pub(crate) state: SheetState,
}

pub(crate) struct WorkbookXML {
    pub(crate) worksheets: Vec<Sheet>,
    pub(crate) defined_names: Vec<DefinedName>,
    /// `workbookPr/@date1904`: the file uses the 1904 date system
    pub(crate) date1904: bool,
    /// `calcPr/@fullCalcOnLoad`: recalculate the workbook when it is opened
    pub(crate) full_calc_on_load: bool,
    /// `calcPr/@iterate`: loops of formulas are repeated instead of an error
    pub(crate) repeats_loops: bool,
    /// The relationships of the linked files, in the order of their numbers
    pub(crate) external_books: Vec<String>,
}

pub(crate) struct Relationship {
    pub(crate) target: String,
    pub(crate) rel_type: String,
}

impl WorkbookXML {
    fn get_defined_names_with_scope(&self) -> Vec<DefinedNameS> {
        let sheet_id_index: Vec<u32> = self.worksheets.iter().map(|s| s.sheet_id).collect();

        let defined_names = self
            .defined_names
            .iter()
            .map(|dn| {
                let index = dn
                    .sheet_id
                    .and_then(|sheet_id| {
                        // returns an Option<usize>
                        sheet_id_index.iter().position(|&x| x == sheet_id)
                    })
                    // convert Option<usize> to Option<u32>
                    .map(|pos| pos as u32);
                (dn.name.clone(), index, dn.formula.clone())
            })
            .collect::<Vec<_>>();
        defined_names
    }
}

/// The row and the column of a reference in its plain form, `B12`: up to three
/// capital letters and then a number. `None` for anything else, which is not
/// to say that it is wrong.
fn parse_plain_cell_reference(cell: &str) -> Option<(i32, i32)> {
    let bytes = cell.as_bytes();
    let letters = bytes.iter().take_while(|b| b.is_ascii_uppercase()).count();
    let digits = &bytes[letters..];
    if !(1..=3).contains(&letters)
        || !(1..=7).contains(&digits.len())
        || digits[0] == b'0'
        || !digits.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let column = bytes[..letters]
        .iter()
        .fold(0, |column, b| column * 26 + (b - b'A' + 1) as i32);
    let row = digits.iter().fold(0, |row, b| row * 10 + (b - b'0') as i32);
    (is_valid_column_number(column) && is_valid_row(row)).then_some((row, column))
}

pub(super) fn parse_cell_reference(cell: &str) -> Result<(i32, i32), String> {
    // Every cell of a sheet says where it is, nearly always in the plain form.
    // That one is read without the strings the general reader builds on the
    // way, which with millions of cells were a good part of the import.
    if let Some(position) = parse_plain_cell_reference(cell) {
        return Ok(position);
    }
    if let Some(r) = parse_reference_a1(cell) {
        Ok((r.row, r.column))
    } else {
        Err(format!("Invalid cell reference: '{cell}'"))
    }
}

pub(super) fn parse_range(range: &str) -> Result<(i32, i32, i32, i32), String> {
    let parts: Vec<&str> = range.split(':').collect();
    if parts.len() == 1 {
        if let Some(r) = parse_reference_a1(parts[0]) {
            Ok((r.row, r.column, r.row, r.column))
        } else {
            Err(format!("Invalid range: '{range}'"))
        }
    } else if parts.len() == 2 {
        match (parse_reference_a1(parts[0]), parse_reference_a1(parts[1])) {
            (Some(left), Some(right)) => Ok((left.row, left.column, right.row, right.column)),
            _ => Err(format!("Invalid range: '{range}'")),
        }
    } else {
        Err(format!("Invalid range: '{range}'"))
    }
}

#[cfg(test)]
mod test {
    use super::{parse_plain_cell_reference, parse_reference_a1};
    use crate::import::worksheets::parse_range;

    #[test]
    fn plain_cell_references_are_read_like_any_other() {
        let references = [
            "A1",
            "B12",
            "Z9",
            "AA10",
            "ACN50257",
            "XFD1048576",
            "XFD1",
            "A1048576",
            // not in the sheet
            "XFE1",
            "A1048577",
            "ZZZ1",
            "A9999999",
            "A0",
            // not plain, or not a reference
            "A01",
            "$A$1",
            "$A1",
            "A$1",
            "a1",
            "AAAA1",
            "A",
            "1",
            "",
            "A1B",
            "A-1",
            "A1:B2",
            "Ä1",
        ];
        for reference in references {
            let general = parse_reference_a1(reference).map(|r| (r.row, r.column));
            // What the plain reader reads is what the general one reads
            if let Some(position) = parse_plain_cell_reference(reference) {
                assert_eq!(Some(position), general, "{reference}");
            }
        }
        assert_eq!(parse_plain_cell_reference("B12"), Some((12, 2)));
        assert_eq!(
            parse_plain_cell_reference("XFD1048576"),
            Some((1_048_576, 16_384))
        );
        assert_eq!(parse_plain_cell_reference("XFE1"), None);
        assert_eq!(parse_plain_cell_reference("$A$1"), None);
    }

    #[test]
    fn test_parse_range() {
        assert!(parse_range("3Aw").is_err());
        assert_eq!(parse_range("A1"), Ok((1, 1, 1, 1)));
        assert_eq!(parse_range("B5:C6"), Ok((5, 2, 6, 3)));
        assert!(parse_range("A1:A2:A3").is_err());
        assert!(parse_range("A1:34").is_err());
        assert!(parse_range("A").is_err());
        assert!(parse_range("12").is_err());
    }
}

fn load_dimension(ws: &XmlNode) -> String {
    // <dimension ref="A1:O18"/>
    let application_nodes = ws
        .children()
        .filter(|n| n.has_tag_name("dimension"))
        .collect::<Vec<&XmlNode>>();
    if application_nodes.len() == 1 {
        application_nodes[0]
            .attribute("ref")
            .unwrap_or("A1")
            .to_string()
    } else {
        "A1".to_string()
    }
}

fn load_columns(ws: &XmlNode, default_width: f64) -> Result<Vec<Col>, XlsxError> {
    // cols
    // <cols>
    //     <col min="5" max="5" width="38.26953125" customWidth="1"/>
    //     <col min="6" max="6" width="9.1796875" style="1"/>
    //     <col min="8" max="8" width="4" customWidth="1"/>
    // </cols>
    // NB: `width` is optional (ECMA-376 Part 1, 18.3.1.13): tools that only
    // set a style or hide columns omit it, in which case Excel applies the
    // sheet default width instead of rejecting the file (#1509).
    let mut cols = Vec::new();
    let columns = ws
        .children()
        .filter(|n| n.has_tag_name("cols"))
        .collect::<Vec<&XmlNode>>();
    if columns.len() == 1 {
        for col in columns[0].children() {
            let min = get_attribute(col, "min")?;
            let min = min.parse::<i32>()?;
            let max = get_attribute(col, "max")?;
            let max = max.parse::<i32>()?;
            let width = match col.attribute("width") {
                Some(width) => width.parse::<f64>()?,
                None => default_width,
            };
            let custom_width = get_bool_false(col, "customWidth");
            let hidden = get_bool_false(col, "hidden");
            let level = col
                .attribute("outlineLevel")
                .and_then(|level| level.parse().ok())
                .unwrap_or(0);
            let style = col
                .attribute("style")
                .map(|s| s.parse::<i32>().unwrap_or(0));
            cols.push(Col {
                min,
                max,
                width,
                custom_width,
                style,
                hidden,
                outline: Outline {
                    level,
                    folded: hidden && level > 0,
                },
            })
        }
    }
    Ok(cols)
}

/// Sheet default column width in Excel character units, from
/// `<sheetFormatPr defaultColWidth="..."/>` (ECMA-376 Part 1, 18.3.1.81).
/// Falls back to Excel's own default of 8.43 when the element or the
/// attribute is absent or unparseable.
fn get_default_column_width(ws: &XmlNode) -> f64 {
    const EXCEL_DEFAULT_COLUMN_WIDTH: f64 = 8.43;
    let format = ws
        .children()
        .filter(|n| n.has_tag_name("sheetFormatPr"))
        .collect::<Vec<&XmlNode>>();
    if format.len() != 1 {
        return EXCEL_DEFAULT_COLUMN_WIDTH;
    }
    format[0]
        .attribute("defaultColWidth")
        .and_then(|w| w.parse::<f64>().ok())
        .unwrap_or(EXCEL_DEFAULT_COLUMN_WIDTH)
}

fn load_merge_cells(ws: &XmlNode) -> Result<Vec<MergedCell>, XlsxError> {
    // 18.3.1.55 Merge Cells
    // <mergeCells count="1">
    //    <mergeCell ref="K7:L10"/>
    // </mergeCells>
    // Malformed, single-cell and overlapping entries are skipped: the engine
    // invariants are that merged ranges span more than one cell and never
    // intersect each other.
    let mut merged_cells: Vec<MergedCell> = Vec::new();
    let merge_cells_nodes = ws
        .children()
        .filter(|n| n.has_tag_name("mergeCells"))
        .collect::<Vec<&XmlNode>>();
    if merge_cells_nodes.len() == 1 {
        for merge_cell in merge_cells_nodes[0]
            .children()
            .filter(|n| n.has_tag_name("mergeCell"))
        {
            let reference = get_attribute(merge_cell, "ref")?;
            let Ok((row, column, last_row, last_column)) = parse_range(reference) else {
                continue;
            };
            let width = last_column - column + 1;
            let height = last_row - row + 1;
            if width < 1 || height < 1 || (width == 1 && height == 1) {
                continue;
            }
            if merged_cells
                .iter()
                .any(|m| m.intersects(row, column, width, height))
            {
                continue;
            }
            merged_cells.push(MergedCell {
                row,
                column,
                width,
                height,
            });
        }
    }
    Ok(merged_cells)
}

fn load_sheet_color(ws: &XmlNode, theme: &Theme) -> Result<Color, XlsxError> {
    // <sheetPr>
    //     <tabColor theme="5" tint="-0.249977111117893"/>
    // </sheetPr>
    let mut color = Color::None;
    let sheet_pr = ws
        .children()
        .filter(|n| n.has_tag_name("sheetPr"))
        .collect::<Vec<&XmlNode>>();
    if sheet_pr.len() == 1 {
        let tabs = sheet_pr[0]
            .children()
            .filter(|n| n.has_tag_name("tabColor"))
            .collect::<Vec<&XmlNode>>();
        if tabs.len() == 1 {
            color = get_color(tabs[0], theme)?;
        }
    }
    Ok(color)
}

fn load_comments<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
    path: &str,
) -> Result<Vec<Comment>, XlsxError> {
    let mut comments = Vec::new();
    let file = archive.by_name(path)?;
    let doc = XmlNode::parse(BufReader::new(file))?;
    let ws = &doc;
    let authors: Vec<&str> = ws
        .descendants()
        .filter(|n| n.has_tag_name("author"))
        .map(|n| n.text().unwrap_or(""))
        .collect();
    let comment_list = ws
        .children()
        .filter(|n| n.has_tag_name("commentList"))
        .collect::<Vec<&XmlNode>>();
    if comment_list.len() == 1 {
        for comment in comment_list[0].children() {
            let text = comment
                .descendants()
                .filter(|n| n.has_tag_name("t"))
                // An empty `<t/>` has no text: it contributes nothing
                .filter_map(|n| n.text())
                .collect::<String>();
            let cell_ref = get_attribute(comment, "ref")?.to_string();
            let author = comment.attribute("authorId");
            let author = author.and_then(|id| authors.get(id.parse::<usize>().ok()?));
            let author_name = author.map_or(String::new(), |name| name.to_string());
            comments.push(Comment {
                text,
                author_name,
                author_id: None,
                cell_ref,
            });
        }
    }

    Ok(comments)
}

#[derive(Error, Debug, PartialEq)]
enum ParseReferenceError {
    #[error("RowError: {0}")]
    RowError(ParseIntError),
    #[error("ColumnError: {0}")]
    ColumnError(String),
}

// This parses Sheet1!AS23 into sheet, column and row
// FIXME: This is buggy. Does not check that is a valid sheet name
// There is a similar named function in ironcalc_base. We probably should fix both at the same time.
// NB: Maybe use regexes for this?
fn parse_reference(s: &str) -> Result<CellReferenceRC, ParseReferenceError> {
    let mut sheet_name = "".to_string();
    let mut column = "".to_string();
    let mut row = "".to_string();
    let mut state = "sheet"; // "sheet", "col", "row"
    for ch in s.chars() {
        match state {
            "sheet" => {
                if ch == '!' {
                    state = "col"
                } else {
                    sheet_name.push(ch);
                }
            }
            "col" => {
                if ch.is_ascii_alphabetic() {
                    column.push(ch);
                } else {
                    state = "row";
                    row.push(ch);
                }
            }
            _ => {
                row.push(ch);
            }
        }
    }
    Ok(CellReferenceRC {
        sheet: sheet_name,
        row: row.parse::<i32>().map_err(ParseReferenceError::RowError)?,
        column: column_to_number(&column).map_err(ParseReferenceError::ColumnError)?,
    })
}

/// The number in the `<v>` of a cell. One that cannot be read is 0, and so is
/// one that is not finite ("NaN", "inf", "1e400"): no cell holds such a number.
fn parse_cell_number(cell_value: Option<&str>) -> f64 {
    cell_value
        .unwrap_or("0")
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .unwrap_or(0.0)
}

/// `None` if it calls a function that is not known.
pub(super) fn from_a1_to_rc(
    formula: String,
    parser: &mut Parser,
    context: String,
    is_array_formula: bool,
    names: &[String],
) -> Result<Option<StoredFormula>, XlsxError> {
    let cell_reference =
        parse_reference(&context).map_err(|error| XlsxError::Xml(error.to_string()))?;
    let mut t = parser.parse(&formula, &cell_reference);
    if calls_unknown_function(&t, names) {
        return Ok(None);
    }
    if !is_array_formula {
        add_implicit_intersection(&mut t, true);
    }

    // The formulas of an xlsx file are in English
    Ok(Some(to_stored_formula(&t, "en", "en")))
}

/// The index of a formula among the shared formulas of the sheet being read,
/// adding it to them if it is new. `lookup` maps each formula to its index, so
/// that a sheet with many different formulas is not searched from the start
/// for every one of them; placeholders are not in it.
pub(super) fn find_or_add_formula(
    formula: StoredFormula,
    shared_formulas: &mut Vec<StoredFormula>,
    lookup: &mut HashMap<StoredFormula, i32>,
) -> i32 {
    if let Some(index) = lookup.get(&formula) {
        return *index;
    }
    let index = shared_formulas.len() as i32;
    lookup.insert(formula.clone(), index);
    shared_formulas.push(formula);
    index
}

pub(super) enum CellArrayKind {
    None,
    DynamicArray(i32, i32),
    ArrayFormula(i32, i32),
}

// FIXME
#[allow(clippy::too_many_arguments)]
pub(super) fn get_cell_from_excel(
    cell_value: Option<&str>,
    metadata_error: Option<&str>,
    cell_type: &str,
    cell_style: i32,
    formula_index: i32,
    sheet_name: &str,
    cell_ref: &str,
    shared_strings: &mut SheetStrings,
    rich_text_inline: Option<String>,
    anchor_cell: Option<(i32, i32)>,
    array_kind: CellArrayKind,
) -> Cell {
    // Possible cell types:
    // 18.18.11 ST_CellType (Cell Type)
    //   b (Boolean)
    //   d (Date)
    //   e (Error)
    //   inlineStr (Inline String)
    //   n (Number)
    //   s (Shared String)
    //   str (String)

    if formula_index == -1 {
        match cell_type {
            "b" => {
                if let Some(anchor) = anchor_cell {
                    Cell::SpillCell {
                        v: SpillValue::Boolean(cell_value == Some("1")),
                        s: cell_style,
                        a: anchor,
                    }
                } else {
                    Cell::BooleanCell {
                        v: cell_value == Some("1"),
                        s: cell_style,
                    }
                }
            }
            // `<c t="n"/>`, as some programs write a cell that has only a style.
            "n" if anchor_cell.is_none() && cell_value.is_none_or(str::is_empty) => {
                Cell::EmptyCell { s: cell_style }
            }
            "n" => {
                if let Some(anchor) = anchor_cell {
                    Cell::SpillCell {
                        v: SpillValue::Number(parse_cell_number(cell_value)),
                        s: cell_style,
                        a: anchor,
                    }
                } else {
                    Cell::NumberCell {
                        v: parse_cell_number(cell_value),
                        s: cell_style,
                    }
                }
            }
            "e" => {
                // For compatibility Excel writes errors like #SPILL! and #CALC! as #VALUE!,
                // with the actual error in the value metadata (see `value_metadata.rs`).
                // Older engines would just import #VALUE!
                let mut error_name = cell_value.unwrap_or("#ERROR!");
                if error_name == "#VALUE!" {
                    if let Some(name) = metadata_error {
                        error_name = name;
                    }
                }
                if let Some(anchor) = anchor_cell {
                    Cell::SpillCell {
                        v: SpillValue::Error(
                            get_error_by_english_name(error_name).unwrap_or(Error::ERROR),
                        ),
                        s: cell_style,
                        a: anchor,
                    }
                } else {
                    Cell::ErrorCell {
                        ei: get_error_by_english_name(error_name).unwrap_or(Error::ERROR),
                        s: cell_style,
                    }
                }
            }
            "s" => Cell::SharedString {
                si: cell_value.unwrap_or("0").parse::<i32>().unwrap_or(0),
                s: cell_style,
            },
            "str" => {
                let s = decode_xlsx_escapes(cell_value.unwrap_or(""));
                let si = shared_strings.index_of(&s);

                if let Some(anchor) = anchor_cell {
                    Cell::SpillCell {
                        v: SpillValue::Text(s),
                        s: cell_style,
                        a: anchor,
                    }
                } else {
                    Cell::SharedString { si, s: cell_style }
                }
            }
            "d" => {
                // Not implemented
                println!("Invalid type (d) in {sheet_name}!{cell_ref}");
                Cell::ErrorCell {
                    ei: Error::NIMPL,
                    s: cell_style,
                }
            }
            "inlineStr" => {
                let s = rich_text_inline.unwrap_or_default();
                let si = shared_strings.index_of(&s);

                Cell::SharedString { si, s: cell_style }
            }
            "empty" => Cell::EmptyCell { s: cell_style },
            _ => {
                // error
                Cell::ErrorCell {
                    ei: Error::ERROR,
                    s: cell_style,
                }
            }
        }
    } else {
        let make_cell = |fv: FormulaValue| match array_kind {
            CellArrayKind::None => Cell::CellFormula {
                f: formula_index,
                s: cell_style,
                v: fv,
            },
            CellArrayKind::DynamicArray(width, height) => Cell::ArrayFormula {
                f: formula_index,
                s: cell_style,
                r: (width, height),
                kind: ArrayKind::Dynamic,
                v: fv,
            },
            CellArrayKind::ArrayFormula(width, height) => Cell::ArrayFormula {
                f: formula_index,
                s: cell_style,
                r: (width, height),
                kind: ArrayKind::Cse,
                v: fv,
            },
        };
        match cell_type {
            "b" => make_cell(FormulaValue::Boolean(cell_value == Some("1"))),
            // Programs that write files without calculating leave no result.
            "n" if cell_value.is_none_or(str::is_empty) => make_cell(FormulaValue::Unevaluated),
            "n" => make_cell(FormulaValue::Number(parse_cell_number(cell_value))),
            "e" => {
                // For compatibility Excel writes errors like #SPILL! and #CALC! as #VALUE!,
                // with the actual error in the value metadata (see `value_metadata.rs`).
                // Older engines would just import #VALUE!
                let mut error_name = cell_value.unwrap_or("#ERROR!");
                if error_name == "#VALUE!" {
                    if let Some(name) = metadata_error {
                        error_name = name;
                    }
                }
                make_cell(FormulaValue::new_error(
                    get_error_by_english_name(error_name).unwrap_or(Error::ERROR),
                    format!("{sheet_name}!{cell_ref}"),
                    cell_value.unwrap_or("#ERROR!").to_string(),
                ))
            }
            "s" => {
                // Not implemented
                println!("Invalid type (s) in {sheet_name}!{cell_ref}");
                make_cell(FormulaValue::new_error(
                    Error::NIMPL,
                    format!("{sheet_name}!{cell_ref}"),
                    Error::NIMPL.to_string(),
                ))
            }
            "str" => {
                // In Excel and in IronCalc all strings in cells result of a formula are *not* shared strings.
                make_cell(FormulaValue::Text(decode_xlsx_escapes(
                    cell_value.unwrap_or(""),
                )))
            }
            "d" => {
                // Not implemented
                println!("Invalid type (d) in {sheet_name}!{cell_ref}");
                make_cell(FormulaValue::new_error(
                    Error::NIMPL,
                    format!("{sheet_name}!{cell_ref}"),
                    Error::NIMPL.to_string(),
                ))
            }
            "inlineStr" => {
                // NB: This is untested, I don't know of any engine that uses inline strings in formulas
                make_cell(FormulaValue::Text(
                    rich_text_inline.unwrap_or("".to_string()),
                ))
            }
            _ => {
                // error
                make_cell(FormulaValue::new_error(
                    Error::ERROR,
                    format!("{sheet_name}!{cell_ref}"),
                    Error::ERROR.to_string(),
                ))
            }
        }
    }
}

fn load_sheet_rels<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
    path: &str,
    tables: &mut HashMap<String, Table>,
    sheet_name: &str,
) -> Result<(Vec<Comment>, HashMap<String, String>), XlsxError> {
    // ...xl/worksheets/sheet6.xml -> xl/worksheets/_rels/sheet6.xml.rels
    let mut comments = Vec::new();
    // relationship id ("rId4") -> target of the hyperlink
    let mut hyperlinks = HashMap::new();
    let (folder, file_name) = path.rsplit_once('/').unwrap_or(("", path));
    let file = archive.by_name(&resolve_target(folder, &format!("_rels/{file_name}.rels")));
    if file.is_err() {
        return Ok((comments, hyperlinks));
    }
    let doc = XmlNode::parse(BufReader::new(file?))?;

    let rels = doc
        .children()
        .filter(|n| n.has_tag_name("Relationship"))
        .collect::<Vec<&XmlNode>>();
    for rel in rels {
        let t = get_attribute(rel, "Type")?.to_string();
        if t.ends_with("comments") {
            // Target="../comments1.xml" or, in openpyxl, "/xl/comments/comment1.xml"
            let path = resolve_target(folder, get_attribute(rel, "Target")?);
            comments = load_comments(archive, &path)?;
        } else if t.ends_with("hyperlink") {
            let id = get_attribute(rel, "Id")?.to_string();
            let target = get_attribute(rel, "Target")?.to_string();
            hyperlinks.insert(id, target);
        } else if t.ends_with("table") {
            let path = resolve_target(folder, get_attribute(rel, "Target")?);
            let table = load_table(archive, &path, sheet_name)?;
            tables.insert(table.name.clone(), table);
        }
    }
    Ok((comments, hyperlinks))
}

/// Maximum number of cells a single `<hyperlink>` range is expanded to
const MAX_HYPERLINK_RANGE_CELLS: i64 = 10_000;

/// Loads the `<hyperlinks>` element of a worksheet:
/// ```xml
/// <hyperlinks>
///   <hyperlink ref="B2" r:id="rId1"/>
///   <hyperlink ref="B4" r:id="rId3" tooltip="This is a tooltip"/>
///   <hyperlink ref="B10" location="Sheet1!A30" display="Jump to A30 (this sheet)"/>
/// </hyperlinks>
/// ```
/// External links have an `r:id` attribute pointing to a relationship in the sheet rels
/// (`hyperlink_rels`), internal links have a `location` attribute instead.
/// The `display` attribute is skipped: the displayed text is the content of the cell.
fn load_hyperlinks(
    ws: &XmlNode,
    hyperlink_rels: &HashMap<String, String>,
) -> Result<HashMap<(i32, i32), Link>, XlsxError> {
    let mut links = HashMap::new();
    let hyperlink_nodes = ws
        .children()
        .filter(|n| n.has_tag_name("hyperlinks"))
        .flat_map(|n| n.children().filter(|n| n.has_tag_name("hyperlink")))
        .collect::<Vec<&XmlNode>>();
    for node in hyperlink_nodes {
        let cell_ref = get_attribute(node, "ref")?;
        // Although it is normally a single cell, the ref can be a range like "B2:C3"
        let (row_start, column_start, row_end, column_end) =
            parse_range(cell_ref).map_err(XlsxError::Xml)?;
        let tooltip = node.attribute("tooltip").map(str::to_string);
        let rel_id = node.attribute_ns(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
            "id",
        );
        let link = match rel_id {
            Some(rel_id) => {
                let target = match hyperlink_rels.get(rel_id) {
                    Some(target) => target.clone(),
                    // dangling relationship id, skip the hyperlink
                    None => continue,
                };
                // An external link may also point to a location inside the target
                // document. We keep it as a fragment of the target.
                let target = match node.attribute("location") {
                    Some(location) => format!("{target}#{location}"),
                    None => target,
                };
                Link::External { target, tooltip }
            }
            None => {
                let location = match node.attribute("location") {
                    Some(location) if !location.is_empty() => location.to_string(),
                    // a hyperlink with neither r:id nor location is malformed, skip it
                    _ => continue,
                };
                Link::Internal { location, tooltip }
            }
        };
        // The range is expanded to one link per cell. A corrupt or malicious file
        // could use an enormous range (up to the whole sheet); in that case only
        // the top-left cell gets the link instead of exhausting memory.
        let cell_count = (row_end - row_start + 1) as i64 * (column_end - column_start + 1) as i64;
        if cell_count > MAX_HYPERLINK_RANGE_CELLS {
            links.insert((row_start, column_start), link);
            continue;
        }
        for row in row_start..=row_end {
            for column in column_start..=column_end {
                links.insert((row, column), link.clone());
            }
        }
    }
    Ok(links)
}

struct SheetView {
    frozen_columns: i32,
    frozen_rows: i32,
    show_grid_lines: bool,
}

impl Default for SheetView {
    fn default() -> Self {
        Self {
            frozen_rows: 0,
            frozen_columns: 0,
            show_grid_lines: true,
        }
    }
}

fn get_sheet_view(ws: &XmlNode) -> SheetView {
    // <sheetViews>
    //   <sheetView workbookViewId="0">
    //     <selection activeCell="E10" sqref="E10"/>
    //   </sheetView>
    // </sheetViews>
    // <sheetFormatPr defaultRowHeight="14.5" x14ac:dyDescent="0.35"/>

    // If we have frozen rows and columns:

    // <sheetView tabSelected="1" workbookViewId="0">
    //   <pane xSplit="3" ySplit="2" topLeftCell="D3" activePane="bottomRight" state="frozen"/>
    //   <selection pane="topRight" activeCell="D1" sqref="D1"/>
    //   <selection pane="bottomLeft" activeCell="A3" sqref="A3"/>
    //   <selection pane="bottomRight" activeCell="K16" sqref="K16"/>
    // </sheetView>

    // 18.18.52 ST_Pane (Pane Types)
    // bottomLeft, bottomRight, topLeft, topRight

    // NB: bottomLeft is used when only rows are frozen, etc
    // IronCalc ignores all those, as well as the selection and the selected
    // tab: a workbook always opens on its first sheet at A1.

    let mut frozen_rows = 0;
    let mut frozen_columns = 0;

    // In IronCalc there can only be one sheetView
    let sheet_views = ws
        .children()
        .filter(|n| n.has_tag_name("sheetViews"))
        .collect::<Vec<&XmlNode>>();

    // We are only expecting one `sheetViews` element. Otherwise return a default
    if sheet_views.len() != 1 {
        return SheetView::default();
    }

    let sheet_view = sheet_views[0]
        .children()
        .filter(|n| n.has_tag_name("sheetView"))
        .collect::<Vec<&XmlNode>>();

    // We are only expecting one `sheetView` element. Otherwise return a default
    if sheet_view.len() != 1 {
        return SheetView::default();
    }

    let sheet_view = sheet_view[0];
    let show_grid_lines = sheet_view.attribute("showGridLines").unwrap_or("1") == "1";

    let pane = sheet_view
        .children()
        .filter(|n| n.has_tag_name("pane"))
        .collect::<Vec<&XmlNode>>();

    // 18.18.53 ST_PaneState (Pane State)
    // frozen, frozenSplit, split
    if pane.len() == 1 {
        if let Some("frozen" | "frozenSplit") = pane[0].attribute("state") {
            // TODO: Should we assert that topLeft is consistent?
            // let top_left_cell = pane[0].attribute("topLeftCell").unwrap_or("A1").to_string();

            frozen_columns = get_split(pane[0], "xSplit");
            frozen_rows = get_split(pane[0], "ySplit");
        }
    }
    SheetView {
        frozen_rows,
        frozen_columns,
        show_grid_lines,
    }
}

/// The number of frozen columns (`xSplit`) or rows (`ySplit`) of a pane, 0 when
/// absent. ECMA-376 types both as `xsd:double` (18.3.1.66 pane), and Google
/// Sheets writes them that way: `ySplit="6.0"`.
fn get_split(pane: &XmlNode, name: &str) -> i32 {
    pane.attribute(name)
        .and_then(|value| value.parse::<f64>().ok())
        .map_or(0, |split| split.round() as i32)
}

pub(super) struct SheetSettings {
    pub id: u32,
    pub name: String,
    pub state: SheetState,
    pub comments: Vec<Comment>,
    /// hyperlink relationships in the sheet rels: relationship id -> target
    pub hyperlink_rels: HashMap<String, String>,
}

/// A sheet as it is read by itself, without what depends on those before it.
struct ReadSheet {
    /// Without its conditional formatting, which adds to the formats of the workbook.
    worksheet: Worksheet,
    extras: SheetExtras,
    /// All that is not cells.
    rest: XmlNode,
    strings: AddedStrings,
}

#[allow(clippy::too_many_arguments)]
fn load_sheet(
    archive: &mut zip::read::ZipArchive<Cursor<&[u8]>>,
    path: &str,
    settings: &SheetSettings,
    worksheets: &[String],
    tables: &HashMap<String, Table>,
    shared_strings: &SharedStringTable,
    value_metadata: &ValueMetadata,
    external: &ExternalBooks,
    defined_names: Vec<DefinedNameS>,
    theme: &Theme,
) -> Result<ReadSheet, XlsxError> {
    let sheet_name = &settings.name;
    let sheet_id = settings.id;
    let state = &settings.state;

    let file = archive.by_name(path)?;
    let mut strings = SheetStrings::new(shared_strings);
    // One parser for the whole sheet: building one clones the defined names
    // and tables, which is far too much to do once per formula cell.
    let names: Vec<_> = defined_names
        .iter()
        .map(|(name, _, _)| {
            let name = name.to_lowercase();
            name.strip_prefix("_xludf.").unwrap_or(&name).to_string()
        })
        .collect();
    let mut parser = new_parser_english(worksheets.to_owned(), defined_names, tables.clone());
    // The cells are streamed; what is left of the worksheet is small and is
    // read as a tree.
    let SheetDataXml {
        worksheet,
        mut sheet_data,
        rows,
        shared_formulas,
        sensitivity_tables,
        kept_values,
    } = read_sheet_data(
        BufReader::new(file),
        sheet_name,
        &mut parser,
        &mut strings,
        value_metadata,
        external,
        &names,
    )?;
    let ws = &worksheet;

    let dimension = load_dimension(ws);

    let sheet_view = get_sheet_view(ws);

    let default_column_width = get_default_column_width(ws);
    let cols = load_columns(ws, default_column_width)?;
    let color = load_sheet_color(ws, theme)?;

    let merged_cells = load_merge_cells(ws)?;

    // Covered cells of a merged range must not hold content (an engine
    // invariant); Excel leaves them empty but third-party producers sometimes
    // leave values behind, so we clear them here (keeping their styles).
    for merged_cell in &merged_cells {
        for row in merged_cell.row..=merged_cell.last_row() {
            for column in merged_cell.column..=merged_cell.last_column() {
                if row == merged_cell.row && column == merged_cell.column {
                    continue;
                }
                if let Some(cell) = sheet_data.cell_mut(row, column) {
                    *cell = Cell::EmptyCell {
                        s: cell.get_style(),
                    };
                }
            }
        }
    }

    let links = load_hyperlinks(ws, &settings.hyperlink_rels)?;

    let auto_filter = load_auto_filter(ws)?;
    let looks_of = |cell: &Cell| match cell {
        Cell::SharedString { si, .. } => shared_strings.looks.get(si).cloned(),
        _ => None,
    };
    let extras = SheetExtras {
        sensitivity_tables,
        choices: load_choices(ws),
        limits: load_limits(ws),
        kept_values,
        word_looks: match shared_strings.looks.is_empty() {
            true => HashMap::new(),
            false => sheet_data
                .cells()
                .filter_map(|(row, column, cell)| Some(((row, column), looks_of(&cell)?)))
                .collect(),
        },
        is_protected: ws
            .children()
            .find(|node| node.has_tag_name("sheetProtection"))
            .is_some_and(|node| matches!(node.attribute("sheet"), Some("1" | "true"))),
        sparklines: load_sparklines(ws, theme)?,
        paper: load_paper(ws),
    };

    let sheet = Worksheet {
        dimension,
        cols,
        rows,
        shared_formulas,
        sheet_data,
        name: sheet_name.clone(),
        sheet_id,
        state: state.clone(),
        color,
        merged_cells,
        comments: settings.comments.clone(),
        frozen_rows: sheet_view.frozen_rows,
        frozen_columns: sheet_view.frozen_columns,
        show_grid_lines: sheet_view.show_grid_lines,
        conditional_formatting: Vec::new(),
        links,
        auto_filter,
        filtered_rows: Default::default(),
    };
    Ok(ReadSheet {
        worksheet: sheet,
        extras,
        rest: worksheet,
        strings: strings.into_added(),
    })
}

/// What a sheet says that the engine has no place for.
#[derive(Clone, Debug, Default)]
pub struct SheetExtras {
    /// Its "data tables". They carry the index of the sheet.
    pub sensitivity_tables: Vec<SensitivityTable>,
    pub choices: Vec<Choices>,
    pub limits: Vec<Limit>,
    pub kept_values: Vec<KeptValue>,
    /// The cells with words that have a look of their own, by (row, column).
    pub word_looks: HashMap<(i32, i32), WordLooks>,
    pub is_protected: bool,
    pub sparklines: Vec<SparklineIn>,
    pub paper: Paper,
}

/// How a sheet goes on paper.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paper {
    /// How many pages its columns and its rows get smaller for. 0 is as many as they need.
    pub fit: Option<(u32, u32)>,
    pub is_landscape: Option<bool>,
    /// The rows and the columns that someone starts a page with.
    pub rows: Vec<u32>,
    pub columns: Vec<u32>,
    /// With the letters of the columns and the numbers of the rows.
    pub letters: bool,
}

fn load_paper(ws: &XmlNode) -> Paper {
    let is_yes = |value| matches!(value, Some("1" | "true"));
    let setup = ws.children().find(|n| n.has_tag_name("pageSetup"));
    let is_fitted = ws
        .descendants()
        .find(|n| n.has_tag_name("pageSetUpPr"))
        .is_some_and(|n| is_yes(n.attribute("fitToPage")));
    let pages = |name: &str| {
        let said = setup.as_ref().and_then(|setup| setup.attribute(name));
        said.and_then(|said| said.parse().ok()).unwrap_or(1)
    };
    // `id` is the last one of the page before.
    let starts = |name: &str| {
        let breaks = ws.children().find(|n| n.has_tag_name(name));
        let breaks = breaks.into_iter().flat_map(|n| n.children());
        let breaks = breaks.filter(|n| n.has_tag_name("brk") && is_yes(n.attribute("man")));
        let starts = breaks.filter_map(|n| n.attribute("id")?.parse::<u32>().ok());
        starts.map(|id| id + 1).filter(|id| *id > 1).collect()
    };
    Paper {
        fit: is_fitted.then(|| (pages("fitToWidth"), pages("fitToHeight"))),
        is_landscape: match setup.as_ref().and_then(|n| n.attribute("orientation")) {
            Some("landscape") => Some(true),
            Some("portrait") => Some(false),
            _ => None,
        },
        rows: starts("rowBreaks"),
        columns: starts("colBreaks"),
        letters: ws
            .children()
            .find(|n| n.has_tag_name("printOptions"))
            .is_some_and(|n| is_yes(n.attribute("headings"))),
    }
}

/// What can be typed in some cells, other than a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limit {
    /// `(row, column, last row, last column)`
    pub ranges: Vec<(i32, i32, i32, i32)>,
    /// `whole`, `decimal`, `date`, `time`, `textLength` or `custom`.
    pub kind: String,
    /// `between`, `notBetween`, `equal`, `greaterThan` and so on.
    pub operator: String,
    pub first: String,
    pub second: Option<String>,
    /// Whether the cells can be empty.
    pub allows_blank: bool,
}

/// A cell that keeps the value of the file in the place of its formula, which
/// cannot be calculated here: it reads another file, or calls a function of a
/// macro, a pivot table or an add-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptValue {
    pub row: i32,
    pub column: i32,
    pub formula: String,
}

/// Cells that take a value from a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices {
    /// `(row, column, last row, last column)`
    pub ranges: Vec<(i32, i32, i32, i32)>,
    /// As in the file: `"Base,Upside"` with its quotes, or a formula.
    pub list: String,
}

/// The text of an element, or of the one in it: newer files keep the range and
/// the formulas of a validation in elements of their own.
fn text_inside<'a>(node: &'a XmlNode, name: &str) -> Option<&'a str> {
    let child = node.children().find(|n| n.has_tag_name(name))?;
    child.descendants().find_map(XmlNode::text)
}

fn ranges_of(node: &XmlNode) -> Option<Vec<(i32, i32, i32, i32)>> {
    let ranges = node
        .attribute("sqref")
        .or_else(|| text_inside(node, "sqref"))?;
    let ranges = ranges.split_whitespace();
    Some(ranges.filter_map(|range| parse_range(range).ok()).collect())
}

/// A chart in a cell.
#[derive(Clone, Debug, PartialEq)]
pub struct SparklineIn {
    pub row: i32,
    pub column: i32,
    pub kind: SparklineKind,
    /// The cells that it shows, as Excel writes them.
    pub source: String,
    pub color: Color,
}

fn load_sparklines(ws: &XmlNode, theme: &Theme) -> Result<Vec<SparklineIn>, XlsxError> {
    let mut all = Vec::new();
    let groups = ws.descendants();
    for group in groups.filter(|n| n.has_tag_name("sparklineGroup")) {
        let kind = match group.attribute("type") {
            Some("column") => SparklineKind::Column,
            Some("stacked") => SparklineKind::WinLoss,
            _ => SparklineKind::Line,
        };
        let color = group.children().find(|n| n.has_tag_name("colorSeries"));
        let color = match color {
            Some(node) => get_color(&node, theme)?,
            None => Color::None,
        };
        for one in group.descendants().filter(|n| n.has_tag_name("sparkline")) {
            // One whose cells were deleted has no source.
            let source = text_inside(one, "f");
            let at = text_inside(one, "sqref").and_then(parse_reference_a1);
            if let Some((source, at)) = source.zip(at) {
                all.push(SparklineIn {
                    row: at.row,
                    column: at.column,
                    kind,
                    source: source.to_string(),
                    color: color.clone(),
                });
            }
        }
    }
    Ok(all)
}

fn load_choices(ws: &XmlNode) -> Vec<Choices> {
    ws.descendants()
        .filter(|n| n.has_tag_name("dataValidation") && n.attribute("type") == Some("list"))
        .filter_map(|n| {
            Some(Choices {
                ranges: ranges_of(n)?,
                list: text_inside(n, "formula1")?.to_string(),
            })
        })
        .collect()
}

fn load_limits(ws: &XmlNode) -> Vec<Limit> {
    ws.descendants()
        .filter(|n| n.has_tag_name("dataValidation"))
        .filter_map(|n| {
            // Without a type it only shows a message.
            let kind = n.attribute("type")?;
            if matches!(kind, "list" | "none") {
                return None;
            }
            Some(Limit {
                ranges: ranges_of(n)?,
                kind: kind.to_string(),
                operator: n.attribute("operator").unwrap_or("between").to_string(),
                first: text_inside(n, "formula1")?.to_string(),
                second: text_inside(n, "formula2").map(str::to_string),
                allows_blank: matches!(n.attribute("allowBlank"), Some("1" | "true")),
            })
        })
        .collect()
}

/// The relationship a `<sheet>` points at through its `r:id`. The standard says it
/// shall reference the worksheet part, so an empty or unknown id is an error.
fn sheet_relationship<'a>(
    rels: &'a HashMap<String, Relationship>,
    sheet_name: &str,
    rel_id: &str,
) -> Result<&'a Relationship, XlsxError> {
    rels.get(rel_id).ok_or_else(|| {
        XlsxError::Xml(format!(
            "Sheet \"{sheet_name}\" points at no relationship (r:id=\"{rel_id}\")"
        ))
    })
}

/// A sheet that is only a chart has no cells, but its place among the others and its drawing.
fn is_sheet(rel: &Relationship) -> bool {
    rel.rel_type.ends_with("worksheet") || rel.rel_type.ends_with("chartsheet")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn load_sheets(
    archive: &zip::read::ZipArchive<Cursor<&[u8]>>,
    rels: &HashMap<String, Relationship>,
    workbook: &WorkbookXML,
    tables: &mut HashMap<String, Table>,
    shared_strings: &mut SharedStringTable,
    value_metadata: &ValueMetadata,
    external: &ExternalBooks,
    theme: &Theme,
    dxfs: &mut Vec<Dxf>,
) -> Result<Vec<(Worksheet, SheetExtras)>, XlsxError> {
    // load comments, tables and hyperlink relationships
    let mut archive = archive.clone();
    let mut sheet_rels = HashMap::new();
    for sheet in &workbook.worksheets {
        let rel = sheet_relationship(rels, &sheet.name, &sheet.id)?;
        if is_sheet(rel) {
            let path = resolve_target("xl", &rel.target);
            sheet_rels.insert(
                &sheet.id,
                load_sheet_rels(&mut archive, &path, tables, &sheet.name)?,
            );
        }
    }

    // load all sheets
    let worksheets: &Vec<String> = &workbook.worksheets.iter().map(|s| s.name.clone()).collect();
    let defined_names = workbook.get_defined_names_with_scope();
    let mut wanted = Vec::new();
    for sheet in &workbook.worksheets {
        let rel = sheet_relationship(rels, &sheet.name, &sheet.id)?;
        if is_sheet(rel) {
            let (comments, hyperlink_rels) = sheet_rels
                .get(&sheet.id)
                .ok_or_else(|| XlsxError::Xml("Corrupt XML structure".to_string()))?;
            let settings = SheetSettings {
                name: sheet.name.clone(),
                id: sheet.sheet_id,
                state: sheet.state.clone(),
                comments: comments.to_vec(),
                hyperlink_rels: hyperlink_rels.clone(),
            };
            wanted.push((resolve_target("xl", &rel.target), settings));
        }
    }
    let read = at_once(&wanted, |(path, settings)| {
        load_sheet(
            &mut archive.clone(),
            path,
            settings,
            worksheets,
            tables,
            shared_strings,
            value_metadata,
            external,
            defined_names.clone(),
            theme,
        )
    });

    // What they add to the lists of the workbook goes there in their order.
    let mut sheets = Vec::new();
    for (index, sheet) in (0..).zip(read) {
        let ReadSheet {
            mut worksheet,
            mut extras,
            rest,
            strings,
        } = sheet?;
        shared_strings.take_in(strings, &mut worksheet.sheet_data);
        worksheet.conditional_formatting = load_conditional_formatting(&rest, theme, dxfs)?;
        for table in &mut extras.sensitivity_tables {
            table.sheet = index;
            for input in [&mut table.across, &mut table.down].into_iter().flatten() {
                input.0 = index;
            }
        }
        sheets.push((worksheet, extras));
    }
    Ok(sheets)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use ironcalc_base::types::Link;

    use crate::import::xml::XmlNode;

    use crate::import::worksheets::{
        get_default_column_width, get_sheet_view, load_columns, load_hyperlinks, parse_cell_number,
        parse_reference,
    };

    #[test]
    fn cell_numbers_are_finite() {
        assert_eq!(parse_cell_number(Some("12.5")), 12.5);
        assert_eq!(parse_cell_number(Some("-1e308")), -1e308);
        assert_eq!(parse_cell_number(None), 0.0);
        // What cannot be read is 0, and so is what is not a finite number
        for value in ["", "abc", "NaN", "nan", "inf", "-inf", "Infinity", "1e400"] {
            assert_eq!(parse_cell_number(Some(value)), 0.0, "{value}");
        }
    }

    #[test]
    fn parse_reference_works() {
        let cell_reference = parse_reference("📈 Overview!B2");
        assert!(cell_reference.is_ok());
        let cell_reference = cell_reference.unwrap();
        assert_eq!(cell_reference.sheet, "📈 Overview");
    }

    #[test]
    fn load_columns_missing_width_falls_back_to_sheet_default() {
        // A <col> without a width attribute is valid OOXML (#1509): Excel
        // applies the sheet default width instead of rejecting the file.
        let xml = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <sheetFormatPr baseColWidth="8" defaultColWidth="9.1640625" defaultRowHeight="12"/>
            <cols>
                <col min="1" max="1" width="5.25" customWidth="1"/>
                <col min="2" max="55" hidden="1" style="1"/>
            </cols>
        </worksheet>"#;
        let doc = XmlNode::parse_str(xml).unwrap();
        let ws = &doc;

        assert_eq!(get_default_column_width(ws), 9.1640625);
        let cols = load_columns(ws, get_default_column_width(ws)).unwrap();
        assert_eq!(cols.len(), 2);
        assert_eq!(cols[0].width, 5.25);
        assert!(cols[0].custom_width);
        // No width attribute: sheet default applies, and the column is not
        // marked as custom width.
        assert_eq!(cols[1].width, 9.1640625);
        assert!(!cols[1].custom_width);
        assert!(cols[1].hidden);
        assert_eq!(cols[1].style, Some(1));
    }

    #[test]
    fn load_columns_missing_width_without_sheet_format_uses_excel_default() {
        let xml = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <cols>
                <col min="3" max="3" style="2"/>
            </cols>
        </worksheet>"#;
        let doc = XmlNode::parse_str(xml).unwrap();
        let ws = &doc;

        assert_eq!(get_default_column_width(ws), 8.43);
        let cols = load_columns(ws, get_default_column_width(ws)).unwrap();
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].width, 8.43);
        assert!(!cols[0].custom_width);
    }

    #[test]
    fn load_hyperlinks_skips_malformed_and_caps_huge_ranges() {
        let xml = r#"<worksheet xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <hyperlinks>
                <hyperlink ref="B2" location="Target!A1"/>
                <hyperlink ref="B3"/>
                <hyperlink ref="B4" location=""/>
                <hyperlink ref="D1:E2" location="Target!A1"/>
                <hyperlink ref="G1:XFD1048576" location="Target!A1"/>
                <hyperlink ref="F1" r:id="rId9"/>
            </hyperlinks>
        </worksheet>"#;
        let doc = XmlNode::parse_str(xml).unwrap();
        let ws = &doc;
        // no relationships: the r:id hyperlink is dangling
        let rels = HashMap::new();

        let links = load_hyperlinks(ws, &rels).unwrap();

        let internal = Link::Internal {
            location: "Target!A1".to_string(),
            tooltip: None,
        };
        // B2 plus the four cells of D1:E2 plus the top-left of the huge range.
        // The hyperlinks with no location, an empty location or a dangling
        // relationship are skipped.
        assert_eq!(links.len(), 6);
        assert_eq!(links.get(&(2, 2)), Some(&internal));
        for (row, column) in [(1, 4), (1, 5), (2, 4), (2, 5)] {
            assert_eq!(links.get(&(row, column)), Some(&internal));
        }
        // the huge range is not expanded: only its top-left cell gets the link
        assert_eq!(links.get(&(1, 7)), Some(&internal));
        assert_eq!(links.get(&(2, 7)), None);
        assert_eq!(links.get(&(3, 2)), None);
        assert_eq!(links.get(&(4, 2)), None);
        assert_eq!(links.get(&(1, 6)), None);
    }

    #[test]
    fn get_sheet_view_imports_frozen_and_frozen_split_panes() {
        let parse_view = |pane_xml: &str| {
            let xml = format!(
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                    <sheetViews>
                        <sheetView tabSelected="1" workbookViewId="0">
                            {pane_xml}
                        </sheetView>
                    </sheetViews>
                </worksheet>"#
            );
            let doc = XmlNode::parse_str(&xml).unwrap();
            get_sheet_view(&doc)
        };

        // Regression for #1826: Excel writes state="frozenSplit" when panes were
        // split before being frozen.
        let frozen_split_rows = parse_view(
            r#"<pane ySplit="2" topLeftCell="A3" activePane="bottomLeft" state="frozenSplit"/>"#,
        );
        assert_eq!(frozen_split_rows.frozen_rows, 2);
        assert_eq!(frozen_split_rows.frozen_columns, 0);

        let frozen_split_both = parse_view(
            r#"<pane xSplit="3.0" ySplit="2.0" topLeftCell="D3" activePane="bottomRight" state="frozenSplit"/>"#,
        );
        assert_eq!(frozen_split_both.frozen_rows, 2);
        assert_eq!(frozen_split_both.frozen_columns, 3);

        let frozen_both = parse_view(
            r#"<pane xSplit="3" ySplit="2" topLeftCell="D3" activePane="bottomRight" state="frozen"/>"#,
        );
        assert_eq!(frozen_both.frozen_rows, 2);
        assert_eq!(frozen_both.frozen_columns, 3);

        let split_only = parse_view(
            r#"<pane xSplit="3" ySplit="2" topLeftCell="D3" activePane="bottomRight" state="split"/>"#,
        );
        assert_eq!(split_only.frozen_rows, 0);
        assert_eq!(split_only.frozen_columns, 0);

        // ECMA-376 default for pane state when omitted is "split".
        let default_state = parse_view(r#"<pane xSplit="3" ySplit="2"/>"#);
        assert_eq!(default_state.frozen_rows, 0);
        assert_eq!(default_state.frozen_columns, 0);
    }
}
