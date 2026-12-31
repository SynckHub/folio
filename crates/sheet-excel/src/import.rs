//! An Excel file as a workbook of ours: each sheet becomes a tab with a grid,
//! or with a table if there is nothing else in it. Then everything is
//! calculated again and compared with the results that Excel saved.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Cursor,
    mem,
};

use ironcalc::{
    import::{Script, SheetExtras, SparklineIn, TableStyle, read_xlsx},
    util::at_once,
};
use ironcalc_base::{
    COLUMN_WIDTH_FACTOR, DefinedNameEntry, Model, ROW_HEIGHT_FACTOR, SensitivityTable,
    SparklineKind,
    cell::CellValue,
    cf_types::{CfRule, ConditionalFormatting},
    clock::at_time,
    number_format::get_num_fmt,
    types::{
        ArrayKind, Cell, Col, Color, DateSystem, DefinedName, FormulaValue, Link, NamedFunction,
        SheetState, StoredFormula, Style, Table as ExcelTable, TableColumn, Workbook, Worksheet,
    },
};
use sheet_core::{Among, Book, Piece, formula_at, look_of, pieces, plain_style, quote, unquote};
use sheet_format::{
    Anchor, Area, Attribute, Cells, Charts, Column, Comment, Emphasis, Fit, Grid, Input,
    Kind as Holds, Look, Looks, MAX_COLUMNS, MAX_ROWS, Marked, ONLY_MARKS, Package, Paper, Part,
    Rule, Section, Tab, TabFile, Table, Thread, Vary, check_name, column_name, comment_id,
    is_address, is_date_format, place, rectangles,
};

use slide_format::Thing;

use folio_format::{FieldValue, Fields};

use crate::{
    PRINT_AREA, SPARKLINE,
    conditions::{Condition, LINK_COLORS, Left, check_of, conditions, look},
    drawings::{Drawings, Names},
    export::{export, formula_of_key},
    fields::field_of,
    filters::{Found, found},
    intended_loops,
    pivots::{self, Beside, Known, Reports},
    table_styles,
};

pub struct Import {
    pub book: Book,
    pub report: Report,
    /// The pictures that lie on its cells, by their paths in a folio.
    pub pictures: Vec<(String, Vec<u8>)>,
    /// The fields of a folio that its formulas use, if it comes from one.
    pub fields: Fields,
    /// What Excel calls its sheets, in the order of the tabs.
    pub(crate) sheets: Vec<String>,
    formulas_of_fields: Vec<(String, String)>,
}

/// What the file has that is not the same here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// How many formulas were compared with the results in the file.
    pub formulas: usize,
    /// How many have no result in the file, which Excel did not save.
    pub without_result: usize,
    /// Those with another result.
    pub different: Vec<Difference>,
    pub notes: Vec<Note>,
}

