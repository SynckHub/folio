//! What a formula is calculated from.

use std::collections::{HashMap, HashSet};

use ironcalc_base::expressions::types::CellReferenceIndex;
use sheet_format::{Area, Cells};

use crate::{
    answers::State,
    book::{Book, Step, stored_text},
    doc::{Doc, Id, Item, Kind, Section},
    fields::{FIELD, field_in},
    formula::{Piece, pieces, unquote},
    saved::asks_by_chance,
    words::{At, Words},
};

/// A cell: section, row and column.
pub type Place = (Id, u32, u32);

/// What a formula looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    Cells(Id, Cells),
    Column(Id, u32),
}

impl Source {
    pub(crate) fn section(self) -> Id {
        match self {
            Source::Cells(id, _) | Source::Column(id, _) => id,
        }
    }
}

/// Whether nothing is new but how many rows and columns the grids have.
fn only_sizes_differ(before: &Doc, now: &Doc) -> bool {
    if before == now {
        return true;
    }
    let mut now = now.clone();
    for section in now.sections_mut() {
        let there = before.section(section.id).and_then(Section::grid);
        if let (Kind::Grid(grid), Some(there)) = (&mut section.kind, there) {
            (grid.rows, grid.columns) = (there.rows, there.columns);
        }
    }
    *before == now
}

impl Book {
    /// Whether something that was done since `before` can change a result, or a
    /// look that depends on values. It is no only if values were typed that
    /// nothing reads, and yes whenever that is not sure.
    pub(crate) fn can_change_results(&mut self, before: &Step) -> bool {
        if !self.again.is_empty() || !only_sizes_differ(&before.doc, &self.doc) {
            return true;
        }
        let Some(typed) = self.now.typed_since(&before.snapshot) else {
            return true;
        };
        let has_reports = self.doc.sections().any(|s| s.report().is_some());
        let doc = self.doc.clone();
        for section in doc.sections() {
            let sheet = self.sheet(section.id);
            let is_typed = |cells: &Cells| {
                typed.iter().any(|typed| {
                    typed.left.sheet == sheet
                        && typed.left.row as u32 <= cells.last_row
                        && typed.right.row as u32 >= cells.row
                        && typed.left.column as u32 <= cells.last_column
                        && typed.right.column as u32 >= cells.column
                })
            };
            let asks = section.report().map(|report| &report.sql);
            if asks.is_some_and(|sql| asks_by_chance(sql)) {
                return true;
            }
            // A question can be about any table, and some name a grid.
            if has_reports
                && (section.grid().is_none() || self.is_asked(section.id))
                && typed.iter().any(|t| t.left.sheet == sheet)
            {
                return true;
            }
            let mut scales = self.scales(section).into_iter();
            if scales.any(|(areas, _)| areas.iter().any(is_typed)) {
                return true;
            }
            let conditions = self.conditions(section);
            let (rows, columns) = section.size();
            // One for whole columns is about more cells now.
            let is_larger =
                before.doc.section(section.id).map(Section::size) != Some((rows, columns));
            if is_larger && !conditions.is_empty() {
                return true;
            }
            for (cells, _, _, formula) in conditions {
                let Some(cells) = cells.within(rows, columns) else {
                    continue;
                };
                let corner = |row: u32, column: u32| CellReferenceIndex {
                    sheet,
                    row: row as i32,
                    column: column as i32,
                };
                let first = corner(cells.row, cells.column);
                let last = corner(cells.last_row, cells.last_column);
                if is_typed(&cells)
                    || self
                        .model
                        .can_change_in_cells(&formula, first, last, &typed)
                {
                    return true;
                }
            }
        }
        self.model.can_change_results(&typed)
    }

    /// Calculates what did not have to be, and compares it with what there is.
    #[cfg(debug_assertions)]
    pub(crate) fn assert_results(&mut self) {
        use ironcalc_base::types::{Cell, FormulaValue};
        use std::borrow::Cow;

        let (marks, calculated) = (self.marks.clone(), self.calculated);
        let there = self.model.snapshot(Some(&self.now));
        self.set_loops();
        self.calculate();
        let now = self.model.snapshot(Some(&there));
        for sheet in 0..there.sheet_count() as u32 {
            let cells = there.cells(sheet).zip(now.cells(sheet));
            // One formula of many cells says of which it was first read, if it cannot be.
            let without_words = |cell: &Option<Cow<Cell>>| {
                let mut cell = cell.as_deref().cloned();
                if let Some(Cell::CellFormula {
                    v: FormulaValue::Error { d, .. },
                    ..
                }) = &mut cell
                {
                    d.m.clear();
                }
                cell
            };
            let other = cells.and_then(|(a, b)| {
                let mut all = a.differences(b);
                all.find(|(_, _, a, b)| without_words(a) != without_words(b))
            });
            assert!(other.is_none(), "a result is another one: {other:?}");
        }
        assert!(
            self.marks == marks,
            "a look that depends on values is another one"
        );
        self.calculated = calculated;
    }

