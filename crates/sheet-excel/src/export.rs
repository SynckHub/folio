//! A workbook of ours as an Excel file: each section is a sheet, and so is the
//! text of a tab. Excel knows neither columns by their name nor questions, so
//! formulas get the cells of the columns and reports become values.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
    io::Cursor,
};

use folio_format::{FieldValue, Kind as TextKind, Node, NumberingStyle, Resources, RunKind};
use ironcalc::{
    export::{Extras, save_xlsx_with},
    import::{Choices, Limit, Paper, SparklineIn, TableStyle},
    util::at_once,
};
use ironcalc_base::{
    COLUMN_WIDTH_FACTOR, DEFAULT_COLUMN_WIDTH, DEFAULT_ROW_HEIGHT, Model, ROW_HEIGHT_FACTOR,
    SensitivityTable,
    autofilters::types::AutoFilter,
    cf_types::{CfRule, ConditionalFormatting},
    expressions::{
        parser::{Node as ParserNode, new_parser_english, stringify::to_excel_string},
        types::CellReferenceRC,
    },
    types::{
        Cell, Col, Color, Comment, DefinedName, Dxf, Fill, Font, FontScheme, Link, Outline, Row,
        SheetData, SheetState, Style, Table as ExcelTable, TableColumn, TableStyleInfo, Workbook,
        Worksheet,
    },
};
use sheet_core::{
    Block, Book, Column, Id, Kind, Line, Part, Piece, Section, look_of_head, over::MOST_FITTED,
    part, pieces, plain_style, quote, unquote,
};
use sheet_format::{
    Area, Attribute, Cells, Emphasis, Fit, Input, Look, Marked, Scale, Section as Written,
    column_name, is_address, without_covered,
};

use crate::{
    PRINT_AREA, SPARKLINE,
    conditions::{LINK_COLORS, dxf_of, limit_of, scale_rule},
    drawings::{LETTER, Writer},
    fields::note_of,
    filters,
    pivots::{self, Plan},
    table_styles,
};

/// That a sheet of Excel can have.
const MAX_LINKS: usize = 65_530;

pub struct Export {
    pub bytes: Vec<u8>,
    pub losses: Vec<Loss>,
}

/// What the Excel file does not have, or not in the same way.
#[derive(Clone, Debug, PartialEq)]
pub enum Loss {
    /// Reports, which are values that do not change there.
    Reports(Vec<String>),
    /// The cells with something on them that is not in the file.
    Things(Vec<String>),
    /// Checks are not in the file.
    Checks(usize),
    /// Tables with questions, which are notes there, and answers that are values.
    Questions(Vec<String>),
    /// Comments on text.
    TextComments(usize),
    /// Lists to choose from that are too long for Excel.
    LongLists(usize),
    /// Sections with a name that Excel does not take.
    RenamedSheet(String, String),
    RenamedName(String, String),
    /// Loops that start from a value of their own start from zero.
    LoopStarts(usize),
    /// Results for other values of an input of another section are values.
    VariedElsewhere(usize),
    /// Links to a section that is not there, or more than Excel takes.
    Links(usize),
}

/// How each section is called there.
pub(crate) struct Sheet {
    pub id: Id,
    pub name: String,
}

