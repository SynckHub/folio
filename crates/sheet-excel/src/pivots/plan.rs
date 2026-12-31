//! Which reports go to Excel as pivot tables, and where these stand.

use std::collections::{HashMap, HashSet};

use sheet_core::{Book, Id, Kind, Line, Piece, Section, pieces, unquote};
use sheet_format::{Area, Cells, Input, Totals};

use super::{
    Item, Layout, Part, Question, Shape, Show, formula,
    question::{Filter, Of, Pivot},
    rows, slicers,
};

/// A pivot table of the file that is written.
pub struct Table {
    /// The section with the sheet where it stands.
    pub on: Id,
    /// The one with its formula here.
    pub cell: (u32, u32),
    /// The cells of its values, without the names above them.
    pub filled: Cells,
    pub question: Question,
    /// What the buttons of its sheet let it read. Each has its slicer.
    pub buttons: Vec<Filter>,
    pub layout: Layout,
    pub report: Id,
    /// That of its report.
    pub name: String,
    /// The table, or the cells of a grid, with the rows that it reads.
    pub source: Id,
    pub rows: Cells,
    /// The rows above it with what it leaves out, and one that is empty.
    pub above: u32,
    /// These stand beside each other, as there is only one row for them.
    pub is_across: bool,
    /// What stands above each column.
    pub names: Vec<String>,
}

#[derive(Default)]
pub struct Plan {
    pub tables: Vec<Table>,
    /// The sections that need no sheet, as all that reads them is a pivot table there.
    pub left_out: HashSet<Id>,
    /// Where the cells of a section are there: in another one, and so many rows and columns on.
    pub moved: HashMap<Id, (Id, u32, u32)>,
}

impl Table {
    /// How many rows of names it has.
    pub fn heads(&self) -> u32 {
        1 + u32::from(matches!(self.layout.shape, Shape::Crossed { .. }))
    }

    /// The row of what stands above it.
    pub fn first(&self) -> u32 {
        self.filled.row - self.heads() - self.above
    }

    /// How many rows further down a report with a sheet of its own is there.
    pub fn down(&self) -> u32 {
        match self.on == self.report {
            true => self.above + self.heads() - 1,
            false => 0,
        }
    }

    /// The cell with the name of each thing that it leaves out, which has its value beside it.
    pub fn pages(&self) -> Vec<(u32, u32)> {
        let count = pages(&self.question).len() as u32;
        let (row, column) = (self.first(), self.filled.column);
        let all = (0..count).map(|at| match self.is_across {
            true => (row, column + 3 * at),
            false => (row + at, column),
        });
        all.collect()
    }
}

impl Plan {
    /// Where a cell is there.
    pub fn cell(&self, (id, row, column): (Id, u32, u32)) -> (Id, u32, u32) {
        match self.moved.get(&id) {
            Some((to, rows, columns)) => (*to, row + rows, column + columns),
            None => (id, row, column),
        }
    }

    /// Whether Excel does what a rule does, in a pivot table of the same columns.
    pub fn does(&self, id: Id, cells: &[Cells], when: &str) -> bool {
        self.tables
            .iter()
            .filter(|table| table.on == id)
            .any(|table| {
                let filled = table.filled;
                let is_of = cells.iter().all(|cells| {
                    (cells.column, cells.last_column) == (filled.column, filled.last_column)
                });
                let own = rows(&table.question, &table.layout, &table.name, filled.column);
                is_of
                    && own
                        .iter()
                        .flatten()
                        .any(|own| same_words(own) == same_words(when))
            })
    }

    /// The groups of a report whose rows fold there. Buttons change its rows, and others would stay
    /// hidden.
    pub fn group_lines(&self, book: &Book, id: Id) -> Vec<Line> {
        let has_buttons = |table: &Table| table.on == id && !table.buttons.is_empty();
        let section = book
            .doc()
            .section(id)
            .filter(|there| there.report().is_some());
        if section.is_none() || self.tables.iter().any(has_buttons) {
            return Vec::new();
        }
        let lines = book.row_lines(id);
        match lines.iter().any(|line| line.folded) {
            true => lines,
            false => Vec::new(),
        }
    }

    /// The pivot table whose values the formula in this cell gives.
    pub fn at(&self, id: Id, row: u32, column: u32) -> Option<&Table> {
        let mut tables = self.tables.iter();
        tables.find(|table| table.on == id && table.report != id && table.cell == (row, column))
    }
}

/// A formula without what does not change it.
fn same_words(formula: &str) -> String {
    let words = formula.replace("[#Data]", "[]");
    words.trim_start_matches('=').split_whitespace().collect()
}

struct Asked {
    report: Id,
    name: String,
    pivot: Pivot,
    buttons: Vec<Filter>,
    source: Id,
    rows: Cells,
}