impl Report {
    /// The names of the sheets that are hidden in the file.
    pub fn hidden_sheets(&self) -> &[String] {
        let mut notes = self.notes.iter();
        let hidden = notes.find_map(|note| match note {
            Note::HiddenSheets(names) => Some(&**names),
            _ => None,
        });
        hidden.unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    /// `Terms!B2`
    pub place: String,
    pub formula: String,
    pub excel: String,
    pub here: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Macros,
    /// Charts with numbers that are not in the file, or only as they were, by their cells.
    LostCharts(Vec<String>),
    /// Charts of a kind that is drawn as another one here.
    OtherCharts(Vec<String>),
    /// The cells of pictures and drawings that cannot be shown, and the sheets
    /// that hold a file of another program.
    LostThings(Vec<String>),
    /// Buttons, boxes and lists to click on.
    Controls(usize),
    /// The cells of pivot tables that do not change any more.
    PivotTables(Vec<String>),
    /// Bars in cells, by the cells that have them.
    Bars(Vec<String>),
    Icons(Vec<String>),
    /// Looks with a condition that are not quite the same, or that are left out.
    Conditions(Vec<String>),
    /// Limits on what can be typed that are now checks.
    Limits(usize),
    LostLimits(Vec<String>),
    /// Cells whose words do not all look the same.
    SeveralLooks(Vec<String>),
    /// These cells keep the value of the file in the place of a formula that
    /// reads another file, or that needs a macro or a pivot table.
    KeptValues(Vec<String>),
    HiddenSheets(Vec<String>),
    RenamedSheet(String, String),
    RenamedName(String, String),
    /// Names that nothing uses and that stand for nothing.
    DroppedNames(usize),
    /// Links to files, or to places that are not there.
    Links(usize),
    /// Lists to choose from that could not be read.
    LostLists(usize),
}

/// Its pictures take none of the names that the folio has already.
pub fn import(bytes: &[u8], is_taken: &dyn Fn(&str) -> bool) -> Result<Import, String> {
    let read = |not_fields: &[String]| read(bytes, is_taken, false, not_fields);
    let mut file = read(&[])?;
    let changed = changed_fields(&file)?;
    if !changed.is_empty() {
        file = read(&changed)?;
    }
    Ok(file)
}

/// The names of the fields that somebody made something else in Excel. They stay names, since
/// their cells and calculations would not be those that the note on them says.
fn changed_fields(file: &Import) -> Result<Vec<String>, String> {
    let has_formula = |field: &FieldValue| field.formula().or(field.source()).is_some();
    let mut fields = file.fields.iter().filter(|(_, field)| has_formula(field));
    if fields.next().is_none() {
        return Ok(Vec::new());
    }
    let bytes = export(&file.book, &Package::default(), &[])?.bytes;
    let again = read_xlsx(&bytes, "file", "en", "UTC").map_err(|error| error.to_string())?;
    let mut again = again.workbook;
    let functions = again.named_functions.iter().map(name_of_function);
    again.defined_names.extend(functions.collect::<Vec<_>>());
    let again = again.defined_names;
    let is_same = |name: &str, formula: &str| {
        let there = again.iter().find(|again| again.name == name);
        there.is_some_and(|there| there.formula == formula)
    };
    let formulas = file.formulas_of_fields.iter();
    let changed = formulas.filter(|(name, formula)| {
        file.fields.get(name).is_some_and(has_formula) && !is_same(name, formula)
    });
    Ok(changed.map(|(name, _)| name.clone()).collect())
}

/// Every sheet is a grid with `as_grids`, also where it has nothing but a table.
pub(crate) fn read(
    bytes: &[u8],
    is_taken: &dyn Fn(&str) -> bool,
    as_grids: bool,
    not_fields: &[String],
) -> Result<Import, String> {
    let mut file = read_xlsx(bytes, "file", "en", "UTC").map_err(|error| error.to_string())?;
    let saved_at = file.workbook.metadata.last_modified.clone();
    let time = chrono::DateTime::parse_from_rfc3339(&saved_at).ok();
    let mut report = Report::default();
    count_parts(bytes, &mut report.notes);
    // Excel keeps the names of its filter buttons so that nothing else takes them.
    let names = &mut file.workbook.defined_names;
    names.retain(|name| name.formula != "#N/A" || !name.name.starts_with("Slicer_"));
    let system = file.workbook.settings.date_system;
    file.workbook.settings.date_system = DateSystem::IronCalc;
    for format in &mut file.workbook.styles.num_fmts {
        for symbol in ["£", "€", "¥"] {
            let quoted = format!("\"{symbol}\"");
            format.format_code = format.format_code.replace(&quoted, symbol);
        }
    }
    let tables: Vec<_> = file
        .sheets
        .iter()
        .flat_map(|sheet| sheet.sensitivity_tables.clone())
        .collect();
    let mut fields = Fields::default();
    let mut formulas_of_fields = Vec::new();
    if !as_grids {
        // A calculation with inputs is a function there.
        let functions = file.workbook.named_functions.iter().map(name_of_function);
        let functions: Vec<_> = functions.collect();
        for name in file.workbook.defined_names.iter().chain(&functions) {
            if !not_fields.contains(&name.name) && field_of(name, &mut fields).is_some() {
                formulas_of_fields.push((name.name.clone(), name.formula.clone()));
            }
        }
    }
    let rules = take_rules(&mut file.workbook);
    let saved = Model::from_workbook(file.workbook.clone(), "en")?;
    let mut model = Model::from_workbook(file.workbook, "en")?;

    for (sheet, extras) in (0..).zip(&file.sheets) {
        put_sparklines(&mut model, sheet, &extras.sparklines)?;
    }

    let sheets = rename_sheets(&mut model, &mut report.notes)?;
    let mut renamed = Vec::new();
    let mut names = rename_names(
        &mut model,
        &file.sheets,
        &sheets,
        &mut renamed,
        &mut report.notes,
        &fields,
    );
    let old_sheets: HashMap<String, String> = saved
        .workbook
        .worksheets
        .iter()
        .zip(&sheets)
        .map(|(sheet, new)| (sheet.name.to_lowercase(), new.clone()))
        .collect();
    put_rules(&mut model.workbook, rules);
    rename_in_rules(&mut model, &mut file.sheets, &old_sheets, &renamed);
    let rules = take_rules(&mut model.workbook);
    // The loops are found with the names and the sheets as they are now.
    let calculate = |model: &mut Model| intended_loops(&saved, model, file.repeats_loops);
    let loops = match time {
        Some(time) => at_time(time.timestamp_millis(), || calculate(&mut model)),
        None => calculate(&mut model),
    };
    put_rules(&mut model.workbook, rules);

    let author_time = time.map(|_| saved_at);
    let plain = usual_style(&model);
    let mut converted = Vec::new();
    let mut limits = 0;
    let mut left = Left::default();
    let mut lost_links = 0;
    let mut drawings = Drawings::new(bytes, is_taken);
    let sizes = model.workbook.worksheets.iter().map(|worksheet| {
        let size = worksheet.dimension();
        let size = (size.max_row.max(1) as u32, size.max_column.max(1) as u32);
        (worksheet.name.clone(), size)
    });
    let words = Names {
        sheets: &old_sheets,
        sizes: sizes.collect(),
        defined: &saved.workbook.defined_names,
    };
    let (pivots, slicers) = pivots::read(bytes);
    let known = {
        let old = saved.workbook.worksheets.iter();
        let old = old.map(|sheet| sheet.name.to_lowercase());
        let places: HashMap<String, usize> = old.zip(0..).collect();
        let tables = saved.workbook.tables.values().filter_map(|table| {
            let sheet = *places.get(&table.sheet_name.to_lowercase())?;
            let mut cells = Cells::parse(&table.reference)?;
            cells.last_row -= table.totals_row_count;
            Some((table.display_name.to_lowercase(), (sheet, cells)))
        });
        Known {
            sheets: &sheets,
            tables: tables.collect(),
            places,
            format: &|id| get_num_fmt(id, &saved.workbook.styles.num_fmts),
        }
    };
    let sources = pivots.iter().filter_map(|pivot| pivot.source.as_ref());
    let sources: HashMap<usize, Area> = sources.filter_map(|s| known.source(s)).collect();
    let (mut lost_charts, mut other_charts) = (Vec::new(), Vec::new());
    let (mut lost_things, mut found_slicers) = (Vec::new(), Vec::new());
    let mut wanted = Vec::new();
    for (index, worksheet) in model.workbook.worksheets.iter().enumerate() {
        let old = &saved.workbook.worksheets[index].name;
        let found = drawings.as_mut();
        let found = found.map(|drawings| drawings.on_sheet(old, worksheet, &words));
        let found = found.unwrap_or_default();
        lost_charts.extend(found.lost);
        other_charts.extend(found.other);
        lost_things.extend(found.things_lost);
        let slicers = found.slicers.into_iter();
        found_slicers.extend(slicers.map(|(name, place)| (old.to_lowercase(), name, place)));
        let names = names.remove(&(index as u32)).unwrap_or_default();
        wanted.push((index, found.things, found.charts, names));
    }
    let results = at_once(&wanted, |(index, things, charts, names)| {
        let sheet = *index as u32;
        let mut convert = Convert {
            source: sources
                .get(index)
                .and_then(|area| table_of(&model, sheet, *area)),
            things: things.clone(),
            model: &model,
            sheet,
            worksheet: &model.workbook.worksheets[*index],
            plain: &plain,
            is_1904: system == DateSystem::Excel1904,
            extras: &file.sheets[*index],
            table_styles: &file.table_styles,
            tables: tables.iter().filter(|t| t.sheet == sheet).collect(),
            loops: loops
                .iter()
                .filter(|((of, _, _), _)| *of == sheet)
                .map(|((_, row, column), start)| ((*row as u32, *column as u32), *start))
                .collect(),
            names: names.clone(),
            old_sheets: &old_sheets,
            links: HashMap::new(),
            left: Left::default(),
            limits: 0,
            lost_lists: 0,
        };
        let lost_links = convert.read_links();
        let table = if as_grids { None } else { convert.table() };
        let section = match table {
            Some(table) => Section::Table(table),
            None => {
                (convert.left, convert.limits) = (Left::default(), 0);
                let grid = convert.grid();
                match charts.is_empty() || !is_bare(&grid) {
                    true => Section::Grid(grid),
                    false => Section::Charts(Charts {
                        name: grid.name,
                        charts: charts.clone(),
                        ..Default::default()
                    }),
                }
            }
        };
        let Convert {
            left,
            limits,
            lost_lists,
            ..
        } = convert;
        (section, left, limits, lost_lists, lost_links)
    });
    for (section, mut of_sheet, checks, lost_lists, links) in results {
        limits += checks;
        lost_links += links;
        left.bars.append(&mut of_sheet.bars);
        left.icons.append(&mut of_sheet.icons);
        left.conditions.append(&mut of_sheet.conditions);
        left.limits.append(&mut of_sheet.limits);
        if lost_lists > 0 {
            report.notes.push(Note::LostLists(lost_lists));
        }
        converted.push(section);
    }
    relate(&mut converted, &sheets);
    name_columns(&mut converted, &sheets);
    notes_of_sheets(&model, &file.sheets, &sheets, &mut report.notes);
    for (places, note) in [
        (left.bars, Note::Bars as fn(Vec<String>) -> Note),
        (left.icons, Note::Icons),
        (left.conditions, Note::Conditions),
        (left.limits, Note::LostLimits),
        (lost_charts, Note::LostCharts),
        (other_charts, Note::OtherCharts),
    ] {
        if !places.is_empty() {
            report.notes.push(note(places));
        }
    }
    for (count, note) in [
        (limits, Note::Limits as fn(usize) -> Note),
        (lost_links, Note::Links),
    ] {
        if count > 0 {
            report.notes.push(note(count));
        }
    }

    let comments: Vec<Vec<Thread>> = model
        .workbook
        .worksheets
        .iter()
        .map(|worksheet| comments(worksheet, author_time.as_deref()))
        .collect();
    // A large file takes much memory, and what follows needs as much again.
    drop(model);
    let mut marked = marked_formulas(&converted);
    let open = |converted: Vec<Section>, after: Vec<Vec<Section>>| {
        let mut tabs: Vec<TabFile> = Vec::new();
        for (name, comments) in sheets.iter().zip(&comments) {
            tabs.push(TabFile {
                id: String::new(),
                file: Package::file_for(name, &tabs),
                name: name.clone(),
                text: String::new(),
                comments: comments.clone(),
                answers: Default::default(),
            });
        }
        let mut after = after.into_iter();
        let read = converted.into_iter().map(|section| {
            let mut parts = vec![Part::read_back(section)];
            for section in after.next().into_iter().flatten() {
                parts.push(Part::Space("\n".into()));
                parts.push(Part::read_back(section));
            }
            Tab { parts }
        });
        let read: Vec<_> = read.collect();
        let mut book = Book::open_read(tabs.into_iter().zip(read).collect());
        if !formulas_of_fields.is_empty() {
            let mut documents = book.documents().clone();
            documents.fields = fields.clone();
            book.set_documents(documents);
        }
        book
    };
    let open_then = |converted: Vec<Section>, after: Vec<Vec<Section>>| match time {
        Some(time) => at_time(time.timestamp_millis(), || open(converted, after)),
        None => open(converted, after),
    };
    let results = Results {
        saved: &saved,
        sheets: &sheets,
        is_1904: system == DateSystem::Excel1904,
    };
    // Excel puts an `@` where a formula of an older file could give more than
    // one value. It is only noise where the result is the same without it.
    if !marked.is_empty() {
        let plain = without_marks(&converted, &marked);
        let book = open_then(plain.clone(), Vec::new());
        marked.retain(|(sheet, row, column)| {
            let at = (*sheet, *row, *column);
            !results.is_same(&book, at, 1e-7) || book.spills(sheets[*sheet].as_str(), *row, *column)
        });
        converted = if marked.is_empty() {
            plain
        } else {
            let keep: HashSet<_> = marked.iter().copied().collect();
            let all = marked_formulas(&converted);
            let drop: Vec<_> = all.into_iter().filter(|at| !keep.contains(at)).collect();
            without_marks(&converted, &drop)
        };
    }
    let (converted, after, lost, buttons) =
        with_pivots(converted, &pivots, &slicers, &known, &|there, after| {
            (open_then(there.to_vec(), after.to_vec()), &results)
        });
    lost_things.extend(
        found_slicers
            .into_iter()
            .filter_map(|(sheet, name, place)| {
                let is_it = |slicer: &pivots::Slicer| slicer.sheet == sheet && slicer.name == name;
                let mut there = buttons.iter().map(|at| &slicers[*at]);
                (!there.any(is_it)).then_some(place)
            }),
    );
    if !lost_things.is_empty() {
        report.notes.push(Note::LostThings(lost_things));
    }
    if !lost.is_empty() {
        report.notes.push(Note::PivotTables(lost));
    }
    let mut book = open_then(converted, after);
    let tolerance = if loops.is_empty() { 1e-7 } else { 1e-5 };
    results.compare(&book, &tables, tolerance, &mut report);
    // A formula for each cell is not how we write them.
    book.write_anew();
    book.recalculate();
    let pictures = drawings.map(|drawings| drawings.pictures.all);
    Ok(Import {
        book,
        report,
        pictures: pictures.unwrap_or_default(),
        fields,
        formulas_of_fields,
        sheets: saved
            .workbook
            .worksheets
            .iter()
            .map(|s| s.name.clone())
            .collect(),
    })
}

/// Counts what the file has that is not read at all.
fn count_parts(bytes: &[u8], notes: &mut Vec<Note>) {
    let Ok(archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return;
    };
    let names = archive.file_names().flatten();
    let names: Vec<String> = names.map(|name| name.into_owned()).collect();
    let count = |start: &str| {
        let parts = names.iter().filter(|name| name.starts_with(start));
        parts.filter(|name| !name.contains("/_rels/")).count()
    };
    if names.iter().any(|name| name.ends_with("vbaProject.bin")) {
        notes.push(Note::Macros);
    }
    let count = count("xl/ctrlProps/");
    if count > 0 {
        notes.push(Note::Controls(count));
    }
}

/// The charts in cells are formulas here.
fn put_sparklines(model: &mut Model, sheet: u32, all: &[SparklineIn]) -> Result<(), String> {
    for one in all {
        let worksheet = &model.workbook.worksheets[sheet as usize];
        let there = worksheet.sheet_data.cell(one.row, one.column);
        // Excel shows it under what is written there.
        if there.is_some_and(|cell| !matches!(*cell, Cell::EmptyCell { .. })) {
            continue;
        }
        let mut style = worksheet.get_style(one.row, one.column);
        let is_usual = match &one.color {
            Color::Rgb(color) => color == SPARKLINE,
            // What Excel gives them.
            Color::Theme(4, _) | Color::None => true,
            Color::Theme(..) => false,
        };
        if !is_usual {
            let mut look = model.workbook.styles.get_style(style)?;
            look.font.color = one.color.clone();
            let styles = &mut model.workbook.styles;
            let known = styles.get_style_index(&look);
            style = known.unwrap_or_else(|| styles.create_new_style(&look));
        }
        let kind = match one.kind {
            SparklineKind::Line => "",
            SparklineKind::Column => ",\"column\"",
            SparklineKind::WinLoss => ",\"winloss\"",
        };
        let name = &model.workbook.worksheets[sheet as usize].name;
        let own = [name.clone(), quote(name).to_string()].map(|name| format!("{name}!"));
        let source = own.iter().find_map(|own| one.source.strip_prefix(own));
        let formula = format!("SPARKLINE({}{kind})", source.unwrap_or(&one.source));
        model.put_formula(sheet, one.row, one.column, &formula, style)?;
    }
    Ok(())
}

fn notes_of_sheets(
    model: &Model,
    extras: &[SheetExtras],
    sheets: &[String],
    notes: &mut Vec<Note>,
) {
    let named = |has: &dyn Fn(&Worksheet) -> bool| -> Vec<String> {
        let all = model.workbook.worksheets.iter().zip(sheets);
        all.filter(|(sheet, _)| has(sheet))
            .map(|(_, name)| name.clone())
            .collect()
    };
    let hidden = named(&|sheet| sheet.state != SheetState::Visible);
    if !hidden.is_empty() {
        notes.push(Note::HiddenSheets(hidden));
    }
    let several: Vec<String> = extras
        .iter()
        .zip(sheets)
        .flat_map(|(extras, name)| {
            let cells = extras.word_looks.iter();
            let cells = cells.filter(|(_, looks)| looks.has_others);
            let cells: BTreeSet<_> = cells.map(|(cell, _)| *cell).collect();
            let cells = cells.into_iter();
            cells.map(|(row, column)| cell_name(name, row as u32, column as u32))
        })
        .collect();
    if !several.is_empty() {
        notes.push(Note::SeveralLooks(several));
    }
    let kept: Vec<String> = extras
        .iter()
        .zip(sheets)
        .flat_map(|(extras, name)| {
            extras
                .kept_values
                .iter()
                .map(|kept| cell_name(name, kept.row as u32, kept.column as u32))
        })
        .collect();
    if !kept.is_empty() {
        notes.push(Note::KeptValues(kept));
    }
}

fn cell_name(sheet: &str, row: u32, column: u32) -> String {
    format!("{}!{}", quote(sheet), Cells::cell(row, column))
}

/// Gives the sheets names that a section can have, and returns them.
fn rename_sheets(model: &mut Model, notes: &mut Vec<Note>) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = Vec::new();
    for index in 0..model.workbook.worksheets.len() {
        let old = model.workbook.worksheets[index].name.clone();
        let mut new = old.clone();
        if check_name(&old).is_err() {
            let clean: String = old
                .chars()
                .map(|c| {
                    if check_name(&format!("a{c}a")).is_ok() {
                        c
                    } else {
                        '-'
                    }
                })
                .collect();
            let clean = clean.trim_matches([' ', '\'']);
            let clean = if clean.is_empty() { "Sheet" } else { clean };
            new = clean.into();
            let taken = |name: &str| {
                let name = name.to_lowercase();
                let sheets = model.workbook.worksheets.iter();
                sheets
                    .map(|s| s.name.to_lowercase())
                    .any(|there| there == name)
            };
            let mut number = 1;
            while taken(&new) {
                number += 1;
                let start: String = clean.chars().take(27).collect();
                new = format!("{start} {number}");
            }
            model.name_sheet(index as u32, &new)?;
            notes.push(Note::RenamedSheet(old, new.clone()));
        }
        names.push(new);
    }
    Ok(names)
}