/// The pictures come from what the folio has.
pub fn export(
    book: &Book,
    resources: &dyn Resources,
    support: &[String],
) -> Result<Export, String> {
    let mut losses = Vec::new();
    let engine = book.engine();
    let mut workbook = engine.workbook.clone();
    let by_id: HashMap<u32, _> = std::mem::take(&mut workbook.worksheets)
        .into_iter()
        .map(|worksheet| (worksheet.sheet_id, worksheet))
        .collect();
    // It only says how our numbers are written.
    for style in &mut workbook.styles.cell_xfs {
        style.quote_prefix = false;
    }
    for font in &mut workbook.styles.fonts {
        font.family = plain_style().font.family;
    }
    // It only says the language of the cells, which Excel does not have.
    for border in &mut workbook.styles.borders {
        border.diagonal = None;
    }
    // There a sheet is protected, but for the cells that are not locked.
    let is_locked = |style: usize| book.look_of_style(style as i32).has(Attribute::Lock);
    let locked: HashSet<usize> = (0..workbook.styles.cell_xfs.len())
        .filter(|style| is_locked(*style))
        .collect();
    for (index, style) in workbook.styles.cell_xfs.iter_mut().enumerate() {
        style.apply_protection = !locked.is_empty() && !locked.contains(&index);
    }
    // Those marks are a fill and a font there.
    for index in 0..workbook.styles.cell_xfs.len() {
        let marks = book.look_of_style(index as i32).marks();
        let styles = &mut workbook.styles;
        let style = &mut styles.cell_xfs[index];
        if marks.has(Emphasis::HIGHLIGHT) && styles.fills[style.fill_id as usize].color.is_none() {
            style.fill_id = styles.fills.len() as i32;
            styles.fills.push(Fill {
                color: Color::Rgb(HIGHLIGHT.into()),
            });
        }
        font_of(marks, &mut styles.fonts[style.font_id as usize]);
    }
    for format in &mut workbook.styles.num_fmts {
        format.format_code = quote_symbols(&format.format_code);
    }
    workbook.defined_names.clear();
    workbook.tables.clear();
    let empty = empty_worksheet()?;

    let plan = pivots::plan(book);
    let has_sheet = |section: &&Section| !plan.left_out.contains(&section.id);
    // The sheets in order, with the values that were typed.
    let mut taken = HashSet::new();
    let mut sheets: Vec<Sheet> = Vec::new();
    let mut texts: Vec<(usize, String)> = Vec::new();
    for section in book.doc().sections().filter(has_sheet) {
        let name = sheet_name(&section.name, &mut taken);
        if name != section.name {
            losses.push(Loss::RenamedSheet(section.name.clone(), name.clone()));
        }
        sheets.push(Sheet {
            id: section.id,
            name,
        });
    }
    // A workbook has to show something.
    let is_support = |tab: &sheet_core::Tab| support.contains(&tab.file);
    let hides = !book.doc().tabs.iter().all(is_support);
    for tab in &book.doc().tabs {
        let first = workbook.worksheets.len();
        let mut place = None;
        let mut whole = String::new();
        for block in &tab.blocks {
            match block {
                Block::Space(_) => {}
                Block::Broken(text, _) => {
                    if place.is_none() {
                        place = Some(workbook.worksheets.len());
                        workbook.worksheets.push(empty.clone());
                    }
                    whole += text;
                }
                Block::Section(section) if plan.left_out.contains(&section.id) => {}
                Block::Section(section) => {
                    let mut worksheet = by_id[&section.id].clone();
                    let sheet = sheets.iter().find(|sheet| sheet.id == section.id);
                    worksheet
                        .name
                        .clone_from(&sheet.expect("all have one").name);
                    keep_values(&mut worksheet.sheet_data, section);
                    if let Kind::Grid(grid) = &section.kind {
                        worksheet.show_grid_lines = !grid.plain;
                        let (row, column) = grid.freeze.unwrap_or((1, 1));
                        worksheet.frozen_rows = row as i32 - 1;
                        worksheet.frozen_columns = column as i32 - 1;
                    } else {
                        worksheet.frozen_rows = 1;
                    }
                    if let Some(words) = section.words() {
                        worksheet.sheet_data = Default::default();
                        worksheet.frozen_rows = 0;
                        texts.push((workbook.worksheets.len(), words.to_owned()));
                    }
                    worksheet.conditional_formatting.clear();
                    worksheet.shared_formulas.clear();
                    worksheet.comments.clear();
                    workbook.worksheets.push(worksheet);
                }
            }
        }
        if let Some(place) = place {
            workbook.worksheets[place].name = sheet_name(&tab.name, &mut taken);
            texts.push((place, whole));
        }
        if hides && is_support(tab) {
            for worksheet in &mut workbook.worksheets[first..] {
                worksheet.state = SheetState::Hidden;
            }
        }
    }
    if workbook.worksheets.is_empty() {
        let mut worksheet = empty;
        worksheet.name = "Sheet1".into();
        workbook.worksheets.push(worksheet);
    }
    for (index, worksheet) in workbook.worksheets.iter_mut().enumerate() {
        worksheet.sheet_id = index as u32 + 1;
    }
    let place: HashMap<Id, u32> = sheets
        .iter()
        .filter_map(|sheet| {
            let all = workbook.worksheets.iter();
            let index = all.clone().position(|there| there.name == sheet.name)?;
            Some((sheet.id, index as u32))
        })
        .collect();

    let names = names(book, &mut losses);
    let mut words = Words {
        book,
        sheets: &sheets,
        names: &names,
        single: HashMap::new(),
        tables: HashMap::new(),
        plan: &plan,
    };
    let table_styles;
    (words.tables, table_styles) = add_tables(book, &words, &mut workbook);
    add_questions(book, &place, &mut workbook, &mut losses);
    add_comments(book, &place, &mut workbook, &mut losses);
    let mut model = Model::from_workbook(workbook, "en")?;
    for (place, text) in &texts {
        write_text(&mut model, *place as u32, text);
    }
    for section in book.doc().sections().filter(has_sheet) {
        for (name, formula) in book.names(section.id) {
            let Some((_, _, name)) = names
                .iter()
                .find(|(id, own, _)| *id == section.id && *own == name)
            else {
                continue;
            };
            let formula = words.excel(&formula, section, None, true);
            let is_single = match pieces(&formula)[..] {
                [Piece::Reference { cells, .. }] => !cells.contains(':'),
                [Piece::Other(value)] => value.parse::<f64>().is_ok(),
                _ => false,
            };
            if is_single {
                words.single.insert(name.to_lowercase(), formula.clone());
            }
            model.put_name(name, &formula);
        }
    }
    // A field is a name of the workbook, with those that it is calculated from.
    let mut fields: Vec<String> = Vec::new();
    fields.extend(book.uses_of_fields().into_iter().flat_map(|of| of.names));
    let mut known = HashSet::new();
    let mut notes = HashMap::new();
    let mut calculations = Vec::new();
    while let Some(field) = fields.pop() {
        if !known.insert(field.clone()) || names.iter().any(|(_, _, name)| *name == field) {
            continue;
        }
        let Some((formula, section)) = book
            .field_elsewhere(&field)
            .zip(book.doc().sections().next())
        else {
            continue;
        };
        for piece in pieces(&formula) {
            if let Piece::Name(name) | Piece::Function(name) = piece {
                fields.push(name.into());
            }
        }
        // Its calculation is there whole, but as a field it names these.
        let of_folio = &book.documents().fields;
        let own = of_folio.get(&field).into_iter();
        let own = own.flat_map(FieldValue::references);
        fields.extend(own.map(|(name, _)| name.to_owned()));
        let formula = words.excel(&formula, section, None, true);
        // It has one value, whatever it is calculated from.
        words.single.insert(field.to_lowercase(), "1".into());
        model.put_name(&field, &formula);
        if words
            .book
            .documents()
            .fields
            .get(&field)
            .is_some_and(|field| !field.inputs().is_empty())
        {
            calculations.push((field.clone(), formula));
        }
        notes.insert(field.clone(), note_of(of_folio, &field));
    }
    // Now that the names that they use are there.
    for (field, formula) in &calculations {
        model.put_name(field, formula);
    }
    for name in &mut model.workbook.defined_names {
        name.hidden = false;
        if let Some(note) = notes.remove(&name.name) {
            name.comment = note;
        }
    }

    let mut extras = Extras {
        repeats_loops: false,
        choices: vec![Vec::new(); model.workbook.worksheets.len()],
        limits: vec![Vec::new(); model.workbook.worksheets.len()],
        table_cells: vec![HashMap::new(); model.workbook.worksheets.len()],
        table_styles,
        ..Default::default()
    };
    let mut lost = Lost::default();
    let mut loops = Vec::new();
    let mut tables = Vec::new();
    let sections: Vec<_> = book.doc().sections().filter(has_sheet).collect();
    let spelled = at_once(&sections, |section| {
        let written = book.written(section.id)?;
        let formulas = spell_formulas(&words, section, &written);
        Ok::<_, String>((written, formulas))
    });
    for (section, spelled) in sections.into_iter().zip(spelled) {
        let (written, formulas) = spelled?;
        let sheet = place[&section.id];
        let table_cells = &mut extras.table_cells[sheet as usize];
        let arrays = match &written {
            Written::Grid(grid) => &grid.arrays[..],
            _ => &[],
        };
        put_formulas(
            book,
            &words,
            section,
            sheet,
            &mut model,
            table_cells,
            formulas,
            arrays,
        )?;
        put_conditions(book, &words, section, sheet, &mut model);
        let worksheet = &mut model.workbook.worksheets[sheet as usize];
        put_filters(book, section, worksheet);
        put_groups(&plan.group_lines(book, section.id), worksheet);
        lost.links += put_links(&words, section, sheet, &mut model);
        let choices = &mut extras.choices[sheet as usize];
        let limits = &mut extras.limits[sheet as usize];
        match written {
            Written::Grid(grid) => {
                for check in &grid.checks {
                    let value = pieces(check).into_iter().find_map(|piece| match piece {
                        Piece::Reference { sheet: None, cells } => Some(cells),
                        _ => None,
                    });
                    let limit = value.and_then(|value| {
                        let cells = Cells::parse(value).filter(|cells| cells.to_string() == value);
                        limit_of(check, value, cells?)
                    });
                    lost.add_limit(&words, section, limit, limits);
                }
                // Excel takes one list for a cell: the one that counts here.
                let lists = grid.looks.iter().filter_map(|(area, look)| {
                    let cells = within(area, grid.rows, grid.columns);
                    Some((Area::Cells(cells), look.get(Attribute::Choice)?))
                });
                for (area, list) in without_covered(&lists.collect::<Vec<_>>()) {
                    let cells = within(&area, grid.rows, grid.columns);
                    lost.add_list(&words, section, cells, list, choices);
                }
                for (cells, start) in &grid.loops {
                    lost.starts += usize::from(start.is_some());
                    let cells = cells.iter();
                    loops.extend(
                        cells.map(|(row, column)| ((sheet, row as i32, column as i32), *start)),
                    );
                }
                for vary in &grid.varies {
                    let input = |input: &Option<String>| match input {
                        Some(input) => words.input(input, section).map(Some),
                        None => Some(None),
                    };
                    let own = |cell: &Option<(Id, u32, u32)>| {
                        cell.is_none_or(|(id, _, _)| id == section.id)
                    };
                    let inputs = input(&vary.across).zip(input(&vary.down));
                    // Excel only varies cells of the same sheet.
                    let Some((across, down)) = inputs.filter(|(a, b)| own(a) && own(b)) else {
                        lost.varies += 1;
                        put_values(book, section, vary.cells, sheet, &mut model);
                        continue;
                    };
                    let cell =
                        |(_, row, column): (Id, u32, u32)| (sheet, row as i32, column as i32);
                    tables.push(SensitivityTable {
                        sheet,
                        row: vary.cells.row as i32,
                        column: vary.cells.column as i32,
                        last_row: vary.cells.last_row as i32,
                        last_column: vary.cells.last_column as i32,
                        across: across.map(cell),
                        down: down.map(cell),
                    });
                }
            }
            Written::Table(table) => {
                for check in &table.checks {
                    let limit = (1..).zip(&table.columns).find_map(|(column, there)| {
                        let cells = Cells {
                            row: 2,
                            column,
                            last_row: section.size().0.max(2),
                            last_column: column,
                        };
                        let name = &there.name;
                        limit_of(check, name, cells)
                            .or_else(|| limit_of(check, &format!("[{name}]"), cells))
                    });
                    lost.add_limit(&words, section, limit, limits);
                }
                let last = section.size().0.max(2);
                for (column, there) in (1..).zip(&table.columns) {
                    let Some((function, _)) = total_of(&there.look) else {
                        continue;
                    };
                    let name = column_name(column as u32);
                    let cells = format!("{name}2:{name}{last}");
                    let formula = format!("SUBTOTAL({function},{cells})");
                    if let Some(of_table) = words.of_table(section, &there.name) {
                        let names = vec![(cells, of_table)];
                        extras.table_cells[sheet as usize].insert((last as i32 + 1, column), names);
                    }
                    let data = &model.workbook.worksheets[sheet as usize].sheet_data;
                    let style = data.cell(2, column).map_or(0, |cell| cell.get_style());
                    model.put_formula(sheet, last as i32 + 1, column, &formula, style)?;
                }
                for (column, there) in (1..).zip(&table.columns) {
                    let width = there.look.number(Attribute::Width);
                    let hidden = there.look.has(Attribute::Hidden);
                    let cols = &mut model.workbook.worksheets[sheet as usize].cols;
                    if (width.is_some() || hidden) && cols.iter().all(|col| col.max < column) {
                        cols.push(Col {
                            min: column,
                            max: column,
                            width: width.map_or(DEFAULT_COLUMN_WIDTH, f64::from)
                                / COLUMN_WIDTH_FACTOR,
                            custom_width: width.is_some(),
                            hidden,
                            style: None,
                            outline: Default::default(),
                        });
                    }
                }
                for (column, there) in (1u32..).zip(&table.columns) {
                    let named = book.related(section.id, column).and_then(|(table, key)| {
                        let table = book.section(table).ok()?;
                        let key = &table.columns().get(key as usize - 1)?.name;
                        Some(format!("={}[{key}]", sheet_core::quote(&table.name)))
                    });
                    let list = named.as_deref().or(there.look.get(Attribute::Choice));
                    let cells = Cells {
                        row: 2,
                        column,
                        last_row: table.records.len().max(1) as u32 + 1,
                        last_column: column,
                    };
                    if let Some(list) = list.filter(|list| *list != Attribute::Choice.default()) {
                        lost.add_list(&words, section, cells, list, choices);
                    } else if there.look.has(Attribute::Key) && there.formula.is_none() {
                        limits.push(each_once(cells));
                    }
                }
            }
            // The text is there, and the charts are in its drawing.
            Written::Text(_) | Written::Charts(_) | Written::Buttons(_) => {}
            Written::Report(report) if report.note.is_some() => {}
            Written::Report(_) if plan.tables.iter().any(|table| table.on == section.id) => {}
            Written::Report(_) => lost.reports.push(section.name.clone()),
        }
    }
    put_widths(book, &place, &mut model)?;
    extras.is_protected = model
        .workbook
        .worksheets
        .iter()
        .map(|sheet| {
            let mut cells = sheet.sheet_data.cells();
            cells.any(|(_, _, cell)| locked.contains(&(cell.get_style() as usize)))
        })
        .collect();
    extras.papers = vec![Paper::default(); model.workbook.worksheets.len()];
    for section in book.doc().sections() {
        if let (Some(grid), Some(sheet)) = (section.grid(), place.get(&section.id)) {
            extras.papers[*sheet as usize] = put_paper(&grid.paper, *sheet as usize, &mut model);
        }
    }
    extras.repeats_loops = !loops.is_empty();
    model.set_loop_cells(&loops);
    model.set_sensitivity_tables(tables);
    put_pivots(&plan, &place, &mut model)?;
    model.evaluate();
    extras.sparklines = put_sparklines(book, &place, &mut model);
    let sheet = |id: Id| &model.workbook.worksheets[place[&id] as usize];
    let pivots = pivots::write(book, &plan, &model.workbook, &sheet);
    let slicers = pivots.slicers;
    let mut drawings = Writer::new(book, &plan, &slicers.on, &sheet, resources);
    extras.drawings = vec![None; model.workbook.worksheets.len()];
    for section in book.doc().sections().filter(has_sheet) {
        extras.drawings[place[&section.id] as usize] = drawings.section(section);
    }
    (extras.files, lost.things) = drawings.finish();
    extras.files.extend(pivots.files);
    extras.pivot_caches = pivots.caches;
    extras.files.extend(slicers.files);
    extras.slicer_caches = slicers.caches;
    extras.slicers = vec![None; model.workbook.worksheets.len()];
    for (id, path) in slicers.paths {
        extras.slicers[place[&id] as usize] = Some(path);
    }
    for id in slicers.lost {
        let section = book.doc().section(id);
        lost.things
            .extend(section.map(|section| section.name.clone()));
    }
    let names = slicers.names.into_iter().map(|name| DefinedName {
        name,
        formula: "#N/A".into(),
        sheet_id: None,
        hidden: false,
        comment: String::new(),
    });
    model.workbook.defined_names.extend(names);
    extras.pivots = vec![Vec::new(); model.workbook.worksheets.len()];
    for (id, tables) in pivots.tables {
        extras.pivots[place[&id] as usize] = tables;
    }
    for id in pivots.lost {
        let report = book.doc().section(id);
        lost.reports
            .extend(report.map(|report| report.name.clone()));
    }
    losses.extend(lost.losses());
    extras.word_looks = word_looks(book, &place, &mut model);
    let bytes = save_xlsx_with(&model, &extras, Cursor::new(Vec::new()));
    let bytes = bytes.map_err(|error| error.to_string())?.into_inner();
    Ok(Export { bytes, losses })
}