/// The rows that a question reads.
fn source(book: &Book, name: &str) -> Option<(Id, Cells)> {
    let section = book.doc().named(name)?;
    let whole = |section: &Section| Cells {
        row: 1,
        column: 1,
        last_row: section.size().0.max(2),
        last_column: section.size().1,
    };
    if section.table().is_some() {
        return Some((section.id, whole(section)));
    }
    if section.grid().is_some() {
        // Excel wants a name over each of its columns.
        let (rows, columns) = book.used(section.id);
        let has_name = |column: &u32| !book.shown_text(section.id, 1, *column).trim().is_empty();
        let last_column = (1..=columns).take_while(has_name).last()?;
        let cells = Cells {
            row: 1,
            column: 1,
            last_row: rows.max(2),
            last_column,
        };
        return Some((section.id, cells));
    }
    let formula = section.report()?;
    if !formula.sql.is_empty() || formula.note.is_some() || formula.across.is_some() {
        return None;
    }
    let formula = book.report_formula(section.id)?;
    let [
        Piece::Reference {
            sheet: Some(sheet),
            cells,
        },
    ] = pieces(formula.trim())[..]
    else {
        return None;
    };
    let grid = book.doc().named(&unquote(sheet))?;
    grid.grid()?;
    let (rows, columns) = grid.size();
    let cells = Area::parse(&cells.replace('$', ""))?.within(rows, columns)?;
    Some((grid.id, cells))
}

/// What a question calls the columns of what it reads, in small letters.
pub fn columns(book: &Book, from: &Section, rows: Cells) -> Vec<String> {
    let names: Vec<String> = match from.grid() {
        Some(_) => (1..=rows.last_column)
            .map(|column| book.shown_text(from.id, 1, column).trim().to_owned())
            .collect(),
        None => from.columns().iter().map(|c| c.name.clone()).collect(),
    };
    names.iter().map(|name| name.to_lowercase()).collect()
}

/// Whether a pivot table of Excel can ask it.
fn is_of_excel(pivot: &Pivot) -> bool {
    let question = &pivot.question;
    let is_known = |of: &Of| of.part != Part::MonthOfYear;
    // It leaves out by what a whole row or a whole column adds up to, and sorts the rows so.
    let is_whole = |of: &Of| {
        let across = pivot.across();
        question.fields[0].of == *of || across.is_some_and(|field| field.of == *of)
    };
    let mut orders = question.order.iter().enumerate();
    pivot.rows() > 0
        && !question.values.is_empty()
        && (!pivot.is_across || question.values.len() == 1)
        && question.fields.iter().all(|field| is_known(&field.of))
        && question.filters.iter().all(|filter| is_known(&filter.of))
        && question
            .first
            .as_ref()
            .is_none_or(|first| is_whole(&first.of) && measure(question).is_some())
        && orders.all(|(at, order)| order.by_value.is_none() || at < pivot.rows())
}

/// The value that says which ones are the first.
pub fn measure(question: &Question) -> Option<usize> {
    let (sum, column) = &question.first.as_ref()?.by;
    let mut values = question.values.iter();
    values.position(|value| (value.sum, &value.column) == (*sum, column))
}

fn asked(book: &Book, section: &Section) -> Option<Asked> {
    let report = section.report()?;
    let is_there = report.problem.is_none() && report.records > 0;
    let pivot = book.pivot(section.id).filter(|_| is_there)?;
    // What it adds up goes along the last field of the question, which can stand at the left.
    let mut values = pivot.question.values.iter();
    if values.any(|value| value.show == Show::Running)
        && Question::read(&report.sql)?.fields.last() != pivot.question.fields.last()
    {
        return None;
    }
    is_of_excel(&pivot).then_some(())?;
    let question = &pivot.question;
    let from = book.doc().named(&question.from)?;
    let (source, rows) = source(book, &question.from)?;
    // Each column stands in one place there.
    let mut places = HashSet::new();
    let own = question.fields.iter().map(|field| &field.of);
    if !own
        .map(|of| (of.column.to_lowercase(), of.part as u8))
        .all(|of| places.insert(of))
    {
        return None;
    }
    let known = columns(book, from, rows);
    let is_known = |name: &str| known.contains(&name.to_lowercase());
    let mut buttons = Vec::new();
    for (_, button) in slicers::beside(book, section.id, from) {
        if button.part == Part::MonthOfYear || !is_known(&button.column) {
            // It cannot ask only for these.
            button.on.is_empty().then_some(())?;
            continue;
        }
        buttons.push(Filter {
            of: Of {
                column: button.column.clone(),
                part: button.part,
                has_blanks: button.on.contains(&Input::Empty),
            },
            is_not: button.on.is_empty(),
            items: button.on.iter().map(Item::of).collect(),
        });
    }
    let fields = question.fields.iter().map(|field| &field.of.column);
    let filters = question.filters.iter().map(|filter| &filter.of.column);
    let values = question
        .values
        .iter()
        .filter_map(|value| value.column.as_ref());
    fields
        .chain(filters)
        .chain(values)
        .all(|name| is_known(name))
        .then_some(())?;
    Some(Asked {
        report: section.id,
        name: section.name.clone(),
        pivot,
        buttons,
        source,
        rows,
    })
}