    /// The sources of a formula as the engine has it. Those that are found only
    /// when it is calculated, as with `OFFSET`, are not here.
    pub(crate) fn sources(&self, formula: &str, own: Id) -> Vec<Source> {
        self.sources_with(formula, own, false)
    }

    /// The sources of a formula, also a report that does not have what it wants:
    /// it can have it as soon as it is answered.
    pub(crate) fn sources_and_late(&self, formula: &str, own: Id) -> Vec<Source> {
        self.sources_with(formula, own, true)
    }

    fn sources_with(&self, formula: &str, own: Id, late: bool) -> Vec<Source> {
        let is_late = |section: &Section| late && section.report().is_some();
        let mut sources = Vec::new();
        for piece in pieces(formula) {
            match piece {
                Piece::Reference { sheet, cells } => {
                    let section = match sheet {
                        None => self.doc.section(own),
                        Some(sheet) => self.doc.named(&unquote(sheet)),
                    };
                    let Some(section) = section else { continue };
                    let (rows, columns) = section.size();
                    if is_late(section) {
                        sources.push(Source::Cells(section.id, Cells::cell(1, 1)));
                    }
                    if let Some(cells) = Area::parse(&cells.replace('$', ""))
                        .and_then(|area| area.within(rows, columns))
                    {
                        sources.push(Source::Cells(section.id, cells));
                    }
                }
                Piece::Name(name) => sources.extend(self.sources_of_name(name, late)),
                Piece::Column {
                    table: Some(table), ..
                } => {
                    let section = self.doc.named(&unquote(table));
                    if let Some(section) = section.filter(|section| is_late(section)) {
                        sources.push(Source::Cells(section.id, Cells::cell(1, 1)));
                    }
                }
                _ => {}
            }
        }
        sources
    }

    fn sources_of_name(&self, name: &str, late: bool) -> Vec<Source> {
        if let Some(item) = name.strip_prefix("_n") {
            let item: Option<Item> = item.parse().ok();
            return item.map_or_else(Vec::new, |item| {
                self.sources_with(&self.item(item), 0, late)
            });
        }
        if field_in(name).is_some() {
            // It never needs itself: only a cell on the way can close a circle.
            let formula = self.formula_of_name(name).unwrap_or_default();
            return self.sources_with(formula, 0, late);
        }
        let rest = name.strip_prefix("_q").or(name.strip_prefix("_r"));
        let mut parts = rest.unwrap_or_default().split('.');
        let Some(section) = parts
            .next()
            .and_then(|id| self.doc.section(id.parse().ok()?))
        else {
            return Vec::new();
        };
        if late && section.report().is_some() {
            return vec![Source::Cells(section.id, Cells::cell(1, 1))];
        }
        let place = |key: &str| {
            let key: u32 = key.parse().ok()?;
            section
                .columns()
                .iter()
                .position(|column| column.key == key)
        };
        let (first, last) = match (parts.next(), parts.next()) {
            (Some("h"), _) => return Vec::new(),
            (Some(first), last) if first != "a" => {
                let first = place(first);
                (first, last.map_or(first, place))
            }
            _ => (Some(0), section.columns().len().checked_sub(1)),
        };
        let (Some(first), Some(last)) = (first, last) else {
            return Vec::new();
        };
        let columns = &section.columns()[first.min(last)..=first.max(last)];
        columns
            .iter()
            .map(|column| Source::Column(section.id, column.key))
            .collect()
    }

    /// The formula of a cell as the engine has it.
    pub(crate) fn raw_formula(&self, (id, row, column): Place) -> Option<String> {
        let cell = self.worksheet(id).cell(row as i32, column as i32)?;
        cell.get_formula()?;
        let text = self
            .model
            .get_localized_cell_content(self.sheet(id), row as i32, column as i32)
            .ok()?;
        Some(text.strip_prefix('=').unwrap_or(&text).into())
    }