/// Gives the columns that nobody gave a width the one that they have here. In Excel they would be as
/// wide as every other one, and a date would be `####`. Nobody set it, so it does not come back.
fn put_widths(book: &Book, place: &HashMap<Id, u32>, model: &mut Model) -> Result<(), String> {
    let mut measure = |text: &str, size, is_bold| {
        folio_print::text_width(text, folio_format::PageFont::Inter, size, is_bold)
    };
    for section in book.doc().sections().filter(|section| section.has_cells()) {
        let Some(sheet) = place.get(&section.id) else {
            continue;
        };
        let sheet = &mut model.workbook.worksheets[*sheet as usize];
        for column in 1..=section.size().1.min(MOST_FITTED) {
            let at = column as i32;
            let is_own = |col: &Col| (col.min..=col.max).contains(&at);
            if sheet
                .cols
                .iter()
                .any(|col| is_own(col) && (col.custom_width || col.hidden))
            {
                continue;
            }
            // Its letters are about as wide as ours, but its columns are not.
            let letters = book.fitting_width(section.id, column, &mut measure) / LETTER;
            let width = (letters * COLUMN_WIDTH_FACTOR).max(DEFAULT_COLUMN_WIDTH);
            sheet.set_column_width(at, width)?;
            let own = sheet.cols.iter_mut().find(|col| is_own(col));
            own.ok_or("a column has no width")?.custom_width = false;
        }
    }
    Ok(())
}

/// Excel has no column that names each record, but one that takes every name once.
fn each_once(cells: Cells) -> Limit {
    Limit {
        ranges: vec![(
            cells.row as i32,
            cells.column as i32,
            cells.last_row as i32,
            cells.last_column as i32,
        )],
        kind: "custom".into(),
        operator: "between".into(),
        first: formula_of_key(cells),
        second: None,
        allows_blank: true,
    }
}

/// `COUNTIF($A$2:$A$9,A2)=1`
pub(crate) fn formula_of_key(cells: Cells) -> String {
    let (name, row, last) = (column_name(cells.column), cells.row, cells.last_row);
    format!("COUNTIF(${name}${row}:${name}${last},{name}{row})=1")
}

#[derive(Default)]
struct Lost {
    reports: Vec<String>,
    things: Vec<String>,
    checks: usize,
    lists: usize,
    starts: usize,
    varies: usize,
    links: usize,
}

impl Lost {
    fn add_list(
        &mut self,
        words: &Words,
        section: &Section,
        cells: Cells,
        list: &str,
        choices: &mut Vec<Choices>,
    ) {
        let list = match list.strip_prefix('=') {
            Some(formula) => words.excel(formula, section, None, true),
            None => {
                let items: Vec<_> = list.split(',').map(str::trim).collect();
                let items = items.join(",");
                // This is all that Excel takes.
                if items.chars().count() > 255 {
                    self.lists += 1;
                    return;
                }
                format!("\"{}\"", items.replace('"', "\"\""))
            }
        };
        let range = (
            cells.row as i32,
            cells.column as i32,
            cells.last_row as i32,
            cells.last_column as i32,
        );
        match choices.iter_mut().find(|choices| choices.list == list) {
            Some(choices) => choices.ranges.push(range),
            None => choices.push(Choices {
                ranges: vec![range],
                list,
            }),
        }
    }