/// The words of the formulas, to know which names are used.
fn used_words<'a>(texts: impl Iterator<Item = &'a str>) -> HashSet<String> {
    let mut words = HashSet::new();
    for text in texts {
        for piece in pieces(text) {
            if let Piece::Name(name) | Piece::NameOf(_, name) | Piece::Function(name) = piece {
                words.insert(name.to_lowercase());
            }
        }
    }
    words
}

/// Gives the names one meaning each in the whole file, and says for each sheet
/// which ones its grid has.
fn rename_names(
    model: &mut Model,
    extras: &[SheetExtras],
    sheets: &[String],
    renamed: &mut Vec<(Option<u32>, String, String)>,
    notes: &mut Vec<Note>,
    fields: &Fields,
) -> HashMap<u32, Vec<(String, String)>> {
    let stored = model.workbook.worksheets.iter();
    let stored = stored.flat_map(|sheet| &sheet.shared_formulas);
    let formulas = stored.map(|formula| match formula {
        StoredFormula::Valid(text) => text.as_str(),
        StoredFormula::Invalid(formula) => formula.formula.as_str(),
    });
    let lists = extras.iter().flat_map(|sheet| &sheet.choices);
    let lists = lists.map(|choices| choices.list.as_str());
    let of_names = model.workbook.defined_names.iter();
    let of_names = of_names.map(|name| name.formula.as_str());
    let used = used_words(formulas.chain(lists).chain(of_names));

    let mut dropped = 0;
    let mut taken: HashSet<String> = HashSet::new();
    let mut entries: Vec<(String, Option<u32>, String)> = Vec::new();
    // Those of the whole file first: they keep their names.
    let mut all = model.workbook.defined_names.clone();
    all.sort_by_key(|name| name.sheet_id.is_some());
    for name in &all {
        let scope = name.sheet_id.and_then(|id| {
            let mut worksheets = model.workbook.worksheets.iter();
            worksheets.position(|sheet| sheet.sheet_id == id)
        });
        // The second kind is how a chart of Excel names its cells.
        let is_builtin = ["_xlnm.", "_xlchart."]
            .iter()
            .any(|own| name.name.starts_with(own));
        let is_used = used.contains(&name.name.to_lowercase());
        // Also those of another file, `[1]Prices!A1`.
        let is_elsewhere = pieces(&name.formula).iter().any(|piece| {
            let Piece::Column {
                table: None,
                inside,
            } = piece
            else {
                return false;
            };
            inside.bytes().all(|b| b.is_ascii_digit()) || inside.contains(".xls")
        });
        let is_elsewhere = is_elsewhere || name.formula.contains("'[");
        let is_broken = name.formula.contains("#REF!") || is_elsewhere;
        if is_builtin || name.sheet_id.is_none() && fields.get(&name.name).is_some() {
            continue;
        }
        if !is_used && (name.hidden || is_broken) {
            dropped += 1;
            continue;
        }
        let clean: String = name
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || "_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        // Those that are left out are still in the model.
        let is_free = |new: &str| {
            let new = new.to_lowercase();
            !taken.contains(&new)
                && (new == name.name.to_lowercase()
                    || all.iter().all(|other| other.name.to_lowercase() != new))
        };
        let mut new = clean.clone();
        let mut number = 1;
        while !is_free(&new) {
            number += 1;
            new = format!("{clean}_{number}");
        }
        taken.insert(new.to_lowercase());
        let scope = scope.map(|index| index as u32);
        if new != name.name {
            let entry = DefinedNameEntry {
                name: new.clone(),
                scope,
                formula: name.formula.clone(),
                hidden: name.hidden,
                comment: name.comment.clone(),
            };
            if model.update_defined_name(&name.name, scope, entry).is_ok() {
                notes.push(Note::RenamedName(name.name.clone(), new.clone()));
                renamed.push((scope, name.name.to_lowercase(), new.clone()));
            } else {
                new.clone_from(&name.name);
            }
        }
        entries.push((new, scope, name.formula.clone()));
    }
    if dropped > 0 {
        notes.push(Note::DroppedNames(dropped));
    }
    for function in &model.workbook.named_functions {
        if function.sheet_id.is_none() && fields.get(&function.name).is_some() {
            continue;
        }
        let formula = name_of_function(function).formula;
        entries.push((function.name.clone(), None, formula));
    }

    // Each is with the cells it stands for.
    let mut of_sheets: HashMap<u32, Vec<(String, String)>> = HashMap::new();
    for (name, scope, formula) in entries {
        let formula = formula.strip_prefix('=').unwrap_or(&formula).to_string();
        let first = pieces(&formula).into_iter().find_map(|piece| match piece {
            Piece::Reference {
                sheet: Some(sheet), ..
            } => {
                let sheet = unquote(sheet).to_lowercase();
                sheets.iter().position(|name| name.to_lowercase() == sheet)
            }
            _ => None,
        });
        let sheet = first.map(|index| index as u32).or(scope).unwrap_or(0);
        of_sheets.entry(sheet).or_default().push((name, formula));
    }
    of_sheets
}

/// What a function of the workbook is in the file: a name for a `LAMBDA`.
fn name_of_function(function: &NamedFunction) -> DefinedName {
    let parameters = function.parameters.iter();
    let parameters: String = parameters.map(|there| there.name.clone() + ",").collect();
    DefinedName {
        name: function.name.clone(),
        formula: format!("LAMBDA({parameters}{})", function.formula),
        sheet_id: function.sheet_id,
        hidden: function.hidden,
        comment: function.description.clone(),
    }
}

/// The rules for the looks of each sheet. The engine finds what each says of every cell whenever it
/// calculates, which nothing here asks for and can take minutes.
fn take_rules(workbook: &mut Workbook) -> Vec<Vec<ConditionalFormatting>> {
    let sheets = workbook.worksheets.iter_mut();
    let rules = sheets.map(|sheet| mem::take(&mut sheet.conditional_formatting));
    rules.collect()
}

fn put_rules(workbook: &mut Workbook, rules: Vec<Vec<ConditionalFormatting>>) {
    for (sheet, rules) in workbook.worksheets.iter_mut().zip(rules) {
        sheet.conditional_formatting = rules;
    }
}

/// The engine changes the names in the formulas of the cells, and in no others.
fn rename_in_rules(
    model: &mut Model,
    extras: &mut [SheetExtras],
    sheets: &HashMap<String, String>,
    names: &[(Option<u32>, String, String)],
) {
    if names.is_empty() && sheets.iter().all(|(old, new)| *old == new.to_lowercase()) {
        return;
    }
    let worksheets = model.workbook.worksheets.iter_mut();
    for ((sheet, worksheet), extras) in (0..).zip(worksheets).zip(extras) {
        let renamed = |formula: &mut String| {
            let is_formula = formula.starts_with('=');
            let mut text = String::from(if is_formula { "=" } else { "" });
            for piece in pieces(formula.trim_start_matches('=')) {
                match piece {
                    Piece::Reference {
                        sheet: Some(old),
                        cells,
                    } if sheets.contains_key(&unquote(old).to_lowercase()) => {
                        let new = &sheets[&unquote(old).to_lowercase()];
                        text += &format!("{}!{cells}", quote(new));
                    }
                    Piece::Name(name) => {
                        let found = |scope: Option<u32>| {
                            let mut names = names.iter();
                            names.find(|(of, old, _)| *of == scope && *old == name.to_lowercase())
                        };
                        let new = found(Some(sheet)).or_else(|| found(None));
                        text += new.map_or(name, |(_, _, new)| new);
                    }
                    piece => text += &piece.to_string(),
                }
            }
            *formula = text;
        };
        for rule in &mut worksheet.conditional_formatting {
            match &mut rule.cf_rule {
                CfRule::CellIs {
                    formula, formula2, ..
                } => {
                    renamed(formula);
                    formula2.iter_mut().for_each(renamed);
                }
                CfRule::Formula { formula, .. } => renamed(formula),
                _ => {}
            }
        }
        for limit in &mut extras.limits {
            renamed(&mut limit.first);
            limit.second.iter_mut().for_each(renamed);
        }
        for choices in &mut extras.choices {
            renamed(&mut choices.list);
        }
    }
}

/// What most cells look like: only what differs from it is worth writing.
fn usual_style(model: &Model) -> Style {
    let mut fonts: HashMap<(String, i32), usize> = HashMap::new();
    let mut of_styles: HashMap<i32, (String, i32)> = HashMap::new();
    for worksheet in &model.workbook.worksheets {
        for (_, _, cell) in worksheet.sheet_data.cells() {
            if matches!(*cell, Cell::EmptyCell { .. }) {
                continue;
            }
            let index = cell.get_style();
            let font = of_styles.entry(index).or_insert_with(|| {
                let style = model.workbook.styles.get_style(index).unwrap_or_default();
                (style.font.name, style.font.sz)
            });
            *fonts.entry(font.clone()).or_default() += 1;
        }
    }
    let mut plain = plain_style();
    // By name too, so that the same file always gives the same.
    let most = fonts
        .into_iter()
        .max_by_key(|(font, count)| (*count, font.clone()));
    if let Some(((name, size), _)) = most {
        plain.font.name = name;
        plain.font.sz = size;
    }
    plain
}

struct Convert<'a> {
    model: &'a Model<'a>,
    sheet: u32,
    worksheet: &'a Worksheet,
    plain: &'a Style,
    is_1904: bool,
    extras: &'a SheetExtras,
    table_styles: &'a [TableStyle],
    tables: Vec<&'a SensitivityTable>,
    loops: Vec<((u32, u32), Option<f64>)>,
    names: Vec<(String, String)>,
    /// How each sheet is called now, by its name in small letters.
    old_sheets: &'a HashMap<String, String>,
    /// The cells that lead somewhere, and where.
    links: HashMap<(u32, u32), String>,
    left: Left,
    /// How many limits are now checks.
    limits: usize,
    lost_lists: usize,
    /// What lies on the cells.
    things: Vec<Thing>,
    /// The rows that a pivot table reads, which are a table even if nobody said so.
    source: Option<ExcelTable>,
}

fn table_of(model: &Model, sheet: u32, area: Area) -> Option<ExcelTable> {
    let worksheet = &model.workbook.worksheets[sheet as usize];
    let size = worksheet.dimension();
    let cells = area.within(size.max_row as u32, size.max_column as u32)?;
    let columns = (cells.column..=cells.last_column).map(|column| {
        let name = model.get_formatted_cell_value(sheet, cells.row as i32, column as i32);
        Some(TableColumn {
            name: name.ok()?,
            ..Default::default()
        })
    });
    Some(ExcelTable {
        name: String::new(),
        display_name: String::new(),
        sheet_name: worksheet.name.clone(),
        reference: cells.to_string(),
        totals_row_count: 0,
        header_row_count: 1,
        header_row_dxf_id: None,
        data_dxf_id: None,
        totals_row_dxf_id: None,
        border_dxf_id: None,
        columns: columns.collect::<Option<_>>()?,
        style_info: Default::default(),
        auto_filter: None,
    })
}