    fn cells_of(&self, source: Source) -> Option<(Id, Cells)> {
        match source {
            Source::Cells(id, cells) => Some((id, cells)),
            Source::Column(id, key) => {
                let section = self.doc.section(id)?;
                let index = section.columns().iter().position(|c| c.key == key)?;
                let column = index as u32 + 1;
                let (last_row, _) = section.size();
                (last_row > 1).then_some((
                    id,
                    Cells {
                        row: 2,
                        column,
                        last_row,
                        last_column: column,
                    },
                ))
            }
        }
    }

    /// The cells that a formula, as the engine has it, looks at.
    pub(crate) fn cells_of_sources(&self, formula: &str, own: Id) -> Vec<(Id, Cells)> {
        let sources = self.sources(formula, own).into_iter();
        sources.filter_map(|source| self.cells_of(source)).collect()
    }

    /// The cells that the formula of a cell looks at.
    pub fn read_by(&self, place: Place) -> Vec<(Id, Cells)> {
        let text = self.raw_formula(place).unwrap_or_default();
        self.cells_of_sources(&text, place.0)
    }

    /// The same for a person who looks at this one cell: in a calculated column,
    /// the cells of its record and not the whole columns.
    pub fn precedents(&self, place: Place) -> Vec<(Id, Cells)> {
        let (id, row, column) = place;
        let table = self.doc.section(id).and_then(Section::table);
        let calculated = table.and_then(|table| table.columns.get(column as usize - 1)?.formula);
        match calculated {
            Some(_) if row < 2 => Vec::new(),
            Some(item) => self.read_by_records(id, &self.item(item), Cells::cell(row, column)),
            None => self.read_by(place),
        }
    }

    /// The cells with a formula among these.
    pub fn formulas_among(&self, id: Id, cells: Cells) -> Vec<Place> {
        self.formulas_in(&[Source::Cells(id, cells)])
    }

    /// The formula of a cell after each step of its calculation, first as it is
    /// written and last its value.
    pub fn steps_of(&mut self, place: Place) -> Option<Vec<String>> {
        /// More than anyone reads.
        const MOST: usize = 300;
        let (id, row, column) = place;
        let formula = self.raw_formula(place)?;
        let at = match self.doc.section(id)?.table() {
            Some(_) => At::Item(id),
            None => At::Cell(id),
        };
        let sheet = self.sheet(id);
        let steps = self
            .model
            .formula_steps(sheet, &formula, (row as i32, column as i32), MOST);
        // To see how a formula is calculated changes no other.
        self.model.restore(&self.now);
        self.write_as_usual();
        let words = Words::new(&self.doc);
        let written = |step: String| words.external(&step, at);
        Some(steps.ok()?.into_iter().map(written).collect())
    }

    /// The cells whose formulas look at any of these. A calculated column is
    /// told by its first record.
    pub fn readers(&self, id: Id, cells: Cells) -> Vec<Place> {
        let readers = self.readers_of(&[(id, cells)]);
        readers.into_iter().map(|(_, reader)| reader).collect()
    }

    /// The same for several, each with the one of them that it looks at.
    pub fn readers_of(&self, sources: &[(Id, Cells)]) -> Vec<(usize, Place)> {
        let mut readers = Vec::new();
        for section in self.doc.sections() {
            if section.report().is_some() {
                continue;
            }
            for (row, column, cell) in self.worksheet(section.id).sheet_data.cells() {
                let place = (section.id, row as u32, column as u32);
                if !cell.has_formula() || section.table().is_some() && row > 2 {
                    continue;
                }
                let reads = self.read_by(place);
                if reads.is_empty() {
                    continue;
                }
                for (index, (id, cells)) in sources.iter().enumerate() {
                    let looks = |(of, there): &(Id, Cells)| of == id && there.intersects(cells);
                    if reads.iter().any(looks) {
                        readers.push((index, place));
                    }
                }
            }
        }
        readers
    }