    /// A check that is about what can be typed in some cells is a limit there.
    fn add_limit(
        &mut self,
        words: &Words,
        section: &Section,
        limit: Option<Limit>,
        limits: &mut Vec<Limit>,
    ) {
        // Which cell of several goes with which one, a bound does not say.
        let is_one = |bound: &String| {
            pieces(bound).iter().all(|piece| match piece {
                Piece::Reference { cells, .. } => cells.starts_with('$') && !cells.contains(':'),
                Piece::Column { .. } => false,
                _ => true,
            })
        };
        let bounds = |limit: &Limit| is_one(&limit.first) && limit.second.iter().all(is_one);
        let Some(mut limit) = limit.filter(bounds) else {
            self.checks += 1;
            return;
        };
        for bound in std::iter::once(&mut limit.first).chain(&mut limit.second) {
            *bound = words.excel(bound, section, None, false);
        }
        limits.push(limit);
    }

    fn losses(self) -> Vec<Loss> {
        let mut losses = Vec::new();
        if !self.reports.is_empty() {
            losses.push(Loss::Reports(self.reports));
        }
        if !self.things.is_empty() {
            losses.push(Loss::Things(self.things));
        }
        for (count, loss) in [
            (self.checks, Loss::Checks as fn(usize) -> Loss),
            (self.lists, Loss::LongLists),
            (self.starts, Loss::LoopStarts),
            (self.varies, Loss::VariedElsewhere),
            (self.links, Loss::Links),
        ] {
            if count > 0 {
                losses.push(loss(count));
            }
        }
        losses
    }
}

fn within(area: &Area, rows: u32, columns: u32) -> Cells {
    match area {
        Area::Cells(cells) => *cells,
        Area::Columns { first, last } => Cells {
            row: 1,
            column: *first,
            last_row: rows,
            last_column: *last,
        },
        Area::Rows { first, last } => Cells {
            row: *first,
            column: 1,
            last_row: *last,
            last_column: columns,
        },
    }
}

fn empty_worksheet() -> Result<ironcalc_base::types::Worksheet, String> {
    let mut model = Model::new_empty("Text", "en", "UTC", "en")?;
    model.workbook.worksheets.pop().ok_or_else(String::new)
}

/// Excel takes 31 characters, some of them not, and each name once.
fn sheet_name(name: &str, taken: &mut HashSet<String>) -> String {
    let clean: String = name
        .chars()
        .map(|c| if ":\\/?*[]".contains(c) { '-' } else { c })
        .collect();
    let clean = clean.trim_matches('\'');
    let start = |length: usize| clean.chars().take(length).collect::<String>();
    let mut new = start(31);
    let mut number = 1;
    // It keeps this one for itself.
    while new.is_empty()
        || new.eq_ignore_ascii_case("history")
        || taken.contains(&new.to_lowercase())
    {
        number += 1;
        let end = format!(" {number}");
        new = start(31 - end.len()).trim_end().to_string() + &end;
        new = new.trim_start().into();
    }
    taken.insert(new.to_lowercase());
    new
}

/// Takes the formulas, and what is beyond the columns of a table, from a sheet.
fn keep_values(data: &mut SheetData, section: &Section) {
    let (_, columns) = section.size();
    let is_grid = section.grid().is_some();
    let cells: Vec<_> = data
        .cells()
        .filter_map(|(row, column, cell)| {
            let is_result = matches!(
                *cell,
                Cell::CellFormula { .. } | Cell::ArrayFormula { .. } | Cell::SpillCell { .. }
            );
            let is_beyond = !is_grid && column > columns as i32;
            (is_result || is_beyond).then(|| (row, column, cell.get_style(), is_beyond))
        })
        .collect();
    for (row, column, style, is_beyond) in cells {
        if is_beyond {
            data.remove_cell(row, column);
        } else {
            data.set_cell(row, column, Cell::EmptyCell { s: style });
        }
    }
}

/// The section, the name there and the name in the file, where each is one.
pub(crate) fn names(book: &Book, losses: &mut Vec<Loss>) -> Vec<(Id, String, String)> {
    let mut names: Vec<(Id, String, String)> = Vec::new();
    let mut taken = HashSet::new();
    for section in book.doc().sections() {
        for (name, _) in book.names(section.id) {
            let mut new = name.clone();
            let mut number = 1;
            while !taken.insert(new.to_lowercase()) {
                number += 1;
                new = format!("{name}_{number}");
            }
            if new != name {
                losses.push(Loss::RenamedName(name.clone(), new.clone()));
            }
            names.push((section.id, name, new));
        }
    }
    names
}

/// Excel has charts in its cells, but no function for them: such a cell gets one,
/// or its text where Excel cannot show it.
fn put_sparklines(
    book: &Book,
    place: &HashMap<Id, u32>,
    model: &mut Model,
) -> Vec<Vec<SparklineIn>> {
    let mut all = vec![Vec::new(); model.workbook.worksheets.len()];
    let usual = plain_style().font.color;
    for (sheet, row, column) in model.sparklines() {
        let chart = model.sparkline(sheet, row, column).cloned();
        let source = chart.as_ref().and_then(|chart| chart.source);
        let source =
            source.filter(|(_, [top, left, bottom, right])| top == bottom || left == right);
        let Some((chart, (of, [top, left, bottom, right]))) = chart.zip(source) else {
            let section = book
                .doc()
                .sections()
                .find(|s| place.get(&s.id) == Some(&sheet));
            if let Some(section) = section {
                let cell = Cells::cell(row as u32, column as u32);
                put_values(book, section, cell, sheet, model);
            }
            continue;
        };
        let worksheet = &mut model.workbook.worksheets[sheet as usize];
        let Some(cell) = worksheet.sheet_data.cell_mut(row, column) else {
            continue;
        };
        let s = cell.get_style();
        *cell = Cell::EmptyCell { s };
        let style = model.workbook.styles.get_style(s).unwrap_or_default();
        let color = match style.font.color {
            color if color == usual || color == Color::None => Color::Rgb(SPARKLINE.into()),
            color => color,
        };
        let cells = Cells {
            row: top as u32,
            column: left as u32,
            last_row: bottom as u32,
            last_column: right as u32,
        };
        let of = &model.workbook.worksheets[of as usize].name;
        all[sheet as usize].push(SparklineIn {
            row,
            column,
            kind: chart.kind,
            source: format!("{}!{cells}", quote(of)),
            color,
        });
    }
    all
}

/// A formula of a cell as Excel says it.
#[derive(Default)]
struct Spelled {
    row: u32,
    column: u32,
    /// None where a pivot table stands there, which has values.
    text: Option<String>,
    /// The same without the names of one cell, if it has any.
    plain: Option<String>,
    /// The columns of tables in it.
    named: Vec<(String, String)>,
}

/// The formulas of the cells of a section, other than its arrays.
fn spell_formulas(words: &Words, section: &Section, written: &Written) -> Vec<Spelled> {
    let arrays = match written {
        Written::Grid(grid) => &grid.arrays[..],
        _ => &[],
    };
    let (rows, columns) = section.size();
    let formulas = words.book.formulas(section.id).into_iter();
    let formulas = formulas.filter(|(row, column, _)| {
        let is_array = arrays
            .iter()
            .any(|(cells, _)| cells.contains(*row, *column));
        *row <= rows && *column <= columns && !is_array
    });
    let spelled = formulas.map(|(row, column, formula)| {
        if words.plan.at(section.id, row, column).is_some() {
            return Spelled {
                row,
                column,
                ..Default::default()
            };
        }
        let there = section.columns().get(column as usize - 1);
        let record = there.is_some_and(Column::is_calculated).then_some(row);
        let named = words.table_cells(&formula);
        let text = words.excel(&formula, section, record, false);
        // For the engine a name can stand for many cells, and a formula with one
        // can fill many. Excel writes those in another way.
        let plain = words.without_single_names(&text);
        Spelled {
            row,
            column,
            plain: (plain != text).then_some(plain),
            text: Some(text),
            named,
        }
    });
    spelled.collect()
}