/// The sheets with a report for each pivot table that says the same as the file, what comes after
/// each sheet, the cells of the other pivot tables, and the slicers that are buttons now.
fn with_pivots<'a>(
    mut converted: Vec<Section>,
    pivots: &[pivots::Pivot],
    slicers: &[pivots::Slicer],
    known: &Known,
    open: &dyn Fn(&[Section], &[Vec<Section>]) -> (Book, &'a Results<'a>),
) -> (Vec<Section>, Vec<Vec<Section>>, Vec<String>, Vec<usize>) {
    let mut good: HashSet<usize> = (0..pivots.len()).collect();
    let (after, placed, buttons) = loop {
        let beside = Beside::new(slicers, pivots, &good, known);
        let buttons = beside.slicers.clone();
        let mut reports = Reports::new(&converted, slicers, beside);
        let mut wanted: Vec<_> = good.iter().copied().collect();
        // A report with a sheet of its own can be what another one shows too.
        wanted.sort_by_key(|index| {
            (
                !reports.is_alone(*index, &pivots[*index], &converted, known),
                *index,
            )
        });
        let placed: Vec<_> = wanted
            .into_iter()
            .filter_map(|index| reports.place(index, &pivots[index], &converted, known))
            .collect();
        if placed.is_empty() {
            break (Vec::new(), placed, Vec::new());
        }
        let (sections, after) = reports.sections(&converted, &placed, pivots);
        let (book, results) = open(&sections, &after);
        let are_same = |one: &pivots::Placed| {
            let cells = one.filled;
            let below = Cells {
                row: cells.last_row + 1,
                last_row: cells.last_row + 1,
                ..cells
            };
            let mut all = cells.iter().chain(below.iter());
            let up = one.up(&pivots[one.pivot]);
            let report = book.doc().named(&known.sheets[one.sheet]);
            all.all(|(row, column)| {
                let Some(up) = up else {
                    return results.is_same(&book, (one.sheet, row, column), 1e-7);
                };
                // The rows of a report begin at the top.
                let at = row - up;
                let before = results.before((one.sheet, row, column));
                let now = results.now(&book, (one.sheet, at, column));
                // Excel has other words for the totals, and says only once what several rows have.
                let is_total = report.is_some_and(|report| report.is_total(at));
                let is_empty = match &before {
                    CellValue::None => true,
                    CellValue::String(text) => text.is_empty(),
                    _ => false,
                };
                let is_above = is_empty
                    && row > cells.row
                    && results.now(&book, (one.sheet, at - 1, column)) == now;
                one.is_label(column) && (is_total || is_above)
                    || results.are_same(&before, &now, 1e-7)
            })
        };
        let kept: HashSet<_> = placed
            .iter()
            .filter(|one| are_same(one))
            .map(|one| one.pivot)
            .collect();
        if kept.len() == placed.len() {
            converted = sections;
            break (after, placed, buttons);
        }
        good = kept;
    };
    pivots::charts(&mut converted, pivots, &placed, known);
    let others = (0..).zip(pivots);
    let others = others.filter(|(index, _)| placed.iter().all(|one| one.pivot != *index));
    let lost = others.filter_map(|(_, pivot)| {
        let sheet = &known.sheets[*known.places.get(&pivot.sheet)?];
        Some(format!("{}!{}", quote(sheet), pivot.location))
    });
    let lost = lost.collect();
    (converted, after, lost, buttons)
}

