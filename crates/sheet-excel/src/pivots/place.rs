//! Puts the pivot tables of a file in its sheets: the report of each comes after the grid where it
//! stood.

use std::collections::{HashMap, HashSet};

use sheet_core::quote;
use sheet_format::{
    Area, Attribute, ButtonColumn, Buttons, Cells, Charts, Grid, Input, Look, Report, Rule,
    Section, Totals, check_name,
};
use slide_format::{Kind, Thing};

use super::{
    Layout, Pivot, Question, Shape, filled, formula,
    question::Of,
    read::Source,
    rows,
    slicers::{Beside, Slicer, button},
};

/// What the names of a file are here.
pub struct Known<'a> {
    /// The names of the sheets now.
    pub sheets: &'a [String],
    /// The place of a sheet by its name there, in small letters.
    pub places: HashMap<String, usize>,
    /// The sheet of a table there, and its cells.
    pub tables: HashMap<String, (usize, Cells)>,
    pub format: &'a dyn Fn(i32) -> String,
}

/// A pivot table that is a report now.
pub struct Placed {
    /// Its place among all of them.
    pub pivot: usize,
    pub sheet: usize,
    /// The cells that the formula fills.
    pub filled: Cells,
    formula: String,
    report: String,
    shape: Shape,
    /// The names of the columns of the report.
    names: Vec<String>,
    /// How many of them stand at the left.
    labels: usize,
    /// The rules for its rows that stand out.
    rows: [Option<String>; 2],
    /// It is all that its sheet has, so that the report takes the place of the sheet.
    is_alone: bool,
}

impl Placed {
    /// How many rows further up a cell is that has a sheet of its own now.
    pub fn up(&self, pivot: &Pivot) -> Option<u32> {
        self.is_alone
            .then(|| pivot.location.row + pivot.first_row - 2)
    }

    /// Whether a column has what the rows are of.
    pub fn is_label(&self, column: u32) -> bool {
        column < self.filled.column + self.labels as u32
    }
}

impl Pivot {
    /// Whether a formula can show its report in the cells where it stood.
    pub fn is_of_cells(&self) -> bool {
        let layout = |ask: &super::read::Ask| Layout {
            shape: ask.shape,
            total: self.has_total.then(String::new),
            side: None,
            has_groups: false,
            head: String::new(),
        };
        let ask = self.ask.as_ref();
        ask.is_some_and(|ask| formula(&ask.question, &layout(ask), "").is_some())
    }
}

/// The reports to add, by the sheet that they come after.
pub struct Reports<'a> {
    all: Vec<(usize, Report)>,
    slicers: &'a [Slicer],
    beside: Beside,
    buttons: Vec<(usize, ButtonColumn)>,
    /// What draws those that take the place of their sheet.
    charts: Vec<(usize, Charts)>,
    names: HashSet<String>,
}

impl Known<'_> {
    /// The rows that a pivot table reads.
    pub fn source(&self, source: &Source) -> Option<(usize, Area)> {
        Some(match source {
            Source::Cells(sheet, area) => (*self.places.get(sheet)?, *area),
            Source::Name(name) => {
                let (sheet, cells) = self.tables.get(&name.to_lowercase())?;
                (*sheet, Area::Cells(*cells))
            }
        })
    }
}

/// The groups of a pivot table whose rows are folded away, as a report writes them. Each of its
/// first columns has one more level of them.
fn folded(grid: &Grid, filled: Cells, levels: usize) -> Vec<String> {
    let mut rows = vec![0; filled.last_row as usize + 1];
    for (area, look) in &grid.looks {
        let level = look.number(Attribute::Level).unwrap_or(0.) as usize;
        if let Area::Rows { first, last } = area
            && look.has(Attribute::Folded)
        {
            let last = (*last).min(filled.last_row);
            (*first..=last).for_each(|row| rows[row as usize] = level);
        }
    }
    // What stands in a column, which can be said only once for several rows.
    let value = |row: u32, column: u32| {
        let mut above = (filled.row..=row).rev();
        let value =
            above.find_map(|row| cell(grid, row, column).filter(|value| **value != Input::Empty));
        value.cloned().unwrap_or_default()
    };
    let path = |row: u32, depth: usize| {
        Report::path((0..depth as u32).map(|column| value(row, filled.column + column)))
    };
    let mut found: Vec<String> = Vec::new();
    let mut row = filled.row;
    while row <= filled.last_row {
        // The outermost group that is folded as a whole says it for those in it.
        let group = (1..=levels).find_map(|depth| {
            let own = path(row, depth);
            let is_of_it = |at: &u32| path(*at, depth) == own;
            let last = (row..=filled.last_row).take_while(is_of_it).last()?;
            let is_folded = |at: u32| rows[at as usize] >= depth;
            // Its total can be called so too, and is always seen.
            let is_whole = is_folded(row) && (row..last).all(is_folded);
            is_whole.then_some((own, last))
        });
        if let Some((own, last)) = group {
            found.push(own);
            row = last;
        }
        row += 1;
    }
    found
}