#[expect(clippy::too_many_arguments)]
fn put_formulas(
    book: &Book,
    words: &Words,
    section: &Section,
    sheet: u32,
    model: &mut Model,
    table_cells: &mut HashMap<(i32, i32), Vec<(String, String)>>,
    formulas: Vec<Spelled>,
    arrays: &[(Cells, String)],
) -> Result<(), String> {
    let style = |model: &Model, row: u32, column: u32| {
        let data = &model.workbook.worksheets[sheet as usize].sheet_data;
        let cell = data.cell(row as i32, column as i32);
        cell.map_or(0, |cell| cell.get_style())
    };
    let mut known = HashMap::new();
    for spelled in formulas {
        let Spelled {
            row,
            column,
            text,
            plain,
            named,
        } = spelled;
        let Some(formula) = text else {
            let filled = book.filled(section.id, row, column);
            put_values(book, section, filled, sheet, model);
            continue;
        };
        let at = (row as i32, column as i32);
        if !named.is_empty() {
            table_cells.insert(at, named);
        }
        let style = style(model, row, column);
        let Some(plain) = plain else {
            model.put_one_of_many(&mut known, sheet, at, &formula, style)?;
            continue;
        };
        let is_single = {
            model.put_formula(sheet, at.0, at.1, &plain, style)?;
            let data = &model.workbook.worksheets[sheet as usize].sheet_data;
            let cell = data.cell(at.0, at.1);
            matches!(cell.as_deref(), Some(Cell::CellFormula { .. }))
        };
        model.put_formula(sheet, at.0, at.1, &formula, style)?;
        let data = &mut model.workbook.worksheets[sheet as usize].sheet_data;
        if is_single
            && let Some(cell) = data.cell_mut(at.0, at.1)
            && let Cell::ArrayFormula { f, s, v, .. } = cell
        {
            *cell = Cell::CellFormula {
                f: *f,
                s: *s,
                v: v.clone(),
            };
        }
    }
    for (cells, formula) in arrays {
        let named = words.table_cells(formula);
        if !named.is_empty() {
            table_cells.insert((cells.row as i32, cells.column as i32), named);
        }
        let formula = words.excel(formula, section, None, false);
        let style = style(model, cells.row, cells.column);
        model.put_array_formula(
            sheet,
            cells.row as i32,
            cells.column as i32,
            &formula,
            style,
            (cells.last_column - cells.column + 1) as i32,
            (cells.last_row - cells.row + 1) as i32,
        )?;
    }
    Ok(())
}

pub(crate) struct Words<'a> {
    pub book: &'a Book,
    pub sheets: &'a [Sheet],
    pub names: &'a [(Id, String, String)],
    pub plan: &'a Plan,
    /// The names of one cell or one value, and that.
    pub single: HashMap<String, String>,
    /// What the tables are called there.
    pub tables: HashMap<Id, String>,
}

/// What cells show, as if it was typed.
fn put_values(book: &Book, section: &Section, cells: Cells, sheet: u32, model: &mut Model) {
    for (row, column) in cells.iter() {
        let style = |model: &Model| {
            let data = &model.workbook.worksheets[sheet as usize].sheet_data;
            let cell = data.cell(row as i32, column as i32);
            cell.map_or(0, |cell| cell.get_style())
        };
        let s = style(model);
        let cell = match book.value(section.id, row, column) {
            Input::Number(number, _) => Cell::new_number(number, s),
            Input::Boolean(value) => Cell::new_boolean(value, s),
            Input::Text(text) | Input::Error(text) => Cell::new_string(model.intern(&text), s),
            Input::Empty | Input::Formula(_) | Input::Marked(_) => continue,
        };
        let data = &mut model.workbook.worksheets[sheet as usize].sheet_data;
        data.set_cell(row as i32, column as i32, cell);
    }
}

/// Excel has no highlight, only fills of whole cells.
const HIGHLIGHT: &str = "#FFEDAC";

/// The font of words with these marks.
fn font_of(marks: Emphasis, font: &mut Font) {
    if marks.has(Emphasis::SUPERSCRIPT) {
        font.family = ironcalc::SUPERSCRIPT;
    } else if marks.has(Emphasis::SUBSCRIPT) {
        font.family = ironcalc::SUBSCRIPT;
    }
    if marks.has(Emphasis::CODE) {
        font.name = "Courier New".into();
        font.scheme = FontScheme::None;
    }
}

/// The words of the texts of which a part stands out, with their fonts, by the number of a string
/// that only the cells with that text and that look have.
fn word_looks(
    book: &Book,
    place: &HashMap<Id, u32>,
    model: &mut Model,
) -> HashMap<i32, Vec<(String, Font)>> {
    let mut numbers: HashMap<(&Marked, i32), i32> = HashMap::new();
    let mut looks = HashMap::new();
    let Workbook {
        worksheets,
        shared_strings,
        styles,
        ..
    } = &mut model.workbook;
    for (id, sheet) in place {
        let data = &mut worksheets[*sheet as usize].sheet_data;
        for (row, column, marked) in book.marked_texts(*id) {
            let cell = data.cell_mut(row as i32, column as i32);
            let Some(Cell::SharedString { si, s }) = cell else {
                continue;
            };
            let Ok(style) = styles.get_style(*s) else {
                continue;
            };
            *si = *numbers.entry((marked, *s)).or_insert_with(|| {
                let text = marked.text();
                let mut words = Vec::new();
                let mut at = 0;
                let end = (text.len()..text.len(), Emphasis::NONE);
                for (range, emphasis) in marked.runs().iter().chain([&end]) {
                    let own = &text[at..range.start];
                    words.push((own.to_owned(), style.font.clone()));
                    let mut font = style.font.clone();
                    font_of(*emphasis, &mut font);
                    font.b |= emphasis.has(Emphasis::BOLD);
                    font.i |= emphasis.has(Emphasis::ITALIC);
                    font.u |= emphasis.has(Emphasis::UNDERLINE);
                    font.strike |= emphasis.has(Emphasis::STRIKE);
                    words.push((text[range.clone()].to_owned(), font));
                    at = range.end;
                }
                words.retain(|(text, _)| !text.is_empty());
                let number = shared_strings.len() as i32;
                shared_strings.push(text.to_owned());
                looks.insert(number, words);
                number
            });
        }
    }
    looks
}

/// What the pivot tables leave out stands above them. Those that are a whole sheet move down for
/// it, with everything that reads them.
fn put_pivots(plan: &Plan, place: &HashMap<Id, u32>, model: &mut Model) -> Result<(), String> {
    for table in &plan.tables {
        let sheet = place[&table.on];
        let down = table.down();
        if down > 0 {
            model.insert_rows(sheet, 1, down as i32)?;
            let worksheet = &mut model.workbook.worksheets[sheet as usize];
            worksheet.frozen_rows += down as i32;
            for comment in &mut worksheet.comments {
                if let Some(mut cell) = Cells::parse(&comment.cell_ref) {
                    cell.row += down;
                    cell.last_row += down;
                    comment.cell_ref = cell.to_string();
                }
            }
        }
        let mut texts = Vec::new();
        let pages = table.pages().into_iter();
        for ((row, column), (name, value)) in pages.zip(pivots::shown(&table.question)) {
            texts.extend([(row, column, name), (row, column + 1, value)]);
        }
        // What is added up, and what goes across, above the names of its own.
        if table.on == table.report && table.heads() > 1 {
            let (across, rows) = table.question.fields.split_last().expect("one is across");
            let row = table.filled.row - 2;
            texts.push((row, 1, table.names[0].clone()));
            texts.push((row, rows.len() as u32 + 1, across.name.clone()));
        }
        for (row, column, text) in texts {
            let text = model.intern(&text);
            let data = &mut model.workbook.worksheets[sheet as usize].sheet_data;
            let cell = data.cell(row as i32, column as i32);
            let style = cell.map_or(0, |cell| cell.get_style());
            data.set_cell(row as i32, column as i32, Cell::new_string(text, style));
        }
    }
    Ok(())
}

/// Hides the rows that are left out. Those of a table have a filter with the table.
fn put_filters(book: &Book, section: &Section, worksheet: &mut Worksheet) {
    if section.grid().is_some() {
        worksheet.auto_filter = filters::of_section(book, section.id);
    }
    for row in book.rows_left_out(section.id) {
        row_of(worksheet, *row).hidden = true;
    }
}

/// The groups of a report are rows that fold there too. A pivot table that folds itself has fewer
/// rows, and what reads them would give something else.
fn put_groups(lines: &[Line], worksheet: &mut Worksheet) {
    for line in lines {
        for row in line.first..=line.last {
            let row = row_of(worksheet, row);
            row.hidden |= line.hidden;
            row.outline = Outline {
                level: line.level,
                folded: line.folded,
            };
        }
    }
}