impl Convert<'_> {
    fn look(&self, style: i32) -> Look {
        let Ok(style) = self.model.workbook.styles.get_style(style) else {
            return Look::default();
        };
        let mut look = look_of(&style, self.plain, &self.model.get_theme());
        // Many hide the lines of a sheet, or paint it white to the same end.
        if look.get(Attribute::Fill) == Some("#ffffff") {
            look.remove(Attribute::Fill);
        }
        look
    }

    /// The same for a cell, with what its letters have.
    fn look_of_cell(&self, style: i32) -> Look {
        let mut look = self.look(style);
        let family = self.model.workbook.styles.get_style(style);
        match family.map(|style| style.font.family) {
            Ok(ironcalc::SUPERSCRIPT) => look.mark(Emphasis::SUPERSCRIPT),
            Ok(ironcalc::SUBSCRIPT) => look.mark(Emphasis::SUBSCRIPT),
            _ => {}
        }
        look
    }

    /// Reads where the cells lead to, and says how many are lost.
    fn read_links(&mut self) -> usize {
        let mut lost = 0;
        for (at, link) in &self.worksheet.links {
            match self.link(link) {
                Some(link) => _ = self.links.insert((at.0 as u32, at.1 as u32), link),
                None => lost += 1,
            }
        }
        lost
    }

    fn link(&self, link: &Link) -> Option<String> {
        let location = match link {
            Link::External { target, .. } => {
                let target = target.trim();
                return is_address(target).then(|| target.into());
            }
            Link::Internal { location, .. } => location.trim_start_matches('#'),
        };
        let sheet_of = |place: &str| {
            let sheet = unquote(place.rsplit_once('!')?.0).to_lowercase();
            self.old_sheets.get(&sheet)
        };
        let of_name = || {
            let mut names = self.model.workbook.defined_names.iter();
            let name = names.find(|name| name.name.eq_ignore_ascii_case(location))?;
            sheet_of(name.formula.trim_start_matches('='))
        };
        let sheet = match location.contains('!') {
            true => sheet_of(location),
            false if Area::parse(location).is_some() => Some(&self.worksheet.name),
            false => of_name(),
        };
        Some(format!("#{}", sheet?))
    }

    /// The look of a cell that leads somewhere. We show that by ourselves.
    fn look_of_link(&self, mut look: Look, link: Option<&str>) -> Look {
        let theme = self.model.get_theme();
        let usual = Color::Theme(10, 0.).to_rgb(&theme).to_lowercase();
        look.remove(Attribute::Underline);
        if look
            .get(Attribute::Color)
            .is_some_and(|color| color == usual || LINK_COLORS.contains(&color))
        {
            look.remove(Attribute::Color);
        }
        if let Some(link) = link {
            look.set(Attribute::Link, link);
        }
        look
    }

    fn conditions(&mut self, size: (u32, u32)) -> Vec<Condition> {
        let left = &mut self.left;
        conditions(self.model, self.worksheet, self.plain, size, left)
    }

    fn format(&self, style: i32) -> Option<String> {
        let style = self.model.workbook.styles.get_style(style).ok()?;
        Some(style.num_fmt)
    }

    /// What was typed in a cell. `None` for a result of another one.
    fn input(&self, row: i32, column: i32, cell: &Cell) -> Option<Input> {
        Some(match cell {
            Cell::EmptyCell { .. } | Cell::SpillCell { .. } => return None,
            Cell::BooleanCell { v, .. } => Input::Boolean(*v),
            Cell::NumberCell { v, s } => {
                let format = self.format(*s).filter(|format| is_date_format(format));
                let is_day = format.is_some() && *v > 0.;
                // Those files count the days from 1904.
                let days = if self.is_1904 && is_day { 1462. } else { 0. };
                Input::Number(*v + days, format)
            }
            Cell::ErrorCell { ei, .. } => Input::Error(ei.to_string()),
            Cell::SharedString { si, .. } => {
                let text = self.model.workbook.shared_strings.get(*si as usize);
                Input::Text(text.cloned().unwrap_or_default())
            }
            Cell::CellFormula { .. } | Cell::ArrayFormula { .. } => {
                Input::Formula(self.formula(row, column)?)
            }
        })
    }

    /// Puts what some of its words have in the text of a cell, and what they all have in its look.
    fn read_words(&self, at: (i32, i32), input: &mut Input, look: &mut Look) {
        let (Some(looks), Input::Text(text)) = (self.extras.word_looks.get(&at), &*input) else {
            return;
        };
        let of_cell = look.emphasis();
        let runs = looks.runs.iter().filter(|(range, _)| {
            let words = text.get(range.clone());
            words.is_some_and(|words| !words.trim().is_empty())
        });
        let runs: Vec<_> = runs
            .map(|(range, own)| {
                let own = own.map(|own| {
                    let ones = [
                        (own.script == Script::Superscript, Emphasis::SUPERSCRIPT),
                        (own.script == Script::Subscript, Emphasis::SUBSCRIPT),
                        (own.code, Emphasis::CODE),
                        (own.bold, Emphasis::BOLD),
                        (own.italic, Emphasis::ITALIC),
                        // A link has a line of its own.
                        (
                            own.underline && !self.links.contains_key(&(at.0 as u32, at.1 as u32)),
                            Emphasis::UNDERLINE,
                        ),
                        (own.strike, Emphasis::STRIKE),
                    ];
                    let ones = ones.into_iter().filter(|(is_on, _)| *is_on);
                    ones.fold(Emphasis::NONE, |all, (_, one)| all | one)
                });
                (range.clone(), own.unwrap_or(of_cell))
            })
            .collect();
        if runs.is_empty()
            || looks
                .runs
                .last()
                .is_none_or(|(range, _)| range.end != text.len())
        {
            return;
        }
        let all = runs.iter().fold(Emphasis::ALL, |all, (_, one)| all & *one);
        let runs: Vec<_> = runs
            .into_iter()
            .map(|(range, one)| (range, one - all))
            .collect();
        look.unmark(of_cell - all);
        Attribute::of_words(all - of_cell).for_each(|attribute| look.set(attribute, "yes"));
        look.mark(all & ONLY_MARKS);
        if let Some(marked) = Marked::new(text.clone(), &runs) {
            *input = Input::Marked(marked);
        }
    }

    fn formula(&self, row: i32, column: i32) -> Option<String> {
        let formula = self.model.get_cell_formula(self.sheet, row, column);
        let formula = formula.ok().flatten()?;
        Some(formula.strip_prefix('=').unwrap_or(&formula).into())
    }

    fn grid(&mut self) -> Grid {
        let worksheet = self.worksheet;
        let mut grid = Grid {
            name: worksheet.name.clone(),
            plain: !worksheet.show_grid_lines,
            ..Default::default()
        };
        let mut looks: HashMap<i32, Look> = HashMap::new();
        let mut of_cells: BTreeMap<(u32, u32), Look> = BTreeMap::new();
        // It goes as far as what lies on it.
        let ends = self.things.iter().filter_map(place);
        let ends = ends.flat_map(|(at, to)| [Some(at), to]).flatten();
        let (mut rows, mut columns) = ends.fold((1, 1), |(rows, columns), cells| {
            (rows.max(cells.last_row), columns.max(cells.last_column))
        });
        // The looks of whole columns and rows say nothing about where it ends.
        let mut whole: HashSet<(bool, i32)> = HashSet::new();
        for (row, column, _) in worksheet.sheet_data.cells() {
            whole.extend((row == MAX_ROWS as i32).then_some((false, column)));
            whole.extend((column == MAX_COLUMNS as i32).then_some((true, row)));
        }
        let rows_with_look = worksheet.rows.iter().filter(|row| row.custom_format);
        let of_rows: HashMap<i32, i32> = rows_with_look.map(|row| (row.r, row.s)).collect();
        let is_whole = |row: i32, column: i32, style: i32| {
            let mut cols = worksheet.cols.iter();
            whole.contains(&(false, column))
                || whole.contains(&(true, row))
                || cols.any(|c| (c.min..=c.max).contains(&column) && c.style == Some(style))
                || of_rows.get(&row) == Some(&style)
        };
        for (row, column, cell) in worksheet.sheet_data.cells() {
            let look = looks
                .entry(cell.get_style())
                .or_insert_with(|| self.look_of_cell(cell.get_style()));
            let is_seen = |attribute: &Attribute| {
                let value = look.get(*attribute);
                value.is_some_and(|value| value != attribute.default())
            };
            let looks_seen = [
                Attribute::Fill,
                Attribute::Top,
                Attribute::Right,
                Attribute::Bottom,
                Attribute::Left,
            ];
            let mut input = self.input(row, column, &cell);
            let at = (row as u32, column as u32);
            if input.is_some()
                || matches!(*cell, Cell::SpillCell { .. })
                || (at.0 > rows || at.1 > columns)
                    && looks_seen.iter().any(is_seen)
                    && !is_whole(row, column, cell.get_style())
            {
                (rows, columns) = (rows.max(at.0), columns.max(at.1));
            }
            let mut look = match self.links.get(&at) {
                // A text that is an address is a link by itself.
                Some(link) => {
                    let is_same = matches!(&input, Some(Input::Text(text)) if text == link);
                    let link = (!is_same).then_some(link.as_str());
                    self.look_of_link(look.clone(), link)
                }
                None => look.clone(),
            };
            if let Some(input) = &mut input {
                self.read_words((row, column), input, &mut look);
            }
            of_cells.insert(at, look);
            let Some(input) = input else { continue };
            let is_covered = worksheet.merged_cells.iter().any(|merge| {
                merge.contains(row, column) && (merge.row, merge.column) != (row, column)
            });
            if is_covered || self.varied(at.0, at.1) {
                continue;
            }
            // It fills these cells, whatever it gives.
            if let Cell::ArrayFormula {
                r: (width, height),
                kind: ArrayKind::Cse,
                ..
            } = &*cell
                && (*width, *height) != (1, 1)
                && let Input::Formula(formula) = &input
            {
                let cells = Cells {
                    row: at.0,
                    column: at.1,
                    last_row: at.0 + *height as u32 - 1,
                    last_column: at.1 + *width as u32 - 1,
                };
                grid.arrays.push((cells, formula.clone()));
                continue;
            }
            let there = &mut grid.cells;
            if there.len() < row as usize {
                there.resize(row as usize, Vec::new());
            }
            let there = &mut there[row as usize - 1];
            if there.len() < column as usize {
                there.resize(column as usize, Input::Empty);
            }
            there[column as usize - 1] = input;
        }
        for table in &self.tables {
            rows = rows.max(table.last_row as u32);
            columns = columns.max(table.last_column as u32);
        }
        // An empty table is seen as well, but not down to the end of the sheet.
        for (_, cells) in self
            .excel_tables()
            .filter(|(_, cells)| cells.last_row < MAX_ROWS)
        {
            rows = rows.max(cells.last_row);
            columns = columns.max(cells.last_column);
        }
        of_cells.retain(|(row, column), _| *row <= rows && *column <= columns);
        grid.rows = rows;
        grid.columns = columns;
        // No line says some marks.
        for (at, look) in &mut of_cells {
            let marks = look.marks() & ONLY_MARKS;
            look.unmark(marks);
            let row = grid.cells.get(at.0 as usize - 1);
            let input = row.and_then(|row| row.get(at.1 as usize - 1));
            if !marks.is_none() && input.is_some_and(has_words) {
                grid.marks.insert(*at, marks);
            }
        }
        self.add_table_looks(&mut of_cells, (rows, columns));
        if self.extras.is_protected {
            let styles = &self.model.workbook.styles.cell_xfs;
            for row in 1..=rows {
                for column in 1..=columns {
                    let style = worksheet.get_style(row as i32, column as i32);
                    let style = styles.get(style as usize);
                    if style.is_none_or(|style| !style.apply_protection) {
                        let look = of_cells.entry((row, column)).or_default();
                        look.set(Attribute::Lock, "yes");
                    }
                }
            }
        }
        let filters = self.filters(rows);
        self.add_looks(&mut grid, &of_cells, &filters);
        for found in &filters {
            grid.rules.push(Rule {
                of: Area::Cells(found.cells),
                look: hiding(),
                when: found
                    .filter
                    .formula(&Among::in_cells(found.column, found.cells)),
            });
        }
        for condition in self.conditions((rows, columns)) {
            for area in &condition.areas {
                let look = condition.look.clone();
                let cells = area.within(rows, columns);
                match cells.and_then(|cells| condition.when_at(cells)) {
                    Some(when) => grid.rules.push(Rule {
                        of: *area,
                        look,
                        when,
                    }),
                    None => grid.looks.push((*area, look)),
                }
            }
        }
        self.add_limits(&mut grid);

        if worksheet.frozen_rows > 0 || worksheet.frozen_columns > 0 {
            let cell = (
                worksheet.frozen_rows as u32 + 1,
                worksheet.frozen_columns as u32 + 1,
            );
            grid.freeze = Some(cell);
        }
        grid.paper = self.paper();
        for table in &self.tables {
            let input = |cell: Option<(u32, i32, i32)>| {
                let (_, row, column) = cell.filter(|(sheet, _, _)| *sheet == self.sheet)?;
                Some(Cells::cell(row as u32, column as u32).to_string())
            };
            grid.varies.push(Vary {
                cells: Cells {
                    row: table.row as u32,
                    column: table.column as u32,
                    last_row: table.last_row as u32,
                    last_column: table.last_column as u32,
                },
                across: input(table.across),
                down: input(table.down),
            });
        }
        let loops: BTreeMap<(u32, u32), Option<f64>> = self.loops.iter().copied().collect();
        grid.loops = rectangles(loops);
        grid.names = std::mem::take(&mut self.names);
        grid.things = std::mem::take(&mut self.things);
        grid
    }

    /// How the sheet goes on paper. That it is upright is what every file says.
    fn paper(&self) -> Paper {
        let paper = &self.extras.paper;
        let names = self.model.workbook.defined_names.iter();
        let mut own = names.filter(|name| {
            name.name.eq_ignore_ascii_case(PRINT_AREA)
                && name.sheet_id == Some(self.worksheet.sheet_id)
        });
        let formula = own.next().map(|name| pieces(&name.formula));
        let areas = formula.iter().flatten().filter_map(|piece| match piece {
            Piece::Reference { cells, .. } => Area::parse(cells),
            _ => None,
        });
        // Of several, what is around them.
        let area = areas.reduce(|one, other| match (one, other) {
            (Area::Cells(one), Area::Cells(other)) => Area::Cells(Cells {
                row: one.row.min(other.row),
                column: one.column.min(other.column),
                last_row: one.last_row.max(other.last_row),
                last_column: one.last_column.max(other.last_column),
            }),
            _ => one,
        });
        let fit = match paper.fit {
            Some((1, 1)) => Some(Fit::Page),
            Some((1, _)) => Some(Fit::Width),
            _ => None,
        };
        let is_said = |is_landscape: &bool| *is_landscape || fit.is_some();
        Paper {
            area,
            fit,
            is_landscape: paper.is_landscape.filter(is_said),
            rows: paper.rows.iter().copied().collect(),
            columns: paper.columns.iter().copied().collect(),
            letters: paper.letters,
        }
    }

    /// A cell of a sensitivity table, which holds no more than its result.
    fn varied(&self, row: u32, column: u32) -> bool {
        self.tables.iter().any(|table| {
            (table.row..=table.last_row).contains(&(row as i32))
                && (table.column..=table.last_column).contains(&(column as i32))
        })
    }

    /// Those of the sheet and of its tables, where they say which rows are hidden.
    fn filters(&self, last: u32) -> Vec<Found> {
        let of_tables = self.excel_tables();
        let of_tables = of_tables.filter_map(|(table, _)| table.auto_filter.as_ref());
        let all = self.worksheet.auto_filter.iter().chain(of_tables);
        let found = all.filter_map(|from| found(self.model, self.sheet, from, last, self.is_1904));
        found.flatten().collect()
    }

    /// The tables of Excel in this sheet, and their cells.
    fn excel_tables(&self) -> impl Iterator<Item = (&ExcelTable, Cells)> {
        let tables = self.model.workbook.tables.values();
        let here = tables.filter(|table| table.sheet_name == self.worksheet.name);
        here.filter_map(|table| Some((table, Cells::parse(&table.reference)?)))
    }

    /// What a table of Excel has around it and by its style goes to its cells, where they have
    /// nothing themselves.
    fn add_table_looks(
        &self,
        of_cells: &mut BTreeMap<(u32, u32), Look>,
        (rows, columns): (u32, u32),
    ) {
        let theme = self.model.get_theme();
        let hidden = self.worksheet.rows.iter().filter(|row| row.hidden);
        let hidden = hidden.map(|row| row.r as u32);
        for (table, all) in self.excel_tables() {
            let style_of =
                |(row, column): (u32, u32)| self.worksheet.get_style(row as i32, column as i32);
            let mut put = |cell: (u32, u32), attribute: Attribute, value: &str| {
                if cell.0 > rows || cell.1 > columns {
                    return;
                }
                let is_line =
                    |look: &Look, side| look.get(side).or(look.get(Attribute::Border)).is_some();
                // The line between two cells can be of either.
                let other = match attribute {
                    Attribute::Bottom => Some(((cell.0 + 1, cell.1), Attribute::Top)),
                    Attribute::Right => Some(((cell.0, cell.1 + 1), Attribute::Left)),
                    _ => None,
                };
                let is_other = other.is_some_and(|(cell, side)| {
                    of_cells.get(&cell).is_some_and(|look| is_line(look, side))
                });
                let own = of_cells
                    .entry(cell)
                    .or_insert_with(|| self.look_of_cell(style_of(cell)));
                let has_own = match attribute {
                    Attribute::Fill => self.own_colors(style_of(cell)).0,
                    Attribute::Color => {
                        self.own_colors(style_of(cell)).1 || self.links.contains_key(&cell)
                    }
                    Attribute::Bold => own.has(attribute),
                    side => is_line(own, side) || is_other,
                };
                if !has_own {
                    own.set(attribute, value);
                }
            };
            if let Some(line) = table.border_dxf_id {
                let frame = look(self.model, line, self.plain);
                let line = |side| frame.get(side).or(frame.get(Attribute::Border));
                for column in all.column..=all.last_column {
                    for (row, side) in
                        [(all.row, Attribute::Top), (all.last_row, Attribute::Bottom)]
                    {
                        line(side).inspect(|line| put((row, column), side, line));
                    }
                }
                for row in all.row..=all.last_row {
                    for (column, side) in [
                        (all.column, Attribute::Left),
                        (all.last_column, Attribute::Right),
                    ] {
                        line(side).inspect(|line| put((row, column), side, line));
                    }
                }
            }
            let about = &table.style_info;
            let styled = table_styles::Table {
                style: about.name.as_deref().unwrap_or_default(),
                rows: all.last_row - all.row + 1,
                columns: all.last_column - all.column + 1,
                has_header: table.header_row_count > 0,
                has_total: table.totals_row_count > 0,
                has_first: about.show_first_column,
                has_last: about.show_last_column,
                has_row_bands: about.show_row_stripes,
                has_column_bands: about.show_column_stripes,
                hidden: hidden
                    .clone()
                    .filter_map(|row| (row + 1).checked_sub(all.row))
                    .collect(),
            };
            for ((row, column), look) in table_styles::looks(&styled, &theme) {
                for (attribute, value) in look.iter() {
                    put(
                        (all.row + row - 1, all.column + column - 1),
                        attribute,
                        value,
                    );
                }
            }
        }
    }

    /// Whether a style has a fill and a color of its letters, also where they are white and black,
    /// which `look` does not say.
    fn own_colors(&self, style: i32) -> (bool, bool) {
        let styles = &self.model.workbook.styles;
        let usual = styles.cell_style_xfs.first();
        let usual = usual.and_then(|usual| styles.fonts.get(usual.font_id as usize));
        styles.get_style(style).map_or((false, false), |style| {
            let has_ink = usual.is_some_and(|usual| style.font.color != usual.color);
            (style.fill.color.is_some(), has_ink)
        })
    }

    fn add_looks(
        &mut self,
        grid: &mut Grid,
        of_cells: &BTreeMap<(u32, u32), Look>,
        filters: &[Found],
    ) {
        let worksheet = self.worksheet;
        let mut of_columns = vec![Look::default(); grid.columns as usize];
        for col in &worksheet.cols {
            let mut look = col
                .style
                .map_or_else(Look::default, |style| self.look(style));
            put_width(&mut look, col);
            outline(&mut look, col.outline.level, col.outline.folded, col.hidden);
            for column in col.min.max(1)..=col.max.min(grid.columns as i32) {
                of_columns[column as usize - 1] = look.clone();
            }
        }
        let mut of_rows: BTreeMap<u32, Look> = BTreeMap::new();
        for row in &worksheet.rows {
            if row.r < 1 || row.r > grid.rows as i32 {
                continue;
            }
            let mut look = if row.custom_format {
                self.look(row.s)
            } else {
                Look::default()
            };
            if row.custom_height && row.height > 0. {
                let height = (row.height * ROW_HEIGHT_FACTOR).round();
                look.set(Attribute::Height, &height.to_string());
            }
            let is_in =
                |found: &Found| (found.cells.row..=found.cells.last_row).contains(&(row.r as u32));
            let hidden = row.hidden && !filters.iter().any(is_in);
            outline(&mut look, row.outline.level, row.outline.folded, hidden);
            if !look.is_empty() {
                of_rows.insert(row.r as u32, look);
            }
        }
        grid.looks = Looks {
            rows: grid.rows,
            columns: grid.columns,
            of_columns: &of_columns,
            of_rows: &of_rows,
            of_cells,
        }
        .lines();
        // What the lines so far say of the format of their cells, and of what they hold.
        let mut said: Vec<(Cells, bool, Option<Holds>)> = Vec::new();
        // One cell gets marks around its words, and several of them one line.
        for (area, look) in &mut grid.looks {
            if let Some(format) = look.get(Attribute::Format).map(str::to_owned)
                && let Some(cells) = area.within(grid.rows, grid.columns)
            {
                let kind = match Holds::of_format(&format) {
                    kind @ (Holds::Money(_) | Holds::Percent) => kind,
                    _ => Holds::Text,
                };
                let below = said.iter().filter(|(other, ..)| other.intersects(&cells));
                let (has_format, has_other) = below.fold(
                    (false, false),
                    |(has_format, has_other), (_, format, holds)| {
                        let is_other = holds.is_some_and(|holds| holds != kind);
                        (has_format || *format, has_other || is_other)
                    },
                );
                // The format of money and percent as we write it says no more than that.
                let is_usual =
                    kind != Holds::Text && kind.format(true, None).as_deref() == Some(&*format);
                if is_usual || has_other {
                    look.set_kind(kind);
                }
                if is_usual || format == "none" {
                    // The one of the row or the column would show in its place.
                    if has_format {
                        look.set(Attribute::Format, "none");
                    } else {
                        look.remove(Attribute::Format);
                    }
                }
                let says = look
                    .get(Attribute::Format)
                    .is_some_and(|format| format != "none");
                let holds = look.get(Attribute::Type).is_some().then_some(kind);
                if says || holds.is_some() {
                    said.push((cells, says, holds));
                }
            }
            let Area::Cells(cells) = area else { continue };
            let row = grid.cells.get(cells.row as usize - 1);
            let input = row.and_then(|row| row.get(cells.column as usize - 1));
            let has_words = input.is_some_and(has_words);
            let marks = look.emphasis();
            if cells.is_single() && has_words && !marks.is_none() {
                look.unmark(marks);
                *grid.marks.entry((cells.row, cells.column)).or_default() |= marks;
            }
        }
        grid.looks.retain(|(_, look)| !look.is_empty());
        for merge in &worksheet.merged_cells {
            let cells = Cells {
                row: merge.row as u32,
                column: merge.column as u32,
                last_row: (merge.last_row() as u32).min(grid.rows),
                last_column: (merge.last_column() as u32).min(grid.columns),
            };
            let mut look = Look::default();
            look.set(Attribute::Merge, "yes");
            let is_there = cells.row <= cells.last_row && cells.column <= cells.last_column;
            if is_there && !cells.is_single() {
                grid.looks.push((Area::Cells(cells), look));
            }
        }
        let mut choices: Vec<_> = self.extras.choices.iter().collect();
        choices.sort_by_key(|choices| choices.ranges.iter().min().copied());
        for choices in choices {
            let Some(list) = list_of(&choices.list) else {
                self.lost_lists += 1;
                continue;
            };
            for (row, column, last_row, last_column) in &choices.ranges {
                let cells = Cells {
                    row: *row as u32,
                    column: *column as u32,
                    last_row: (*last_row as u32).min(grid.rows),
                    last_column: (*last_column as u32).min(grid.columns),
                };
                if cells.row > cells.last_row || cells.column > cells.last_column {
                    continue;
                }
                let mut look = Look::default();
                look.set(Attribute::Choice, &list);
                grid.looks.push((Area::Cells(cells), look));
            }
        }
    }

    fn add_limits(&mut self, grid: &mut Grid) {
        for limit in &self.extras.limits {
            let corner =
                |side: fn(&(i32, i32, i32, i32)) -> i32| limit.ranges.iter().map(side).min();
            let Some((row, column)) = corner(|range| range.0).zip(corner(|range| range.1)) else {
                continue;
            };
            let first = Cells::cell(row as u32, column as u32);
            for (row, column, last_row, last_column) in &limit.ranges {
                let mut cells = Cells {
                    row: *row as u32,
                    column: *column as u32,
                    last_row: (*last_row as u32).min(grid.rows),
                    last_column: (*last_column as u32).min(grid.columns),
                };
                let is_text = |cells: Cells| {
                    let row = grid.cells.get(cells.row as usize - 1);
                    let input = row.and_then(|row| row.get(cells.column as usize - 1));
                    matches!(input, Some(Input::Text(_) | Input::Marked(_)))
                };
                // A whole column is given with its heading.
                let is_of_numbers = !["custom", "textLength"].contains(&&*limit.kind);
                if cells.row == 1 && cells.last_row > 1 && is_of_numbers && is_text(cells) {
                    cells.row = 2;
                }
                if cells.row > cells.last_row || cells.column > cells.last_column {
                    continue;
                }
                let name = cells.to_string();
                let bound = |formula: &str| of_all(formula, first, cells);
                match check_of(limit, &name, self.is_1904, bound) {
                    Some(check) => {
                        grid.checks.push(check);
                        self.limits += 1;
                    }
                    None => {
                        let sheet = quote(&self.worksheet.name);
                        self.left.limits.push(format!("{sheet}!{name}"));
                    }
                }
            }
        }
    }

    /// The looks with a condition and the limits of a table. Nothing if they are
    /// not of whole columns.
    fn add_rules(&mut self, table: &mut Table, excel: &ExcelTable, last: Cells) -> Option<()> {
        let is_whole = |cells: Cells| cells.row <= 2 && cells.last_row >= last.last_row;
        for condition in self.conditions((last.last_row, last.last_column)) {
            for area in &condition.areas {
                let cells = area.within(last.last_row, last.last_column)?;
                if !is_whole(cells) {
                    return None;
                }
                let columns = cells.column..=cells.last_column;
                let look = condition.look.clone();
                if condition.when.is_none() {
                    // Each column has colours of its own here.
                    if cells.column != cells.last_column {
                        return None;
                    }
                    let column = table.columns.get_mut(cells.column as usize - 1)?;
                    column
                        .look
                        .set(Attribute::Scale, look.get(Attribute::Scale)?);
                    continue;
                }
                let whens = columns.clone().map(|column| {
                    let when = condition.when_at(Cells::cell(2, column))?;
                    self.of_columns(excel, &when)
                });
                let whens = whens.collect::<Option<Vec<_>>>()?;
                let is_record = whens.len() > 1
                    && whens.len() == table.columns.len()
                    && whens.iter().all(|when| *when == whens[0]);
                if is_record {
                    let when = whens[0].clone();
                    let of = None;
                    table.rules.push(Rule { of, look, when });
                    continue;
                }
                for (column, when) in columns.zip(whens) {
                    let of = Some(table.columns.get(column as usize - 1)?.name.clone());
                    let look = look.clone();
                    table.rules.push(Rule { of, look, when });
                }
            }
        }
        for limit in &self.extras.limits {
            let first = limit.ranges.iter().map(|range| range.0).min();
            let first = first.zip(limit.ranges.iter().map(|range| range.1).min());
            for (row, column, last_row, last_column) in &limit.ranges {
                let cells = Cells {
                    row: *row as u32,
                    column: *column as u32,
                    last_row: *last_row as u32,
                    last_column: (*last_column as u32).min(last.last_column),
                };
                if !is_whole(cells) {
                    return None;
                }
                let first = first.map(|(row, column)| Cells::cell(row as u32, column as u32))?;
                for column in cells.column..=cells.last_column {
                    let one = Cells {
                        column,
                        last_column: column,
                        ..cells
                    };
                    if limit.kind == "custom"
                        && limit.first.trim_start_matches('=') == formula_of_key(one)
                        && !table.columns.iter().any(|c| c.look.has(Attribute::Key))
                    {
                        let column = table.columns.get_mut(column as usize - 1)?;
                        column.look.set(Attribute::Key, "yes");
                        continue;
                    }
                    let name = format!("[{}]", table.columns.get(column as usize - 1)?.name);
                    let bound = |formula: &str| {
                        let formula = formula_at(formula, first, Cells::cell(2, column));
                        self.of_columns(excel, &formula)
                    };
                    match check_of(limit, &name, self.is_1904, bound) {
                        Some(check) => {
                            table.checks.push(check);
                            self.limits += 1;
                        }
                        None => {
                            let sheet = quote(&self.worksheet.name);
                            self.left.limits.push(format!("{sheet}{name}"));
                        }
                    }
                }
            }
        }
        Some(())
    }

    /// The sheet as a table, if there is nothing but a table in it whose columns
    /// each hold one kind of thing.
    fn table(&mut self) -> Option<Table> {
        let worksheet = self.worksheet;
        let model = self.model;
        let mut tables = model.workbook.tables.values();
        let excel = tables.find(|table| table.sheet_name == worksheet.name);
        let source = self.source.take();
        let excel = excel.or(source.as_ref())?;
        // Things lie on a grid.
        let is_simple = self.things.is_empty()
            && self.names.is_empty()
            && self.loops.is_empty()
            && !self.extras.is_protected
            && self.tables.is_empty()
            && worksheet.merged_cells.is_empty()
            && excel.header_row_count == 1
            && excel.totals_row_count <= 1;
        let Some(Area::Cells(cells)) = Area::parse(&excel.reference) else {
            return None;
        };
        let last_row = cells.last_row.checked_sub(excel.totals_row_count)?;
        if !is_simple || (cells.row, cells.column) != (1, 1) || last_row < 2 {
            return None;
        }
        let mut table = Table {
            name: worksheet.name.clone(),
            records: vec![Vec::new(); last_row as usize - 1],
            ..Default::default()
        };
        table.look = self.table_look(excel);
        let is_inside = worksheet.sheet_data.cells().all(|(row, column, cell)| {
            cells.contains(row as u32, column as u32) || matches!(*cell, Cell::EmptyCell { .. })
        });
        if !is_inside {
            return None;
        }
        for column in 1..=cells.last_column {
            self.add_column(&mut table, excel, column, last_row)?;
            if last_row < cells.last_row
                && let Some(total) = self.total(last_row + 1, column)?
            {
                table.columns.last_mut()?.look.set(Attribute::Total, total);
            }
        }
        for choices in &self.extras.choices {
            let list = list_of(&choices.list)?;
            for (row, column, last, last_column) in &choices.ranges {
                if (*row, *last) != (2, last_row as i32) {
                    return None;
                }
                for column in *column..=*last_column {
                    let column = table.columns.get_mut(column as usize - 1)?;
                    column.look.set(Attribute::Choice, &list);
                }
            }
        }
        let last = Cells { last_row, ..cells };
        self.add_rules(&mut table, excel, last)?;
        for found in self.filters(last_row) {
            let column = &table.columns.get(found.column as usize - 1)?.name;
            let among = Among::in_table(&table.name, column);
            table.rules.push(Rule {
                of: None,
                look: hiding(),
                when: found.filter.formula(&among),
            });
        }
        Some(table)
    }

    /// The colors of a table. Some have only those of the names of its columns.
    fn table_look(&self, excel: &ExcelTable) -> Look {
        let about = &excel.style_info;
        let name = about.name.as_deref().unwrap_or_default();
        let own = self.table_styles.iter().find(|style| style.name == name);
        let [head, bands] = match own {
            Some(own) => ["headerRow", "secondRowStripe"].map(|part| {
                let mut parts = own.parts.iter();
                let (_, id) = parts.find(|(kind, _)| kind == part)?;
                let look = look(self.model, *id, self.plain);
                look.get(Attribute::Fill).map(str::to_string)
            }),
            None => table_styles::colors(name, &self.model.get_theme()),
        };
        let bands = bands.filter(|_| about.show_row_stripes);
        let mut look = Look::default();
        for (attribute, color) in [(Attribute::Head, head), (Attribute::Bands, bands)] {
            color.inspect(|color| look.set(attribute, color));
        }
        look
    }

    /// What a cell in the last row of a table adds up, or none for a word there.
    fn total(&self, row: u32, column: u32) -> Option<Option<&'static str>> {
        let Some(formula) = self.formula(row as i32, column as i32) else {
            return Some(None);
        };
        let name = column_name(column);
        let (function, cells) = formula.strip_prefix("SUBTOTAL(")?.split_once(',')?;
        let own = format!("{name}2:{name}{})", row - 1);
        if cells.replace('$', "") != own {
            return None;
        }
        Some(Some(match function.trim() {
            "9" | "109" => "sum",
            "1" | "101" => "average",
            "3" | "103" => "count",
            "4" | "104" => "max",
            "5" | "105" => "min",
            _ => return None,
        }))
    }

    fn add_column(
        &self,
        table: &mut Table,
        excel: &ExcelTable,
        column: u32,
        last_row: u32,
    ) -> Option<()> {
        let data = &self.worksheet.sheet_data;
        let name = excel
            .columns
            .get(column as usize - 1)?
            .name
            .trim()
            .to_string();
        check_name(&name).ok()?;
        let is_there = |c: &Column| c.name.to_lowercase() == name.to_lowercase();
        if table.columns.iter().any(is_there) {
            return None;
        }
        // Of no cell, or of them all.
        let link = self.links.get(&(2, column));
        if self.links.contains_key(&(1, column)) {
            return None;
        }
        let mut kinds: HashSet<&str> = HashSet::new();
        let mut looks: Vec<Look> = Vec::new();
        let mut formulas: Vec<Option<&StoredFormula>> = Vec::new();
        let mut inputs = Vec::new();
        // What the words of all cells have is of the column, and the rest is of each cell.
        let (mut all, mut of_words) = (Emphasis::ALL, Vec::new());
        let mut has_empty = Emphasis::NONE;
        for row in 2..=last_row {
            let cell = data.cell(row as i32, column as i32).unwrap_or_default();
            let mut look = self.look_of_cell(cell.get_style());
            let input = self.input(row as i32, column as i32, &cell);
            let mut input = input.unwrap_or(Input::Empty);
            if let Some(there) = self.links.get(&(row, column)) {
                let is_text = matches!(&input, Input::Text(text) if text == there);
                look = self.look_of_link(look, (!is_text).then_some(there));
            } else if link.is_some() && input != Input::Empty {
                return None;
            }
            self.read_words((row as i32, column as i32), &mut input, &mut look);
            if input != Input::Empty {
                let emphasis = look.emphasis();
                all = all & emphasis;
                of_words.push((row - 1, emphasis));
            } else {
                has_empty |= look.emphasis();
            }
            look.unmark(Emphasis::ALL);
            if !looks.contains(&look) {
                looks.push(look);
            }
            formulas.push(match &*cell {
                Cell::CellFormula { f, .. } => self.worksheet.shared_formulas.get(*f as usize),
                Cell::ArrayFormula { .. } => return None,
                _ => None,
            });
            match &input {
                Input::Number(_, None) => _ = kinds.insert("number"),
                Input::Number(_, Some(_)) => _ = kinds.insert("date"),
                Input::Boolean(_) => _ = kinds.insert("yesno"),
                Input::Text(_) | Input::Marked(_) => _ = kinds.insert("text"),
                Input::Error(_) => return None,
                Input::Formula(_) | Input::Empty => {}
            }
            inputs.push(input);
        }
        let [look] = &looks[..] else { return None };
        let mut look = look.clone();
        if of_words.is_empty() {
            all = has_empty;
        }
        // No line of the column says the others.
        all = all - ONLY_MARKS;
        Attribute::of_words(all).for_each(|attribute| look.set(attribute, "yes"));
        let formula = match &formulas[..] {
            [None, ..] if formulas.iter().all(Option::is_none) => {
                if kinds.len() > 1 {
                    return None;
                }
                match kinds.into_iter().next() {
                    Some("number" | "date") => {
                        let format = look.get(Attribute::Format);
                        look.set_kind(format.map_or(Holds::Number, Holds::of_format));
                    }
                    Some("yesno") => look.set_kind(Holds::YesNo),
                    _ => {}
                }
                None
            }
            [first, rest @ ..] if rest.iter().all(|formula| formula == first) => {
                Some(self.of_columns(excel, &self.formula(2, column as i32)?)?)
            }
            _ => return None,
        };
        // A number may say no more than that it has some format.
        if let Some(format) = look.get(Attribute::Format).filter(|_| formula.is_some()) {
            let kind = Holds::of_format(format);
            if kind.format(true, None).as_deref() == Some(format) {
                look.set_kind(kind);
            }
        }
        of_words.retain(|(_, emphasis)| *emphasis != all);
        if formula.is_some() && !of_words.is_empty() {
            return None;
        }
        if formula.is_none() {
            let place = table.records[0].len() as u32 + 1;
            let marks = of_words.iter();
            let marks = marks.map(|(record, emphasis)| ((*record, place), *emphasis - all));
            table.marks.extend(marks);
            for (record, input) in table.records.iter_mut().zip(inputs) {
                record.push(input);
            }
        }
        let mut cols = self.worksheet.cols.iter();
        if let Some(col) = cols.find(|col| (col.min..=col.max).contains(&(column as i32))) {
            put_width(&mut look, col);
            if col.hidden {
                look.set(Attribute::Hidden, "yes");
            }
        }
        let mut column = Column {
            name,
            look,
            formula,
            question: None,
        };
        // Its kind may say as much by itself.
        if let Some(format) = column.look.remove(Attribute::Format)
            && !column.kind().has_format(&format)
        {
            column.look.set(Attribute::Format, &format);
        }
        table.columns.push(column);
        Some(())
    }

    /// The formula of the first record, with the names of the columns in the
    /// place of its cells.
    fn of_columns(&self, excel: &ExcelTable, formula: &str) -> Option<String> {
        let all = Cells::parse(&excel.reference)?;
        let last_row = all.last_row - excel.totals_row_count;
        let name = |column: u32| {
            let column = excel.columns.get(column as usize - 1)?;
            Some(format!("[{}]", column.name.trim()))
        };
        // `A$2`, which is always that record.
        let is_fixed = |side: &str| side.rfind('$').is_some_and(|index| index > 0);
        let mut text = String::new();
        for piece in pieces(formula) {
            if let Piece::Reference { sheet, cells: said } = piece {
                let own = sheet.is_none_or(|sheet| {
                    unquote(sheet).to_lowercase() == self.worksheet.name.to_lowercase()
                });
                if own {
                    let fixed = said.split(':').filter(|side| is_fixed(side)).count();
                    let area = Area::parse(&said.replace('$', ""))?;
                    // Its heading does not count, but its total does.
                    let is_open = matches!(area, Area::Columns { .. })
                        && said.matches('$').count() == 2
                        && all.last_row == last_row;
                    let cells = area.within(all.last_row, all.last_column)?;
                    if cells.is_single() && cells.row == 2 && fixed == 0 {
                        text += &name(cells.column)?;
                    } else if is_open || (cells.row, cells.last_row, fixed) == (2, last_row, 2) {
                        text += &quote(&self.worksheet.name);
                        let (first, last) = (name(cells.column)?, name(cells.last_column)?);
                        text += &match first == last {
                            true => first,
                            false => format!("[{first}:{last}]"),
                        };
                    } else {
                        return None;
                    }
                    continue;
                }
                // Each record reads another row there, which a table cannot say.
                let moves = |side: &str| side.contains(|c: char| c.is_ascii_digit());
                if said.split(':').any(|side| moves(side) && !is_fixed(side)) {
                    return None;
                }
            }
            text += &piece.to_string();
        }
        Some(text)
    }
}