/// The filters that need a row above, as nothing else shows them.
pub fn pages(question: &Question) -> Vec<&Of> {
    let filters = question.filters.iter().map(|filter| &filter.of);
    let is_shown = |of: &&Of| question.fields.iter().any(|field| field.of == **of);
    filters.filter(|of| !is_shown(of)).collect()
}

fn above(question: &Question) -> u32 {
    match pages(question).len() as u32 {
        0 => 0,
        count => count + 1,
    }
}

/// What a cell shows if it holds a text.
fn words(book: &Book, id: Id, row: u32, column: u32) -> Option<String> {
    match book.value(id, row, column) {
        Input::Text(text) if !text.trim().is_empty() => Some(text),
        _ => None,
    }
}

/// The pivot table that the formula of a cell makes of a report.
fn placed(book: &Book, grid: Id, at: (u32, u32), own: &str, asked: &Asked) -> Option<Table> {
    let filled = book.filled(grid, at.0, at.1);
    let own = same_words(own);
    let Pivot {
        question,
        is_across,
        totals,
    } = &asked.pivot;
    (!is_across && *totals == Totals::default()).then_some(())?;
    let text = |row, column| words(book, grid, row, column).unwrap_or_default();
    let shapes = [
        Shape::Flat,
        Shape::Nested,
        Shape::Crossed { is_first: false },
        Shape::Crossed { is_first: true },
    ];
    let layout = shapes.into_iter().find_map(|shape| {
        let is_crossed = matches!(shape, Shape::Crossed { .. });
        [(true, true), (true, false), (false, true), (false, false)]
            .into_iter()
            .filter(|(_, side)| is_crossed || !side)
            .find_map(|(total, side)| {
                let layout = Layout {
                    shape,
                    total: total.then(|| text(filled.last_row, filled.column)),
                    side: side.then(|| text(filled.row, filled.last_column)),
                    has_groups: false,
                    head: text(filled.row, filled.column),
                };
                // The formula puts those that go along the top in their own order.
                let order = question.order.get(1);
                let is_sorted = order.is_some_and(|order| order.by_value.is_some());
                (!is_crossed || !is_sorted).then_some(())?;
                let formula = formula(question, &layout, &asked.name)?;
                (same_words(&formula) == own).then_some(layout)
            })
    })?;
    let is_crossed = matches!(layout.shape, Shape::Crossed { .. });
    // Its names stand above.
    let head = filled.row.checked_sub(1).filter(|row| *row > 0)?;
    let names = match is_crossed {
        true => vec![words(book, grid, head, filled.column)?],
        false => (filled.column..=filled.last_column)
            .map(|column| words(book, grid, head, column))
            .collect::<Option<Vec<_>>>()?,
    };
    let table = |above: u32, is_across: bool| Table {
        on: grid,
        cell: at,
        filled: match is_crossed {
            true => Cells {
                row: filled.row + 1,
                ..filled
            },
            false => filled,
        },
        question: question.clone(),
        buttons: asked.buttons.clone(),
        layout: layout.clone(),
        report: asked.report,
        name: asked.name.clone(),
        source: asked.source,
        rows: asked.rows,
        above,
        is_across,
        names: names.clone(),
    };
    let count = above(question);
    if count == 0 {
        return Some(table(0, false));
    }
    // What it leaves out needs cells of its own above it, or those that say it already.
    let of_pages = pages(question);
    [(count, false), (2, true)]
        .into_iter()
        .find_map(|(above, is_across)| {
            (head > above).then_some(())?;
            let table = table(above, is_across);
            let cells = table.pages();
            let is_free = (table.first()..head).all(|row| {
                let last = cells.iter().map(|(_, column)| column + 1).max();
                let last = last.unwrap_or(0).max(filled.last_column);
                (filled.column..=last).all(|column| {
                    let mut own = cells.iter().zip(&of_pages);
                    let own = own.find(|((r, c), _)| *r == row && [*c, c + 1].contains(&column));
                    match (own, book.value(grid, row, column)) {
                        (_, Input::Empty) => true,
                        (Some(((_, c), of)), Input::Text(text)) => {
                            column > *c || text.contains(&of.column)
                        }
                        (Some(((_, c), _)), _) => column > *c,
                        _ => false,
                    }
                })
            });
            is_free.then_some(table)
        })
}