/// A row of a sheet, which only has those that are not as all others.
fn row_of(worksheet: &mut Worksheet, row: u32) -> &mut Row {
    let row = row as i32;
    let rows = &mut worksheet.rows;
    let at = rows.binary_search_by_key(&row, |there| there.r);
    let at = at.unwrap_or_else(|at| {
        let new = Row {
            r: row,
            height: DEFAULT_ROW_HEIGHT / ROW_HEIGHT_FACTOR,
            custom_format: false,
            custom_height: false,
            s: 0,
            hidden: false,
            outline: Default::default(),
        };
        rows.insert(at, new);
        at
    });
    &mut rows[at]
}

/// The looks that depend on a value, as conditional formatting.
fn put_conditions(book: &Book, words: &Words, section: &Section, sheet: u32, model: &mut Model) {
    for (priority, (cells, conditional)) in (1..).zip(book.placed_conditionals(section.id)) {
        if conditional.is_filter() {
            continue;
        }
        let when = conditional.when.as_deref();
        if when.is_some_and(|when| words.plan.does(section.id, &cells, when)) {
            continue;
        }
        let look = &conditional.look;
        let cf_rule = match &conditional.when {
            None => {
                let scale = look.get(Attribute::Scale).and_then(Scale::parse);
                let Some(scale) = scale else { continue };
                scale_rule(&scale)
            }
            Some(when) => {
                let dxf_id = put_dxf(look, &mut model.workbook.styles.dxfs);
                let formula = words.excel(when, section, Some(2), false);
                CfRule::Formula {
                    formula: format!("={}", with_marks(model, sheet, cells[0], &formula)),
                    dxf_id,
                    stop_if_true: false,
                }
            }
        };
        let there = &mut model.workbook.worksheets[sheet as usize].conditional_formatting;
        let cells: Vec<String> = cells.iter().map(Cells::to_string).collect();
        there.push(ConditionalFormatting {
            range: cells.join(" "),
            cf_rule,
            priority,
        });
    }
}

/// A formula with what Excel puts before its newer functions.
fn with_marks(model: &Model, sheet: u32, cells: Cells, formula: &str) -> String {
    let worksheets = model.workbook.get_worksheet_names();
    let names = model.workbook.get_defined_names_with_scope();
    let at = CellReferenceRC {
        sheet: worksheets[sheet as usize].clone(),
        row: cells.row as i32,
        column: cells.column as i32,
    };
    let mut parser = new_parser_english(worksheets, names, HashMap::new());
    match parser.parse(formula, &at) {
        ParserNode::ParseErrorKind { .. } => formula.into(),
        node => to_excel_string(&node, &at),
    }
}

/// Where cells lead to. Says how many links are lost.
fn put_links(words: &Words, section: &Section, sheet: u32, model: &mut Model) -> usize {
    let workbook = &mut model.workbook;
    let worksheet = &mut workbook.worksheets[sheet as usize];
    let own = std::mem::take(&mut worksheet.links);
    let mut all: BTreeMap<(i32, i32), String> = BTreeMap::new();
    for (row, column, cell) in worksheet.sheet_data.cells() {
        let of_column = section.columns().get(column as usize - 1);
        let link = match of_column.and_then(|column| column.look.get(Attribute::Link)) {
            Some(link) if row > 1 => Some(link),
            _ => match &*cell {
                Cell::SharedString { si, .. } => {
                    let text = workbook.shared_strings.get(*si as usize);
                    text.map(String::as_str).filter(|text| is_address(text))
                }
                _ => None,
            },
        };
        if let Some(link) = link {
            all.insert((row, column), link.into());
        }
    }
    for (at, link) in own {
        if let Link::External { target, .. } = link {
            all.insert(at, target);
        }
    }
    let mut lost = 0;
    let mut styles: HashMap<i32, i32> = HashMap::new();
    for ((row, column), target) in all {
        let tooltip = None;
        let link = match target.strip_prefix('#') {
            Some(name) => match words.book.doc().named(name) {
                Some(there) => Link::Internal {
                    location: format!(
                        "{}!A1",
                        quote(words.sheet(words.moved_cell((there.id, 1, 1)).0))
                    ),
                    tooltip,
                },
                None => {
                    lost += 1;
                    continue;
                }
            },
            None if is_address(&target) => Link::External { target, tooltip },
            None => continue,
        };
        if worksheet.links.len() == MAX_LINKS {
            lost += 1;
            continue;
        }
        worksheet.links.insert((row, column), link);
        let Some(cell) = worksheet.sheet_data.cell_mut(row, column) else {
            continue;
        };
        let index = cell.get_style();
        let new = *styles.entry(index).or_insert_with(|| {
            let mut style = workbook.styles.get_style(index).unwrap_or_default();
            if style.font.color != plain_style().font.color {
                return index;
            }
            style.font.color = Color::Rgb(LINK_COLORS[0].to_uppercase());
            style.font.u = true;
            let there = workbook.styles.get_style_index(&style);
            there.unwrap_or_else(|| {
                let new = workbook.styles.create_new_style(&style);
                let styles = &mut workbook.styles.cell_xfs;
                styles[new as usize].apply_protection = styles[index as usize].apply_protection;
                new
            })
        });
        cell.set_style(new);
    }
    lost
}