/// The formula of a limit for cells, each with its own: what is one cell for the
/// first of them is as many as there are.
fn of_all(formula: &str, first: Cells, cells: Cells) -> Option<String> {
    let start = formula_at(formula, first, Cells::cell(cells.row, cells.column));
    let end = Cells::cell(cells.last_row, cells.last_column);
    let end = formula_at(formula, first, end);
    if start == end {
        return Some(start);
    }
    let (from, to) = (pieces(&start), pieces(&end));
    match (&from[..], &to[..]) {
        ([Piece::Reference { cells, .. }], [Piece::Reference { cells: last, .. }])
            if !cells.contains(':') =>
        {
            Some(format!("{start}:{last}"))
        }
        _ => None,
    }
}

/// What a filter does.
fn hiding() -> Look {
    let mut look = Look::default();
    look.set(Attribute::Hidden, "yes");
    look
}

fn outline(look: &mut Look, level: u8, folded: bool, hidden: bool) {
    if level > 0 {
        look.set(Attribute::Level, &level.to_string());
    }
    if folded {
        look.set(Attribute::Folded, "yes");
    } else if hidden {
        look.set(Attribute::Hidden, "yes");
    }
}

/// A column of a table whose list is the column of another table that names each record says that
/// it names those records.
fn relate(sections: &mut [Section], sheets: &[String]) {
    let mut related = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        let Section::Table(table) = section else {
            continue;
        };
        for (place, column) in table.columns.iter().enumerate() {
            let there = column.look.get(Attribute::Choice).and_then(|list| {
                let formula = list.strip_prefix('=')?;
                let [
                    Piece::Reference {
                        sheet: Some(sheet),
                        cells,
                    },
                ] = pieces(formula)[..]
                else {
                    return None;
                };
                let sheet = unquote(sheet).to_lowercase();
                let there = sheets
                    .iter()
                    .position(|name| name.to_lowercase() == sheet)?;
                let Some(Section::Table(other)) = sections.get(there) else {
                    return None;
                };
                let Some(Area::Cells(cells)) = Area::parse(&cells.replace('$', "")) else {
                    return None;
                };
                let key = cells.column as usize - 1;
                let is_whole = cells.column == cells.last_column
                    && (cells.row, cells.last_row) == (2, other.records.len() as u32 + 1);
                let is_key = other.columns.get(key)?.look.has(Attribute::Key);
                let names = names_in(other, key)?;
                let mut seen = HashSet::new();
                let is_each = names.iter().all(|name| {
                    let name = name.as_ref();
                    name.is_some_and(|name| seen.insert(name.clone()))
                });
                let mut used = names_in(table, place)?.into_iter().flatten();
                (is_whole && is_key && is_each && used.all(|name| seen.contains(&name)))
                    .then(|| other.name.clone())
            });
            if let Some(there) = there {
                related.push((index, place, there));
            }
        }
    }
    for (index, place, there) in related {
        if let Section::Table(table) = &mut sections[index] {
            let look = &mut table.columns[place].look;
            look.remove(Attribute::Choice);
            look.set(Attribute::In, &there);
        }
    }
}