    /// All the cells that some come from, with themselves: through formulas,
    /// reports, and answers with the documents of the folio that they are from.
    pub(crate) fn origins(&self, mut wait: Vec<(Id, Cells)>) -> HashSet<(Id, Cells)> {
        let mut origins = HashSet::new();
        let mut formulas: HashSet<Place> = HashSet::new();
        let mut documents: HashSet<usize> = HashSet::new();
        while let Some((id, cells)) = wait.pop() {
            if !origins.insert((id, cells)) {
                continue;
            }
            let Some(section) = self.doc.section(id) else {
                continue;
            };
            if section.report().is_some() {
                let read = self.read_by_report(id).unwrap_or_default().into_iter();
                wait.extend(read.filter_map(|source| self.cells_of(source)));
                continue;
            }
            let Some(table) = section.table() else {
                for place in self.formulas_in(&[Source::Cells(id, cells)]) {
                    if formulas.insert(place) {
                        wait.extend(self.read_by(place));
                    }
                }
                continue;
            };
            let rows = cells.row.max(2)..=cells.last_row;
            if rows.is_empty() {
                continue;
            }
            for number in cells.column..=cells.last_column {
                let Some(column) = table.columns.get(number as usize - 1) else {
                    continue;
                };
                if let Some(item) = column.formula {
                    wait.extend(self.read_by_records(id, &self.item(item), cells));
                }
                let Some(question) = self.question(id, number) else {
                    continue;
                };
                for row in rows.clone() {
                    if self.answered(&question, row).state == State::ByPerson {
                        continue;
                    }
                    let reads = question.reads.iter();
                    wait.extend(reads.map(|read| (id, Cells::cell(row, *read))));
                    for (_, document) in self.documents_read(&question, row) {
                        if documents.insert(document) {
                            wait.extend(self.shown_by(document));
                        }
                    }
                }
            }
        }
        origins
    }

    /// What the formula of a column reads for these records of its table.
    fn read_by_records(&self, id: Id, formula: &str, records: Cells) -> Vec<(Id, Cells)> {
        let of_record = format!("_r{id}.");
        let mut read = Vec::new();
        for piece in pieces(formula) {
            let key = match piece {
                Piece::Name(name) => name.strip_prefix(&of_record),
                _ => None,
            };
            let Some(key) = key else {
                read.extend(self.cells_of_sources(&piece.to_string(), id));
                continue;
            };
            let column = key.parse().ok().map(|key| Source::Column(id, key));
            let cells = column.and_then(|column| self.cells_of(column));
            read.extend(cells.map(|(id, cells)| {
                let (row, last_row) = (records.row.max(2), records.last_row);
                (
                    id,
                    Cells {
                        row,
                        last_row,
                        ..cells
                    },
                )
            }));
        }
        read
    }

    /// The cells with formulas among the sources, in order.
    fn formulas_in(&self, sources: &[Source]) -> Vec<Place> {
        let mut found = Vec::new();
        for (id, cells) in sources.iter().filter_map(|source| self.cells_of(*source)) {
            let data = &self.worksheet(id).sheet_data;
            for row in cells.row..=cells.last_row {
                let between = data.cells_in_row_between(
                    row as i32,
                    cells.column as i32,
                    cells.last_column as i32,
                );
                let with = between.into_iter().filter(|(_, cell)| cell.has_formula());
                found.extend(with.map(|(column, _)| (id, row, column as u32)));
            }
        }
        found
    }

    /// The reports that need themselves, by what they read of tables whose
    /// formulas read them again.
    pub(crate) fn circles_of_reports(&self, reads: &HashMap<Id, Vec<Source>>) -> HashSet<Id> {
        let mut circles = HashSet::new();
        let mut mentions = HashMap::new();
        for (report, read) in reads {
            // Few are near a circle, and to go through all the cells of a large
            // model takes long.
            if !self.may_need_itself(*report, reads, &mut mentions) {
                continue;
            }
            let mut seen: HashSet<Place> = HashSet::new();
            let mut columns: HashSet<(Id, u32)> = HashSet::new();
            let mut wait: Vec<Source> = Vec::new();
            wait.extend(read);
            while let Some(source) = wait.pop() {
                let id = match source {
                    Source::Cells(id, _) => id,
                    Source::Column(id, key) => {
                        if !columns.insert((id, key)) {
                            continue;
                        }
                        id
                    }
                };
                if id == *report {
                    circles.insert(*report);
                    break;
                }
                if let Some(read) = reads.get(&id) {
                    wait.extend(read);
                    continue;
                }
                // The formula of a column is the same in all its records.
                if let Source::Column(id, key) = source
                    && let Some(section) = self.doc.section(id)
                    && let Some(item) = section
                        .columns()
                        .iter()
                        .find(|column| column.key == key)
                        .and_then(|column| column.formula)
                {
                    wait.extend(self.sources_and_late(&self.item(item), id));
                    continue;
                }
                for place in self.formulas_in(&[source]) {
                    if seen.insert(place)
                        && let Some(formula) = self.raw_formula(place)
                    {
                        wait.extend(self.sources_and_late(&formula, place.0));
                    }
                }
            }
        }
        circles
    }