impl Words<'_> {
    /// The cell of an input, `B2`, `Terms!B2` or its name.
    fn input(&self, input: &str, section: &Section) -> Option<(Id, u32, u32)> {
        let doc = self.book.doc();
        let of_name = |id: Id, name: &str| {
            let name = name.to_lowercase();
            let names = self.book.names(id);
            let (_, formula) = names
                .into_iter()
                .find(|(own, _)| own.to_lowercase() == name)?;
            self.input(&formula, doc.section(id)?)
        };
        match pieces(input)[..] {
            [Piece::Reference { sheet, cells }] => {
                let id = match sheet {
                    Some(sheet) => doc.named(&unquote(sheet))?.id,
                    None => section.id,
                };
                let cells = Cells::parse(&cells.replace('$', ""))?;
                Some((id, cells.row, cells.column))
            }
            [Piece::NameOf(of, name)] => of_name(doc.named(&unquote(of))?.id, name),
            [Piece::Name(name)] => {
                let own = of_name(section.id, name);
                own.or_else(|| doc.sections().find_map(|section| of_name(section.id, name)))
            }
            _ => None,
        }
    }

    fn without_single_names(&self, formula: &str) -> String {
        let mut text = String::new();
        for piece in pieces(formula) {
            match piece {
                Piece::Name(name) if self.single.contains_key(&name.to_lowercase()) => {
                    text += &self.single[&name.to_lowercase()];
                }
                piece => _ = write!(text, "{piece}"),
            }
        }
        text
    }

    fn sheet(&self, id: Id) -> &str {
        let sheet = self.sheets.iter().find(|sheet| sheet.id == id);
        &sheet.expect("every section has a sheet").name
    }

    fn name(&self, id: Id, name: &str, only: bool) -> Option<&str> {
        let name = name.to_lowercase();
        let mut own = self.names.iter();
        let own = own.find(|(of, own, _)| *of == id && own.to_lowercase() == name);
        let any = || {
            let mut all = self.names.iter();
            all.find(|(_, own, _)| own.to_lowercase() == name)
        };
        let found = if only { own } else { own.or_else(any) };
        found.map(|(_, _, new)| new.as_str())
    }

    /// Where a cell of a report is that has no sheet there. The others move by themselves.
    fn moved_cell(&self, cell: (Id, u32, u32)) -> (Id, u32, u32) {
        match self.plan.left_out.contains(&cell.0) {
            true => self.plan.cell(cell),
            false => cell,
        }
    }

    /// Cells of a report that stand in another sheet there.
    fn moved(&self, sheet: &str, cells: &str) -> Option<String> {
        let id = self.book.doc().named(&unquote(sheet))?.id;
        self.plan.left_out.contains(&id).then_some(())?;
        let cells = Cells::parse(&cells.replace('$', ""))?;
        let (to, row, column) = self.plan.cell((id, cells.row, cells.column));
        let (_, last_row, last_column) = self.plan.cell((id, cells.last_row, cells.last_column));
        let cells = Cells {
            row,
            column,
            last_row,
            last_column,
        };
        let sheet = quote(self.sheet(to));
        Some(format!("{sheet}!{}", absolute(&cells.to_string())))
    }

    /// A column as Excel names it, which grows with its table.
    fn of_table(&self, table: &Section, column: &str) -> Option<String> {
        // Other characters have rules of their own there.
        let is_plain = |c: char| c.is_alphanumeric() || c == ' ' || c == '_';
        let name = self.tables.get(&table.id)?;
        column
            .chars()
            .all(is_plain)
            .then(|| format!("{name}[{column}]"))
    }

    /// The columns of tables in a formula, each as cells and as Excel names it.
    fn table_cells(&self, formula: &str) -> Vec<(String, String)> {
        let doc = self.book.doc();
        let columns = pieces(formula).into_iter().filter_map(|piece| {
            let Piece::Column {
                table: Some(table),
                inside,
            } = piece
            else {
                return None;
            };
            let table = doc.named(&unquote(table))?;
            let Some(Part::Column(name)) = part(inside) else {
                return None;
            };
            let mut columns = table.columns().iter();
            let own = columns.find(|own| own.name.to_lowercase() == name.to_lowercase())?;
            let cells = self.excel(&piece.to_string(), table, None, false);
            Some((cells, self.of_table(table, &own.name)?))
        });
        columns.collect()
    }

    /// A formula in the words of Excel. That of a column is for a `record`. What
    /// is `apart` from the cells names its sheet, and always the same cells.
    pub fn excel(
        &self,
        formula: &str,
        section: &Section,
        record: Option<u32>,
        apart: bool,
    ) -> String {
        let doc = self.book.doc();
        let column = |section: &Section, name: &str| {
            let name = name.to_lowercase();
            let mut columns = section.columns().iter();
            let index = columns.position(|column| column.name.to_lowercase() == name)?;
            Some(index as u32 + 1)
        };
        let of_record = |name: &str| {
            let column = column(section, name)?;
            Some(format!("${}{}", column_name(column), record?))
        };
        let mut text = String::new();
        for piece in pieces(formula) {
            match piece {
                Piece::Name(name) => {
                    let known = of_record(name);
                    let known =
                        known.or_else(|| self.name(section.id, name, false).map(Into::into));
                    text += known.as_deref().unwrap_or(name);
                }
                Piece::NameOf(of, name) => {
                    let of = doc.named(&unquote(of));
                    let known = of.and_then(|of| self.name(of.id, name, true));
                    match known {
                        Some(known) => text += known,
                        None => _ = write!(text, "{piece}"),
                    }
                }
                Piece::Reference {
                    sheet: Some(sheet),
                    cells,
                } if let Some(moved) = self.moved(sheet, cells) => text += &moved,
                Piece::Reference { sheet, cells } => {
                    let of = match sheet {
                        Some(sheet) => doc.named(&unquote(sheet)),
                        None => apart.then_some(section),
                    };
                    match (of, sheet) {
                        (Some(of), _) => _ = write!(text, "{}!", quote(self.sheet(of.id))),
                        (None, Some(sheet)) => _ = write!(text, "{sheet}!"),
                        (None, None) => {}
                    }
                    if apart {
                        text += &absolute(cells);
                    } else {
                        text += cells;
                    }
                }
                Piece::Column { table, inside } => {
                    let of = match table {
                        Some(table) => doc.named(&unquote(table)),
                        None => Some(section),
                    };
                    let found = of.zip(part(inside)).and_then(|(of, part)| {
                        let last = of.size().0.max(2);
                        let all = (1, of.size().1);
                        let ((first, end), rows) = match part {
                            Part::Records => (all, (2, last)),
                            Part::All => (all, (1, last)),
                            Part::Headings => (all, (1, 1)),
                            Part::ThisRecord(name) => return of_record(&name),
                            Part::Column(name) if table.is_none() => return of_record(&name),
                            Part::Column(name) => {
                                let column = column(of, &name)?;
                                ((column, column), (2, last))
                            }
                            Part::Columns(first, end) => {
                                let sides = (column(of, &first)?, column(of, &end)?);
                                ((sides.0.min(sides.1), sides.0.max(sides.1)), (2, last))
                            }
                        };
                        let (id, top, first) = self.moved_cell((of.id, rows.0, first));
                        let (_, bottom, end) = self.moved_cell((of.id, rows.1, end));
                        let (first, end) = (column_name(first), column_name(end));
                        let sheet = quote(self.sheet(id));
                        Some(format!("{sheet}!${first}${top}:${end}${bottom}"))
                    });
                    match found {
                        Some(found) => text += &found,
                        None => _ = write!(text, "{piece}"),
                    }
                }
                piece => _ = write!(text, "{piece}"),
            }
        }
        text
    }
}

fn absolute(cells: &str) -> String {
    let sides = cells.split(':').map(|side| {
        let side = side.replace('$', "");
        let digits = side.find(|c: char| c.is_ascii_digit());
        let (letters, digits) = side.split_at(digits.unwrap_or(side.len()));
        let parts = [letters, digits]
            .into_iter()
            .filter(|part| !part.is_empty());
        parts.map(|part| format!("${part}")).collect::<String>()
    });
    sides.collect::<Vec<_>>().join(":")
}

/// The function that adds up a column in the last row of a table, and its name.
fn total_of(look: &Look) -> Option<(u32, &'static str)> {
    match look.get(Attribute::Total)? {
        "sum" => Some((109, "sum")),
        "average" => Some((101, "average")),
        "count" => Some((103, "count")),
        "min" => Some((105, "min")),
        "max" => Some((104, "max")),
        _ => None,
    }
}

/// The name of each table there, and the looks of those with colors.
fn add_tables(
    book: &Book,
    words: &Words,
    workbook: &mut Workbook,
) -> (HashMap<Id, String>, Vec<TableStyle>) {
    let mut names = HashMap::new();
    let mut styles: Vec<TableStyle> = Vec::new();
    // Names of tables and of cells are of one kind there.
    let mut taken: HashSet<_> = words
        .names
        .iter()
        .map(|(_, _, n)| n.to_lowercase())
        .collect();
    for section in book.doc().sections() {
        let Some(table) = section.table() else {
            continue;
        };
        let clean: String = section
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let is_plain = pieces(&clean) == [Piece::Name(&clean)];
        let clean = if is_plain { clean } else { format!("_{clean}") };
        let mut name = clean.clone();
        let mut number = 1;
        while !taken.insert(name.to_lowercase()) {
            number += 1;
            name = format!("{clean}_{number}");
        }
        let columns = table.columns.iter().zip(1..);
        let columns = columns.map(|(column, id)| TableColumn {
            id,
            name: column.name.clone(),
            totals_row_function: total_of(&column.look).map(|(_, name)| name.to_string()),
            ..Default::default()
        });
        let totals = u32::from(table.columns.iter().any(|c| total_of(&c.look).is_some()));
        let last = column_name(section.size().1.max(1));
        let parts = parts_of_look(&table.look, &mut workbook.styles.dxfs);
        let style = match styles.iter().find(|style| style.parts == parts) {
            _ if parts.is_empty() => table_styles::USUAL.into(),
            Some(style) => style.name.clone(),
            None => {
                let name = format!("Folio {}", styles.len() + 1);
                styles.push(TableStyle {
                    name: name.clone(),
                    parts,
                });
                name
            }
        };
        let table = ExcelTable {
            display_name: name.clone(),
            name: name.clone(),
            sheet_name: words.sheet(section.id).into(),
            reference: format!("A1:{last}{}", section.size().0.max(2) + totals),
            totals_row_count: totals,
            header_row_count: 1,
            header_row_dxf_id: None,
            data_dxf_id: None,
            totals_row_dxf_id: None,
            border_dxf_id: None,
            columns: columns.collect(),
            style_info: TableStyleInfo {
                name: Some(style),
                show_row_stripes: true,
                ..Default::default()
            },
            auto_filter: Some(filters::of_section(book, section.id).unwrap_or(AutoFilter {
                range: format!("A1:{last}{}", section.size().0.max(2)),
                sort: None,
                columns: Vec::new(),
            })),
        };
        names.insert(section.id, name.clone());
        workbook.tables.insert(name, table);
    }
    (names, styles)
}

/// What a table with colors has there, by the names of its parts.
fn parts_of_look(look: &Look, dxfs: &mut Vec<Dxf>) -> Vec<(String, u32)> {
    let mut bold = Look::default();
    bold.set(Attribute::Bold, "yes");
    let mut head = bold.clone();
    if let Some(fill) = look.get(Attribute::Head) {
        head.extend(&look_of_head(fill));
    }
    let bands = look.get(Attribute::Bands).map(|fill| {
        let mut bands = Look::default();
        bands.set(Attribute::Fill, fill);
        ("secondRowStripe", bands)
    });
    if bands.is_none() && look.get(Attribute::Head).is_none() {
        return Vec::new();
    }
    let parts = [("headerRow", head), ("totalRow", bold)];
    let parts = parts.into_iter().chain(bands);
    let parts = parts.map(|(part, look)| (part.to_string(), put_dxf(&look, dxfs)));
    parts.collect()
}