pub fn plan(book: &Book) -> Plan {
    let doc = book.doc();
    let asked: Vec<_> = doc
        .sections()
        .filter_map(|section| asked(book, section))
        .collect();
    let mut plan = Plan::default();
    let buttons = doc.sections();
    let buttons = buttons.filter(|section| matches!(section.kind, Kind::Buttons(_)));
    plan.left_out.extend(buttons.map(|section| section.id));
    if asked.is_empty() {
        return plan;
    }
    // The formulas that are pivot tables there.
    let mut formulas = String::new();
    for section in doc.sections().filter(|section| section.grid().is_some()) {
        for (row, column, own) in book.formulas(section.id) {
            let table = asked.iter().find_map(|asked| {
                let mut all = plan.tables.iter();
                // Two in the same cells break the file.
                let is_free = |table: &Table| {
                    all.all(|there| {
                        there.on != table.on
                            || there.filled.last_row < table.filled.row - table.above
                            || table.filled.last_row < there.filled.row - there.above
                            || there.filled.last_column < table.filled.column
                            || table.filled.last_column < there.filled.column
                    })
                };
                placed(book, section.id, (row, column), &own, asked).filter(is_free)
            });
            if let Some(table) = table {
                formulas += &own.to_lowercase();
                formulas += "\n";
                let own = rows(&table.question, &table.layout, &table.name, column);
                for (_, rule) in book.placed_conditionals(section.id) {
                    let when = rule
                        .when
                        .iter()
                        .find(|when| own.iter().flatten().any(|o| o == *when));
                    formulas += &when.map(|when| when.to_lowercase()).unwrap_or_default();
                }
                plan.tables.push(table);
            }
        }
    }
    let texts = doc.sections().filter_map(|section| {
        let written = book.written(section.id).ok()?;
        Some((section.id, written.write("\n").to_lowercase()))
    });
    let texts: HashMap<Id, String> = texts.collect();
    let count = |name: &str, text: &str| text.matches(name).count();
    // A name that is part of another one counts too, which only leaves a sheet more there.
    let is_read = |name: &str, own: Id, but: &[Id]| {
        let name = name.to_lowercase();
        let others = texts
            .iter()
            .filter(|(id, _)| **id != own && !but.contains(id));
        let all: usize = others.map(|(_, text)| count(&name, text)).sum();
        all > count(&name, &formulas)
    };
    for one in &asked {
        let mut tables = plan.tables.iter();
        let place = tables.find(|table| table.report == one.report);
        let flat = place.filter(|table| table.layout.shape == Shape::Flat);
        if let Some(table) = flat {
            let to = (table.on, table.filled.row - 2, table.filled.column - 1);
            plan.moved.insert(one.report, to);
            plan.left_out.insert(one.report);
        } else if place.is_some() && !is_read(&one.name, one.report, &[]) {
            plan.left_out.insert(one.report);
        } else {
            let Pivot {
                question, totals, ..
            } = &one.pivot;
            let above = above(question);
            let section = doc.section(one.report).expect("it was read there");
            // What goes across has a row of names more.
            let (shape, down, names) = match one.pivot.is_across {
                true => {
                    let shape = Shape::Crossed { is_first: false };
                    (shape, above + 1, vec![question.values[0].name.clone()])
                }
                false => {
                    let names = section.columns().iter().map(|column| column.name.clone());
                    (Shape::Flat, above, names.collect())
                }
            };
            if down > 0 {
                plan.moved.insert(one.report, (one.report, down, 0));
            }
            let total = |is_there: bool| is_there.then(|| "Total".to_owned());
            plan.tables.push(Table {
                on: one.report,
                cell: (0, 0),
                filled: Cells {
                    row: down + 2,
                    column: 1,
                    last_row: down + section.size().0,
                    last_column: section.size().1,
                },
                question: question.clone(),
                buttons: one.buttons.clone(),
                layout: Layout {
                    shape,
                    total: total(totals.below),
                    side: total(totals.right && one.pivot.is_across),
                    has_groups: totals.groups,
                    head: question.fields[0].name.clone(),
                },
                report: one.report,
                name: one.name.clone(),
                source: one.source,
                rows: one.rows,
                above,
                is_across: false,
                names,
            });
        }
    }
    // The reports that only take the cells of a grid to a question.
    let questions: Vec<_> = asked.iter().map(|one| one.report).collect();
    for one in &asked {
        if let Some(from) = doc.named(&one.pivot.question.from)
            && from.report().is_some()
            && !is_read(&from.name, from.id, &questions)
        {
            plan.left_out.insert(from.id);
        }
    }
    plan
}