/// `Sellers!$C$2:$C$9` is `Sellers[Shares]` where that is all there is in the column, as Excel
/// has it, so that a formula reads the next record too.
fn name_columns(sections: &mut [Section], sheets: &[String]) {
    struct Whole {
        name: String,
        columns: Vec<String>,
        last_row: u32,
    }
    let tables = sheets
        .iter()
        .zip(&*sections)
        .filter_map(|(sheet, section)| {
            let Section::Table(table) = section else {
                return None;
            };
            let columns = table.columns.iter().map(|column| column.name.clone());
            let whole = Whole {
                name: quote(&table.name),
                columns: columns.collect(),
                last_row: table.records.len() as u32 + 1,
            };
            Some((sheet.to_lowercase(), whole))
        });
    let tables: HashMap<String, Whole> = tables.collect();
    if tables.is_empty() {
        return;
    }
    let named = |sheet: &str, said: &str| {
        let table = tables.get(&unquote(sheet).to_lowercase())?;
        let cells = Cells::parse(&said.replace('$', ""))?;
        let is_whole = (cells.row, cells.last_row) == (2, table.last_row);
        // Any other one moves with its formula.
        let is_fixed = said.contains(':') && said.matches('$').count() == 4;
        if !is_whole || !is_fixed {
            return None;
        }
        let column = |column: u32| table.columns.get(column as usize - 1);
        let (first, last) = (column(cells.column)?, column(cells.last_column)?);
        Some(match first == last {
            true => format!("{}[{first}]", table.name),
            false => format!("{}[[{first}]:[{last}]]", table.name),
        })
    };
    let change = |formula: &mut String| {
        let pieces = pieces(formula).into_iter().map(|piece| match piece {
            Piece::Reference {
                sheet: Some(sheet),
                cells,
            } => named(sheet, cells).unwrap_or_else(|| piece.to_string()),
            piece => piece.to_string(),
        });
        *formula = pieces.collect();
    };
    for section in sections {
        match section {
            Section::Grid(grid) => {
                for input in grid.cells.iter_mut().flatten() {
                    if let Input::Formula(formula) = input {
                        change(formula);
                    }
                }
                let of_cells = grid.fills.iter_mut().chain(&mut grid.arrays);
                of_cells.for_each(|(_, formula)| change(formula));
                grid.names
                    .iter_mut()
                    .for_each(|(_, formula)| change(formula));
            }
            Section::Table(table) => {
                let formulas = table.columns.iter_mut();
                formulas
                    .flat_map(|column| &mut column.formula)
                    .for_each(change);
            }
            Section::Text(_) | Section::Report(_) | Section::Charts(_) | Section::Buttons(_) => {}
        }
    }
}