/// The place of a look among those that are over the look of a cell.
fn put_dxf(look: &Look, dxfs: &mut Vec<Dxf>) -> u32 {
    let dxf = dxf_of(look, quote_symbols);
    let place = dxfs.iter().position(|other| *other == dxf);
    place.unwrap_or_else(|| {
        dxfs.push(dxf);
        dxfs.len() - 1
    }) as u32
}

/// Excel has no questions, so each is a note on the name of its column.
fn add_questions(
    book: &Book,
    place: &HashMap<Id, u32>,
    workbook: &mut Workbook,
    losses: &mut Vec<Loss>,
) {
    let mut tables = Vec::new();
    for section in book.doc().sections() {
        let Some(place) = place.get(&section.id) else {
            continue;
        };
        let comments = &mut workbook.worksheets[*place as usize].comments;
        let before = comments.len();
        let columns = section.columns();
        // That of the table is on the first name that has none.
        let of_table = section.table().and_then(|table| table.question.as_ref());
        let first = columns.iter().position(|column| column.question.is_none());
        for (index, (column, there)) in (1u32..).zip(columns).enumerate() {
            let own = there.question.as_ref();
            if let Some(question) = own.or(of_table.filter(|_| first == Some(index))) {
                comments.push(Comment {
                    text: format!("Question:\n{question}"),
                    author_name: "Question".into(),
                    author_id: None,
                    cell_ref: Cells::cell(1, column).to_string(),
                });
            }
        }
        if comments.len() > before {
            tables.push(section.name.clone());
        }
    }
    if !tables.is_empty() {
        losses.push(Loss::Questions(tables));
    }
}

fn add_comments(
    book: &Book,
    place: &HashMap<Id, u32>,
    workbook: &mut Workbook,
    losses: &mut Vec<Loss>,
) {
    let mut lost = 0;
    for thread in book.doc().tabs.iter().flat_map(|tab| &tab.threads) {
        let there = book.thread_cells(thread);
        let Some((id, cells)) = there.filter(|(id, _)| place.contains_key(id)) else {
            lost += 1;
            continue;
        };
        let cell = Cells::cell(cells.row, cells.column).to_string();
        let comments = &mut workbook.worksheets[place[&id] as usize].comments;
        let said = thread.comments.iter();
        let text = said.map(|comment| format!("{}:\n{}", comment.author, comment.text));
        let text = text.collect::<Vec<_>>().join("\n\n");
        // Excel has one for each cell.
        match comments.iter_mut().find(|there| there.cell_ref == cell) {
            Some(there) => {
                there.text += "\n\n";
                there.text += &text;
            }
            None => comments.push(Comment {
                text,
                author_name: thread
                    .comments
                    .first()
                    .map_or(String::new(), |c| c.author.clone()),
                author_id: None,
                cell_ref: cell,
            }),
        }
    }
    if lost > 0 {
        losses.push(Loss::TextComments(lost));
    }
}

/// A text as it reads, a line in each row: a heading is larger, and a table
/// has its cells.
fn write_text(model: &mut Model, sheet: u32, text: &str) {
    let text = folio_format::parse(text);
    let mut numbers = text
        .clause_numbers(&NumberingStyle::default())
        .into_iter()
        .map(|number| number.display.into_owned());
    let mut row = 1;
    let mut write = |row, column, text: &str, size, bold| {
        if text.trim().is_empty() {
            return;
        }
        let mut style = Style::default();
        style.font.b = bold;
        style.font.sz = size;
        let style = match (size, bold) {
            (11, false) => 0,
            _ => {
                let styles = &mut model.workbook.styles;
                let known = styles.get_style_index(&style);
                known.unwrap_or_else(|| styles.create_new_style(&style))
            }
        };
        let text = model.intern(text);
        let data = &mut model.workbook.worksheets[sheet as usize].sheet_data;
        data.set_cell(row, column, Cell::new_string(text, style));
    };
    for block in text.blocks() {
        match block.kind() {
            TextKind::Heading(level) => {
                let size = match level {
                    1 => 18,
                    2 => 14,
                    _ => 12,
                };
                write(row, 1, &as_read(block), size, true);
            }
            TextKind::Bullet => write(row, 1, &format!("• {}", as_read(block)), 11, false),
            TextKind::Clause => {
                let number = numbers.next().unwrap_or_default();
                write(row, 1, &format!("{number} {}", as_read(block)), 11, false);
            }
            TextKind::Table => {
                let is_row =
                    |node: &Node| matches!(node.kind(), TextKind::HeaderRow | TextKind::Row);
                for line in block.children().filter(is_row) {
                    let cells = line.children().filter(|node| {
                        !matches!(node.kind(), TextKind::Markup | TextKind::Attributes)
                    });
                    for (column, cell) in (1..).zip(cells) {
                        let is_name = cell.kind() == TextKind::HeaderCell;
                        write(row, column, as_read(cell).trim(), 11, is_name);
                    }
                    row += 1;
                }
                continue;
            }
            TextKind::CodeFence => {
                for line in as_read(block).lines() {
                    write(row, 1, line, 11, false);
                    row += 1;
                }
                continue;
            }
            _ => write(row, 1, &as_read(block), 11, false),
        }
        row += 1;
    }
}

/// A format as Excel writes it, with `£` and the like between quotes.
fn quote_symbols(format: &str) -> String {
    let mut quoted = String::new();
    let (mut is_quoted, mut is_escaped, mut is_bracketed) = (false, false, false);
    for symbol in format.chars() {
        if symbol.is_ascii() || is_quoted || is_escaped || is_bracketed {
            quoted.push(symbol);
        } else {
            _ = write!(quoted, "\"{symbol}\"");
        }
        let escapes = symbol == '\\' && !is_quoted && !is_escaped;
        match symbol {
            '"' if !is_escaped => is_quoted = !is_quoted,
            '[' if !is_quoted && !is_escaped => is_bracketed = true,
            ']' => is_bracketed = false,
            _ => {}
        }
        is_escaped = escapes;
    }
    quoted
}

/// The words that a reader sees.
fn as_read(node: Node<'_>) -> String {
    let start = node.span().start;
    let mut words = String::new();
    for run in node.visible_runs() {
        match run.kind {
            RunKind::Hidden => {}
            RunKind::Break => words.push(' '),
            RunKind::Visible(_) => {
                words += &node.text()[run.source.start - start..run.source.end - start];
            }
        }
    }
    words.trim_end().into()
}

/// How the cells go on paper. What is printed of them is a name of Excel.
fn put_paper(paper: &sheet_format::Paper, sheet: usize, model: &mut Model) -> Paper {
    let worksheet = &model.workbook.worksheets[sheet];
    if let Some(area) = paper.area {
        let corner = |row: Option<u32>, column: Option<u32>| {
            let column = column.map(|column| format!("${}", column_name(column)));
            let row = row.map(|row| format!("${row}"));
            column.into_iter().chain(row).collect::<String>()
        };
        let (from, to) = match area {
            Area::Cells(cells) => (
                corner(Some(cells.row), Some(cells.column)),
                corner(Some(cells.last_row), Some(cells.last_column)),
            ),
            Area::Rows { first, last } => (corner(Some(first), None), corner(Some(last), None)),
            Area::Columns { first, last } => (corner(None, Some(first)), corner(None, Some(last))),
        };
        let name = worksheet.name.replace('\'', "''");
        let name = DefinedName {
            name: PRINT_AREA.into(),
            formula: format!("'{name}'!{from}:{to}"),
            sheet_id: Some(worksheet.sheet_id),
            hidden: false,
            comment: String::new(),
        };
        model.workbook.defined_names.push(name);
    }
    Paper {
        fit: paper.fit.map(|fit| match fit {
            Fit::Width => (1, 0),
            Fit::Page => (1, 1),
        }),
        is_landscape: paper.is_landscape,
        rows: paper.rows.iter().copied().collect(),
        columns: paper.columns.iter().copied().collect(),
        letters: paper.letters,
    }
}