/// How a report calls its columns.
fn clean(name: &str) -> String {
    let name = name.replace('[', "(").replace(']', ")");
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cell(grid: &Grid, row: u32, column: u32) -> Option<&Input> {
    grid.cells.get(row as usize - 1)?.get(column as usize - 1)
}

fn word(grid: &Grid, row: u32, column: u32) -> String {
    match cell(grid, row, column) {
        Some(Input::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

impl<'a> Reports<'a> {
    /// With those of the slicers that can be buttons beside their reports.
    pub fn new(sections: &[Section], slicers: &'a [Slicer], beside: Beside) -> Self {
        let names = sections.iter().map(|section| section.name().to_lowercase());
        Self {
            all: Vec::new(),
            slicers,
            beside,
            buttons: Vec::new(),
            charts: Vec::new(),
            names: names.collect(),
        }
    }

    /// The first one of these names that can be, or else with a number.
    fn name(&mut self, wanted: &[String]) -> String {
        let is_name = |name: &&String| check_name(name).is_ok();
        let first = wanted.iter().find(is_name);
        let first = first.map_or("Pivot table", |name| name.as_str());
        let mut name = first.to_owned();
        let mut number = 1;
        while !self.names.insert(name.to_lowercase()) {
            number += 1;
            let start: String = first.chars().take(27).collect();
            name = format!("{} {number}", start.trim_end());
        }
        name
    }

    fn add(&mut self, sheet: usize, wanted: &[String], mut report: Report) -> String {
        // Two pivot tables can ask the same, if the same buttons filter them.
        let has_buttons = |sheet: usize| self.beside.homes.values().any(|home| *home == sheet);
        let is_same = |(at, there): &&(usize, Report)| {
            (*at == sheet || !has_buttons(*at) && !has_buttons(sheet))
                && there.sql == report.sql
                && there.formula == report.formula
                && there.columns == report.columns
        };
        if let Some((_, there)) = self.all.iter().find(is_same) {
            return there.name.clone();
        }
        report.name = self.name(wanted);
        let name = report.name.clone();
        self.all.push((sheet, report));
        name
    }

    /// The section with the rows that a pivot table reads: a table, a grid that has only them under
    /// its first row, or else a report of its cells.
    fn source(&mut self, at: usize, area: Area, sections: &[Section]) -> Option<String> {
        match &sections[at] {
            Section::Table(table) => {
                let columns = table.columns.len() as u32;
                let cells = area.within(table.records.len() as u32 + 1, columns)?;
                let is_whole = (cells.row, cells.column, cells.last_column) == (1, 1, columns);
                is_whole.then(|| table.name.clone())
            }
            Section::Grid(grid) => {
                let cells = area.within(grid.rows, grid.columns)?;
                if names_records(grid, cells) {
                    return Some(grid.name.clone());
                }
                let report = Report {
                    formula: Some(format!("{}!{cells}", quote(&grid.name))),
                    ..Default::default()
                };
                let wanted = [format!("{} rows", grid.name), "Rows".into()];
                Some(self.add(at, &wanted, report))
            }
            Section::Text(_) | Section::Report(_) | Section::Charts(_) | Section::Buttons(_) => {
                None
            }
        }
    }

    /// Whether a pivot table is all that its sheet has, as we write a report.
    pub fn is_alone(
        &self,
        index: usize,
        pivot: &Pivot,
        sections: &[Section],
        known: &Known,
    ) -> bool {
        let Some(sheet) = known.places.get(&pivot.sheet) else {
            return false;
        };
        let mut home = self.beside.homes.get(&index).into_iter();
        let Section::Grid(grid) = &sections[*sheet] else {
            return false;
        };
        home.all(|home| home == sheet) && is_alone(grid, pivot, sections)
    }

    /// `None` if the pivot table asks more than a report can.
    pub fn place(
        &mut self,
        index: usize,
        pivot: &Pivot,
        sections: &[Section],
        known: &Known,
    ) -> Option<Placed> {
        let ask = pivot.ask.as_ref()?;
        let sheet = *known.places.get(&pivot.sheet)?;
        let Section::Grid(grid) = &sections[sheet] else {
            return None;
        };
        let (source, area) = known.source(pivot.source.as_ref()?)?;
        let mut question = ask.question.clone();
        for filter in &mut question.filters {
            filter.of.column = clean(&filter.of.column);
        }
        for field in &mut question.fields {
            field.of.column = clean(&field.of.column);
            field.name = clean(&field.name);
        }
        for value in &mut question.values {
            value.column = value.column.as_deref().map(clean);
            value.name = clean(&value.name);
        }
        let count = self.all.len();
        question.from = self.source(source, area, sections)?;
        // What is chosen with buttons is not said by the question.
        let buttons = self.beside.slicers.iter().map(|at| &self.slicers[*at]);
        let buttons = buttons.filter(|slicer| slicer.pivots.contains(&index));
        let buttons: Vec<_> = buttons
            .map(|slicer| {
                let of = Of {
                    column: clean(&slicer.of.column),
                    ..slicer.of.clone()
                };
                let filter = question.filters.iter().position(|filter| filter.of == of);
                let kept = filter.map(|at| question.filters.remove(at));
                button(&question.from, &of, kept)
            })
            .collect();
        let home = self.beside.homes.get(&index).copied().unwrap_or(sheet);
        let at = pivot.location;
        let mut filled = filled(ask.shape, at, pivot.first_row);
        let is_alone = self.is_alone(index, pivot, sections, known);
        let is_crossed = matches!(ask.shape, Shape::Crossed { .. });
        let has_side = pivot.has_side && is_crossed;
        let total = word(grid, at.last_row, at.column);
        let layout = Layout {
            shape: ask.shape,
            total: pivot.has_total.then_some(total),
            side: has_side.then(|| word(grid, filled.row, at.last_column)),
            has_groups: ask.has_groups,
            head: word(grid, filled.row, at.column),
        };
        // A report has its own columns and totals. The cells of a formula make those of another.
        let mut report = Report::default();
        if is_alone {
            if ask.shape == (Shape::Crossed { is_first: true }) {
                question.fields.rotate_left(1);
                question.order.rotate_left(1);
            }
            let across = question.fields.last().filter(|_| is_crossed);
            report.across = across.map(|field| field.name.clone());
            report.totals = Totals {
                below: pivot.has_total,
                right: has_side,
                groups: ask.has_groups,
            };
            if ask.has_groups {
                report.folded = folded(grid, filled, question.fields.len() - 1);
            }
        }
        let columns = question.values.iter().zip(&ask.formats);
        let columns = columns.filter_map(|(value, format)| {
            let format = (known.format)((*format)?);
            let is_usual = format.eq_ignore_ascii_case("general");
            let mut look = Look::default();
            look.set(Attribute::Format, &format);
            (!is_usual).then(|| (value.name.clone(), look))
        });
        report.columns = columns.collect();
        report.sql = question.write();
        let wanted = names(pivot, &question);
        let name = match is_alone {
            true => {
                report.name.clone_from(&grid.name);
                if let Some(thing) = grid.things.first() {
                    let charts = Charts {
                        name: self.name(&[format!("{} chart", grid.name)]),
                        charts: vec![chart(thing, &grid.name)],
                        ..Default::default()
                    };
                    self.charts.push((sheet, charts));
                }
                self.all.push((sheet, report));
                grid.name.clone()
            }
            false => self.add(home, &wanted, report),
        };
        let shown = match is_alone {
            true => Some(String::new()),
            false => formula(&question, &layout, &name),
        };
        let Some(formula) = shown else {
            for (_, report) in self.all.drain(count..) {
                self.names.remove(&report.name.to_lowercase());
            }
            return None;
        };
        for button in buttons {
            let is_there = |(at, there): &(usize, ButtonColumn)| {
                (*at, &there.from, &there.column, there.part)
                    == (home, &button.from, &button.column, button.part)
            };
            if !self.buttons.iter().any(is_there) {
                self.buttons.push((home, button));
            }
        }
        let rows = rows(&question, &layout, &name, at.column);
        let mut labels = question.fields.len();
        let mut names: Vec<_> = question.fields.iter().map(|f| f.name.clone()).collect();
        if is_alone && is_crossed {
            labels -= 1;
            names.truncate(labels);
            let last = at.last_column - u32::from(has_side);
            let across = at.column + labels as u32..=last;
            names.extend(across.map(|column| word(grid, filled.row, column)));
            filled.row += 1;
        } else {
            names.extend(question.values.iter().map(|value| value.name.clone()));
        }
        Some(Placed {
            pivot: index,
            sheet,
            filled,
            formula,
            report: name,
            shape: ask.shape,
            labels,
            rows,
            names,
            is_alone,
        })
    }

    /// The sheets with the reports that these pivot tables became, and what comes after each.
    pub fn sections(
        &mut self,
        sections: &[Section],
        placed: &[Placed],
        pivots: &[Pivot],
    ) -> (Vec<Section>, Vec<Vec<Section>>) {
        let mut sections = sections.to_vec();
        let mut after = vec![Vec::new(); sections.len()];
        let mut filters: Vec<(usize, Buttons)> = Vec::new();
        for (sheet, button) in std::mem::take(&mut self.buttons) {
            match filters.iter_mut().find(|(home, _)| *home == sheet) {
                Some((_, buttons)) => buttons.columns.push(button),
                None => {
                    let buttons = Buttons {
                        name: self.name(&["Filter".into()]),
                        columns: vec![button],
                        ..Default::default()
                    };
                    filters.push((sheet, buttons));
                }
            }
        }
        for (sheet, buttons) in filters {
            after[sheet].push(Section::Buttons(buttons));
        }
        for one in placed {
            if let Section::Grid(grid) = &mut sections[one.sheet] {
                grid.fill(one);
                grid.look(one, &pivots[one.pivot]);
            }
        }
        for (sheet, report) in &self.all {
            let is_alone = placed
                .iter()
                .any(|one| one.is_alone && one.report == report.name);
            match is_alone {
                true => sections[*sheet] = Section::Report(report.clone()),
                false => after[*sheet].push(Section::Report(report.clone())),
            }
        }
        for (sheet, charts) in &self.charts {
            after[*sheet].push(Section::Charts(charts.clone()));
        }
        (sections, after)
    }
}

trait Fill {
    fn fill(&mut self, placed: &Placed);
    /// Its names and totals look as there, where Excel does it by itself.
    fn look(&mut self, placed: &Placed, pivot: &Pivot);
}

impl Fill for Grid {
    fn fill(&mut self, placed: &Placed) {
        let cells = placed.filled;
        for at in cells.iter() {
            let row = self.cells.get_mut(at.0 as usize - 1);
            if let Some(cell) = row.and_then(|row| row.get_mut(at.1 as usize - 1)) {
                *cell = Input::Empty;
            }
            // The words are not there any more to have these around them.
            if let Some(marks) = self.marks.remove(&at) {
                let mut look = Look::default();
                look.mark(marks);
                self.looks
                    .push((Area::Cells(Cells::cell(at.0, at.1)), look));
            }
        }
        let first = self.cells.get_mut(cells.row as usize - 1);
        if let Some(cell) = first.and_then(|row| row.get_mut(cells.column as usize - 1)) {
            *cell = Input::Formula(placed.formula.clone());
        }
    }

    fn look(&mut self, placed: &Placed, pivot: &Pivot) {
        let Some([fill, line]) = &pivot.colors else {
            return;
        };
        let at = pivot.location;
        let names = Cells {
            last_row: at.row + pivot.first_row - 1,
            ..at
        };
        let is_filled = self.looks.iter().any(|(area, look)| {
            let area = area.within(self.rows, self.columns);
            look.get(Attribute::Fill).is_some()
                && area.is_some_and(|area| area.contains(names.last_row, names.column))
        });
        let mut look = Look::default();
        look.set(Attribute::Bold, "yes");
        look.set(Attribute::Fill, fill);
        if !is_filled {
            let mut names_look = look.clone();
            names_look.set(Attribute::Bottom, &format!("thin {line}"));
            self.looks.push((Area::Cells(names), names_look));
        }
        look.set(Attribute::Top, &format!("thin {line}"));
        let mut group = Look::default();
        group.set(Attribute::Bold, "yes");
        let of = Area::Columns {
            first: at.column,
            last: at.last_column,
        };
        for (when, look) in placed.rows.iter().zip([look, group]) {
            let Some(when) = when.clone() else {
                continue;
            };
            let is_there = |rule: &Rule<Area>| rule.of == of && rule.when == when;
            if !self.rules.iter().any(is_there) {
                self.rules.push(Rule { of, look, when });
            }
        }
    }
}

/// How the report of a pivot table can be called. Its own name says nothing if it is only a
/// number.
fn names(pivot: &Pivot, question: &Question) -> Vec<String> {
    let own = pivot.name.trim();
    let has_words = own.contains(' ') || !own.ends_with(|c: char| c.is_ascii_digit());
    let mut names = Vec::new();
    names.extend((has_words && !own.is_empty()).then(|| own.to_owned()));
    let value = &question.values[0];
    let by = question.fields.last().map_or("", |field| &field.name);
    let short = value.name.strip_prefix("Sum of ").unwrap_or(&value.name);
    names.push(format!("{short} by {by}"));
    names.extend(
        value
            .column
            .as_ref()
            .map(|column| format!("{column} by {by}")),
    );
    names.push(format!("By {by}"));
    names
}

/// Whether a question that reads a whole grid finds the same as in these cells: the names in its
/// first row, which nothing else has, and nothing under them.
fn names_records(grid: &Grid, cells: Cells) -> bool {
    let columns = cells.column..=cells.last_column;
    let name = |column: u32| match cell(grid, 1, column) {
        Some(Input::Text(text)) => clean(text).to_lowercase(),
        _ => String::new(),
    };
    let all: Vec<String> = (1..=grid.columns).map(name).collect();
    let is_named = |column: u32| {
        let own = &all[column as usize - 1];
        !own.is_empty() && all.iter().filter(|there| *there == own).count() == 1
    };
    let mut under = (cells.last_row + 1..=grid.rows)
        .flat_map(|row| columns.clone().map(move |column| (row, column)));
    cells.row == 1
        && columns.clone().all(is_named)
        && under.all(|(row, column)| matches!(cell(grid, row, column), None | Some(Input::Empty)))
}

/// The chart of a sheet that is a report now, which it draws whole.
fn chart(thing: &Thing, report: &str) -> Thing {
    let mut chart = Thing::new(Kind::Window(report.to_owned()));
    for name in ["show", "title", "legend", "numbers"] {
        if let Some(value) = thing.attributes.get(name) {
            chart.attributes.set(name, Some(value));
        }
    }
    chart
}

/// Whether there is nothing else on the sheet than the pivot table and what it leaves out, so that
/// it is a report as we write them.
fn is_alone(grid: &Grid, pivot: &Pivot, sections: &[Section]) -> bool {
    let at = pivot.location;
    let Some(ask) = pivot.ask.as_ref().filter(|ask| ask.shape != Shape::Nested) else {
        return false;
    };
    // Excel leaves rows above it. It stays there if a formula can show it.
    let is_at_top = at.row == ask.pages + 1 || !pivot.is_of_cells();
    let above = at.row + pivot.first_row - 2;
    let is_inside = |row: u32, column: u32| at.contains(row, column) || row < at.row && column < 3;
    let mut rows = (1u32..).zip(&grid.cells);
    let has_others = rows.any(|(row, cells)| {
        let mut cells = (1u32..).zip(cells);
        cells.any(|(column, cell)| *cell != Input::Empty && !is_inside(row, column))
    });
    let of_itself = |thing: &Thing| match &thing.kind {
        Kind::Window(from) => {
            matches!(Area::parse(from), Some(Area::Cells(from)) if at.contains(from.row, from.column))
        }
        _ => false,
    };
    // Its cells are in other rows here.
    let name = grid.name.to_lowercase();
    let mut others = sections
        .iter()
        .filter(|section| section.name() != grid.name);
    // The charts find their report by themselves.
    let without_things = |other: &Section| match other {
        Section::Grid(grid) => {
            let mut grid = grid.clone();
            grid.things.clear();
            Section::Grid(grid).write("\n")
        }
        other => other.write("\n"),
    };
    let is_read =
        above > 0 && others.any(|other| without_things(other).to_lowercase().contains(&name));
    at.column == 1
        && is_at_top
        && !has_others
        && !is_read
        && grid.things.len() <= 1
        && grid.things.iter().all(of_itself)
        && grid.names.is_empty()
        && grid.rules.is_empty()
}

/// The cells of a window, and the sheet that has them.
fn cells_of(from: &str, own: usize, known: &Known) -> Option<(usize, Cells)> {
    let (sheet, cells) = match from.rsplit_once('!') {
        Some((sheet, cells)) => {
            let sheet = sheet_core::unquote(sheet).to_lowercase();
            let mut sheets = known.sheets.iter();
            (sheets.position(|name| name.to_lowercase() == sheet)?, cells)
        }
        None => (own, from),
    };
    let Some(Area::Cells(cells)) = Area::parse(cells) else {
        return None;
    };
    Some((sheet, cells))
}

/// A name in the list of the columns that a window shows.
fn listed(name: &str) -> String {
    match name.contains(',') {
        true => format!("[{name}]"),
        false => name.into(),
    }
}

/// The charts of a pivot table draw its values and not what they add up to. Those of one that is a
/// report read that, and so they grow with it.
pub fn charts(sections: &mut [Section], pivots: &[Pivot], placed: &[Placed], known: &Known) {
    for (own, section) in sections.iter_mut().enumerate() {
        let things = match section {
            Section::Grid(grid) => &mut grid.things,
            Section::Charts(charts) => &mut charts.charts,
            _ => continue,
        };
        for thing in things {
            let Kind::Window(from) = &thing.kind else {
                continue;
            };
            let Some((sheet, cells)) = cells_of(from, own, known) else {
                continue;
            };
            let is_of = |pivot: &&Pivot| {
                let at = pivot.location;
                known.places.get(&pivot.sheet) == Some(&sheet)
                    && at.contains(cells.row, cells.column)
                    && (cells.last_row == at.last_row
                        || pivot.has_total && cells.last_row + 1 == at.last_row)
            };
            let Some(index) = pivots.iter().position(|pivot| is_of(&pivot)) else {
                continue;
            };
            let pivot = &pivots[index];
            let placed = placed.iter().find(|one| one.pivot == index);
            // The names along the chart are those of a field.
            let label = (cells.column - pivot.location.column) as usize;
            let report = placed.filter(|one| match one.shape {
                Shape::Flat => label < one.labels,
                Shape::Nested => label == 0,
                Shape::Crossed { .. } => one.is_alone && label < one.labels,
            });
            if let Some(report) = report {
                // The fields stand in one column when they are nested.
                let label = match report.shape {
                    Shape::Nested => report.labels - 1,
                    _ => label,
                };
                let count = (cells.last_column - cells.column) as usize + 1;
                let shown: Vec<_> = report.names[label..].iter().take(count).cloned().collect();
                if shown.len() < report.names.len() {
                    let shown: Vec<_> = shown.iter().map(|name| listed(name)).collect();
                    thing.attributes.set("columns", Some(&shown.join(", ")));
                }
                thing.kind = Kind::Window(report.report.clone());
                for series in &mut thing.things {
                    let Kind::Series(from) = &series.kind else {
                        continue;
                    };
                    let place = cells_of(from, own, known);
                    let value = place.and_then(|(_, there)| {
                        let at = there.column.checked_sub(cells.column)?;
                        shown.get(at as usize)
                    });
                    if let Some(value) = value {
                        series.kind = Kind::Series(format!("{}[{value}]", quote(&report.report)));
                    }
                }
                continue;
            }
            // Without the last row, and the last column if there is one.
            let side = pivot.has_side && pivot.first_row > 1;
            let end = |cells: Cells| {
                let is_last = side && cells.last_column == pivot.location.last_column;
                let is_total = pivot.has_total && cells.last_row == pivot.location.last_row;
                Cells {
                    last_row: cells.last_row - u32::from(is_total && cells.last_row > cells.row),
                    last_column: cells.last_column
                        - u32::from(is_last && cells.last_column > cells.column),
                    ..cells
                }
            };
            let of_sheet = |cells: Cells| match sheet == own {
                true => cells.to_string(),
                false => format!("{}!{cells}", quote(&known.sheets[sheet])),
            };
            thing.kind = Kind::Window(of_sheet(end(cells)));
            for series in &mut thing.things {
                if let Kind::Series(from) = &series.kind
                    && let Some((there, cells)) = cells_of(from, own, known)
                    && there == sheet
                {
                    series.kind = Kind::Series(of_sheet(end(cells)));
                }
            }
        }
    }
}