    /// Whether a report can need itself, going by the sections that others
    /// mention, and not by their cells. `mentions` keeps what each does.
    fn may_need_itself(
        &self,
        report: Id,
        reads: &HashMap<Id, Vec<Source>>,
        mentions: &mut HashMap<Id, HashSet<Id>>,
    ) -> bool {
        let mut done = HashSet::new();
        let mut wait: Vec<Id> = reads[&report].iter().map(|s| s.section()).collect();
        while let Some(id) = wait.pop() {
            if id == report {
                return true;
            }
            if !done.insert(id) {
                continue;
            }
            match reads.get(&id) {
                Some(read) => wait.extend(read.iter().map(|source| source.section())),
                None => wait.extend(
                    mentions
                        .entry(id)
                        .or_insert_with(|| self.mentions(id))
                        .iter(),
                ),
            }
        }
        false
    }

    /// The sections that the formulas of a section can read, and maybe others.
    fn mentions(&self, id: Id) -> HashSet<Id> {
        let mut mentions = HashSet::new();
        let others: Vec<(Id, String, String)> = self
            .doc
            .sections()
            .map(|other| {
                let name = other.name.replace('\'', "''").to_lowercase();
                (other.id, name, format!("_q{}", other.id))
            })
            .collect();
        let mut names: HashSet<&str> = HashSet::new();
        let items: Vec<String> = match self.doc.section(id).and_then(Section::table) {
            // It has its formulas also without a record.
            Some(table) => {
                let items = table.columns.iter().filter_map(|column| column.formula);
                items.map(|item| self.item(item)).collect()
            }
            None => Vec::new(),
        };
        let formulas = self.worksheet(id).shared_formulas.iter().map(stored_text);
        for text in formulas.chain(items.iter().map(String::as_str)) {
            if !text.contains(['!', '_', '[']) {
                continue;
            }
            for (start, _) in text.match_indices(FIELD) {
                let is_in = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
                let end = text[start..].find(|c| !is_in(c));
                names.insert(&text[start..end.map_or(text.len(), |end| start + end)]);
            }
            for (start, _) in text.match_indices("_n") {
                let end = text[start + 2..].find(|c: char| !c.is_ascii_digit());
                names.insert(&text[start..end.map_or(text.len(), |end| start + 2 + end)]);
            }
            let text = text.to_lowercase();
            let read = others.iter().filter(|(_, name, hidden)| {
                text.contains(name.as_str()) || text.contains(hidden.as_str())
            });
            mentions.extend(read.map(|(id, _, _)| *id));
        }
        let sources = names
            .into_iter()
            .flat_map(|name| self.sources_of_name(name, true));
        mentions.extend(sources.map(Source::section));
        mentions.remove(&id);
        mentions
    }

    /// The loop that a cell with `#CIRC!` is in, from it and back to it, or the
    /// one that it needs.
    pub fn loop_of(&self, place: Place) -> Vec<Place> {
        // Depth first, by what each formula needs, as the engine does.
        let mut path: Vec<(Place, Vec<Place>)> = Vec::new();
        let mut done: HashSet<Place> = HashSet::new();
        let needs = |place: Place| -> Vec<Place> {
            let formula = self.raw_formula(place).unwrap_or_default();
            let mut needs = self.formulas_in(&self.sources(&formula, place.0));
            // Only what is wrong too can be in it.
            needs.retain(|place| self.is_circular(*place));
            needs.reverse();
            needs
        };
        path.push((place, needs(place)));
        while let Some((_, next)) = path.last_mut() {
            let Some(next) = next.pop() else {
                if let Some((place, _)) = path.pop() {
                    done.insert(place);
                }
                continue;
            };
            if let Some(start) = path.iter().position(|(place, _)| *place == next) {
                let mut found: Vec<Place> = path[start..].iter().map(|(place, _)| *place).collect();
                found.push(next);
                return found;
            }
            if !done.contains(&next) {
                let more = needs(next);
                path.push((next, more));
            }
        }
        Vec::new()
    }

    pub(crate) fn is_circular(&self, (id, row, column): Place) -> bool {
        let cell = self.worksheet(id).cell(row as i32, column as i32);
        cell.is_some_and(|cell| {
            crate::book::is_error(&cell) == Some(ironcalc_base::expressions::token::Error::CIRC)
        })
    }
}