/// Whether there is nothing in the cells of a sheet, nor under what lies on them.
fn is_bare(grid: &Grid) -> bool {
    let mut cells = grid.cells.iter().flatten();
    cells.all(|cell| *cell == Input::Empty)
        && grid.names.is_empty()
        && grid
            .looks
            .iter()
            .all(|(_, look)| !look.has(Attribute::Fill))
}

/// What is written in a column, nothing for an empty cell, and none for one that is calculated.
fn names_in(table: &Table, column: usize) -> Option<Vec<Option<String>>> {
    let there = table.columns.get(column)?;
    if there.formula.is_some() {
        return None;
    }
    let before = table.columns[..column].iter();
    let place = before.filter(|column| column.formula.is_none()).count();
    let names = table.records.iter().map(|record| match record.get(place) {
        None | Some(Input::Empty) => None,
        Some(input) => Some(input.write().trim().to_lowercase()),
    });
    Some(names.collect())
}

fn put_width(look: &mut Look, col: &Col) {
    if col.custom_width && col.width > 0. {
        let width = (col.width * COLUMN_WIDTH_FACTOR).round();
        look.set(Attribute::Width, &width.min(2000.).to_string());
    }
}

/// `"Base,Upside"` or a reference, as we write them.
fn list_of(list: &str) -> Option<String> {
    let list = list.trim().trim_start_matches('=');
    if let Some(items) = list
        .strip_prefix('"')
        .and_then(|list| list.strip_suffix('"'))
    {
        let items = items
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty());
        let items: Vec<_> = items.collect();
        return (!items.is_empty()).then(|| items.join(", "));
    }
    let is_found = pieces(list)
        .iter()
        .any(|piece| !matches!(piece, Piece::Other(_)));
    (is_found && !list.contains("#REF!")).then(|| format!("={list}"))
}

fn comments(worksheet: &Worksheet, time: Option<&str>) -> Vec<Thread> {
    let mut threads = Vec::new();
    for comment in &worksheet.comments {
        let Some(Area::Cells(cells)) = Area::parse(&comment.cell_ref) else {
            continue;
        };
        // One with answers has a number in the place of the name.
        let author = comment.author_name.trim();
        let author = if author.starts_with("tc={") {
            ""
        } else {
            author
        };
        // Excel starts a note with who wrote it, and one with answers with some
        // lines for older programs.
        let text = comment.text.trim();
        let text = match text.strip_prefix("[Threaded comment]") {
            Some(rest) => rest.split_once("Comment:").map_or(rest, |(_, said)| said),
            None => text,
        }
        .trim();
        let text = text
            .strip_prefix(&format!("{author}:"))
            .unwrap_or(text)
            .trim();
        if text.is_empty() {
            continue;
        }
        let new = match time {
            Some(time) => Comment::at(author.into(), time.into(), text.into()),
            None => Comment::new(author.into(), text.into()),
        };
        let (Ok(comment), Ok(id)) = (new, comment_id()) else {
            continue;
        };
        threads.push(Thread {
            id,
            anchor: Anchor::Cells {
                section: worksheet.name.clone(),
                cells,
            },
            resolved: false,
            comments: vec![comment],
        });
    }
    threads
}

/// The sheet, the row and the column.
type Place = (usize, u32, u32);

fn formulas_mut(sheet: usize, section: &mut Section) -> impl Iterator<Item = (Place, &mut String)> {
    let cells = match section {
        Section::Grid(grid) => &mut grid.cells[..],
        _ => &mut [],
    };
    (1u32..).zip(cells).flat_map(move |(row, cells)| {
        (1u32..)
            .zip(cells)
            .filter_map(move |(column, input)| match input {
                Input::Formula(formula) => Some(((sheet, row, column), formula)),
                _ => None,
            })
    })
}

/// Whether there can be marks around what a cell holds.
fn has_words(input: &Input) -> bool {
    match input.as_text() {
        Some(text) => !text.trim().is_empty(),
        None => *input != Input::Empty,
    }
}

/// Where an `@` stands in a formula, outside of its texts and names.
fn marks(formula: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut quoted = None;
    let mut depth = 0;
    for (index, c) in formula.char_indices() {
        match (quoted, c) {
            (Some(quote), c) if c == quote => quoted = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quoted = Some(c),
            (None, '[') => depth += 1,
            (None, ']') => depth -= 1,
            (None, '@') if depth == 0 => found.push(index),
            _ => {}
        }
    }
    found
}

fn marked_formulas(sections: &[Section]) -> Vec<Place> {
    let mut found = Vec::new();
    for (sheet, section) in sections.iter().enumerate() {
        let Section::Grid(grid) = section else {
            continue;
        };
        for (row, cells) in (1u32..).zip(&grid.cells) {
            for (column, input) in (1u32..).zip(cells) {
                if matches!(input, Input::Formula(formula) if !marks(formula).is_empty()) {
                    found.push((sheet, row, column));
                }
            }
        }
    }
    found
}

fn without_marks(sections: &[Section], places: &[Place]) -> Vec<Section> {
    let places: HashSet<_> = places.iter().collect();
    let mut sections = sections.to_vec();
    for (sheet, section) in sections.iter_mut().enumerate() {
        for (place, formula) in formulas_mut(sheet, section) {
            if places.contains(&place) {
                for index in marks(formula).into_iter().rev() {
                    formula.remove(index);
                }
            }
        }
    }
    sections
}

/// The results that Excel saved.
struct Results<'a> {
    saved: &'a Model<'a>,
    sheets: &'a [String],
    is_1904: bool,
}

impl Results<'_> {
    fn before(&self, (sheet, row, column): Place) -> CellValue {
        let value = self
            .saved
            .get_cell_value_by_index(sheet as u32, row as i32, column as i32);
        value.unwrap_or(CellValue::None)
    }

    fn now(&self, book: &Book, (sheet, row, column): Place) -> Input {
        let section = book.doc().named(&self.sheets[sheet]);
        section.map_or(Input::Empty, |section| book.value(section.id, row, column))
    }

    fn is_same(&self, book: &Book, at: Place, tolerance: f64) -> bool {
        self.are_same(&self.before(at), &self.now(book, at), tolerance)
    }

    fn are_same(&self, before: &CellValue, now: &Input, tolerance: f64) -> bool {
        match (before, now) {
            // Those files count the days of a date from 1904.
            (CellValue::Number(a), Input::Number(b, _)) if self.is_1904 && *a + 1462. == *b => true,
            (CellValue::Number(a), Input::Number(b, _)) => {
                (a - b).abs() <= tolerance * a.abs().max(b.abs()).max(1.)
            }
            // An empty text and an empty cell look the same.
            (CellValue::None, Input::Empty) => true,
            (CellValue::None, Input::Text(text)) => text.is_empty(),
            (CellValue::String(text), Input::Empty) => text.is_empty(),
            (CellValue::String(a), Input::Text(b) | Input::Error(b)) => a.trim() == b.trim(),
            (CellValue::Boolean(a), Input::Boolean(b)) => a == b,
            _ => false,
        }
    }

    fn compare(
        &self,
        book: &Book,
        tables: &[SensitivityTable],
        tolerance: f64,
        report: &mut Report,
    ) {
        let sheets = self.saved.workbook.worksheets.iter().enumerate();
        let cells = sheets.flat_map(|(index, sheet)| {
            let section = book.doc().named(&self.sheets[index]);
            let cells = sheet.sheet_data.cells();
            cells.map(move |(row, column, cell)| (index, section, row, column, cell))
        });
        for (index, section, row, column, there) in cells {
            let at = (index, row as u32, column as u32);
            let is_formula = there.has_formula();
            let is_varied = tables.iter().any(|table| {
                table.sheet as usize == index
                    && (table.row..=table.last_row).contains(&row)
                    && (table.column..=table.last_column).contains(&column)
            });
            // The last row of a table with its totals is no record here.
            let is_total = section.is_some_and(|s| s.table().is_some() && at.1 > s.size().0);
            if !is_formula && !is_varied || is_total {
                continue;
            }
            if let Cell::CellFormula { v, .. } | Cell::ArrayFormula { v, .. } = &*there
                && matches!(v, FormulaValue::Unevaluated)
            {
                report.without_result += 1;
                continue;
            }
            report.formulas += 1;
            let before = self.before(at);
            let now = section.map_or(Input::Empty, |s| book.value(s.id, at.1, at.2));
            if self.are_same(&before, &now, tolerance) {
                continue;
            }
            report.different.push(Difference {
                place: cell_name(&self.sheets[at.0], at.1, at.2),
                formula: self
                    .saved
                    .get_cell_formula(index as u32, row, column)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                excel: match before {
                    CellValue::None => String::new(),
                    CellValue::Number(number) => number.to_string(),
                    CellValue::String(text) => text,
                    CellValue::Boolean(yes) => Input::Boolean(yes).write(),
                },
                here: now.write(),
            });
        }
    }
}
