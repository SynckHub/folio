//! Everything that is wrong in a workbook, or that who reads it should know.

use std::collections::{BTreeMap, HashSet};

use ironcalc_base::types::{Cell, FormulaValue, SpillValue, StoredFormula};
use sheet_format::{
    Area, Attribute, Cells, Column, Input, Kind as Type, Miscount, cell_name, why_unknown,
};

use crate::{
    book::{Book, is_error},
    doc::{Block, Id, Kind, Section},
    fields::field_in,
    formula::{Part, Piece, is_function, part, pieces, quote},
    saved::Difference,
    sql::shows_a_date,
    trace::Place,
    words::{At, Words, area_of},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Trouble {
    /// A section that cannot be read.
    Unreadable,
    /// Rows, columns or values that were put in the text by hand, so that others
    /// may be out of their place.
    Miscounted,
    /// Formulas that need themselves.
    Loop,
    /// An intended loop that does not settle.
    Unsettled,
    /// A formula that cannot be read, or that gives an error.
    Error,
    /// A report without an answer.
    Unanswered,
    /// A question for an AI that cannot be asked.
    Question,
    /// A check that is not true.
    Check,
    /// A value that is not of the kind of its column, or not in its list.
    Unfit,
    /// A word about looks that is not known, and does nothing.
    Unknown,
    /// A chart whose numbers it cannot draw.
    NotDrawn,
    /// A result that is not the one that was saved.
    Saved,
    /// What an AI has still to answer, or where its answers come from.
    Answers,
    /// Something else than the formula of its neighbours.
    TypedOver,
    /// A number that is a text, as those of a column that does not say
    /// `number`, or one that a sum stops short of.
    LeftOut,
    /// It changes by itself: `TODAY`, `RAND`.
    Changing,
}

impl Trouble {
    /// Whether it is wrong, and not only good to know.
    pub fn is_wrong(self) -> bool {
        !matches!(
            self,
            Trouble::Answers | Trouble::TypedOver | Trouble::LeftOut | Trouble::Changing
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub trouble: Trouble,
    pub tab: usize,
    /// The section and its cells, if it is about some.
    pub place: Option<(Id, Option<Cells>)>,
    /// `Sellers!C4`
    pub name: String,
    pub message: String,
}

/// More of the same than this are only counted.
const MANY: usize = 5;

/// A value as somebody wrote it.
fn plain(value: &Input) -> String {
    value.as_text().map_or_else(|| value.write(), str::to_owned)
}

impl Book {
    /// `Sellers!C4`
    pub fn place_name(&self, (id, row, column): Place) -> String {
        let name = self.section(id).map(|s| s.name.as_str()).unwrap_or("?");
        format!("{}!{}", quote(name), cell_name(row, column))
    }

    pub fn findings(&self) -> Vec<Finding> {
        let mut findings = Vec::new();
        let words = Words::new(&self.doc);
        let starts = self.starts_of_errors();
        for (tab, there) in self.doc.tabs.iter().enumerate() {
            let mut line = 0;
            for block in &there.blocks {
                match block {
                    Block::Space(text) => line += text.matches('\n').count(),
                    Block::Broken(text, problem) => {
                        let first = text.lines().next().unwrap_or("").trim_start_matches(':');
                        let first = first.split('{').next().unwrap_or("").trim();
                        findings.push(Finding {
                            trouble: Trouble::Unreadable,
                            tab,
                            place: None,
                            name: first.into(),
                            message: format!("line {}: {}", problem.line, problem.message),
                        });
                        line += text.matches('\n').count();
                    }
                    Block::Section(section) => {
                        self.check_section(tab, section.id, &words, &starts, &mut findings);
                    }
                }
            }
            let _ = line;
        }
        if !self.settled {
            let grids = self
                .doc
                .sections()
                .filter(|section| section.grid().is_some_and(|grid| !grid.loops.is_empty()));
            for section in grids {
                let tab = self.doc.place(section.id).map_or(0, |(tab, _)| tab);
                findings.push(Finding {
                    trouble: Trouble::Unsettled,
                    tab,
                    place: Some((section.id, None)),
                    name: quote(&section.name),
                    message: "the loop does not settle: each round gives other results".into(),
                });
            }
        }
        findings.sort_by_key(|finding| finding.trouble);
        for of_section in self.differences().chunk_by(|a, b| a.place.0 == b.place.0) {
            let id = of_section[0].place.0;
            let Some((tab, _)) = self.doc.place(id) else {
                continue;
            };
            let mut add = |cells, name, message| {
                findings.push(Finding {
                    trouble: Trouble::Saved,
                    tab,
                    place: Some((id, cells)),
                    name,
                    message,
                });
            };
            for Difference { place, saved, now } in of_section.iter().take(MANY) {
                add(
                    Some(Cells::cell(place.1, place.2)),
                    self.place_name(*place),
                    format!(
                        "saved as {saved}, now {now}, and nobody changed the text: look at its formula. The next change saves the new result"
                    ),
                );
            }
            if of_section.len() > MANY {
                let more = of_section.len() - MANY;
                let name = self.section(id).map(|s| quote(&s.name)).unwrap_or_default();
                add(
                    None,
                    name,
                    format!("{more} more results are not as they were saved"),
                );
            }
        }
        findings
    }

    /// The cells with an error that is not only the one of a cell they read.
    /// Empty if every error comes from another one, as in a loop.
    fn starts_of_errors(&self) -> HashSet<Place> {
        let mut errors: HashSet<Place> = HashSet::new();
        for section in self.doc.sections() {
            let (rows, columns) = section.size();
            let cells = self.worksheet(section.id).sheet_data.cells();
            errors.extend(cells.filter_map(|(row, column, cell)| {
                let (row, column) = (row as u32, column as u32);
                let is_there = row <= rows && column <= columns;
                (is_there && is_error(&cell).is_some()).then_some((section.id, row, column))
            }));
        }
        let has_error = |(id, cells): &(Id, Cells)| {
            if (errors.len() as u64) < cells.count() {
                let mut errors = errors.iter();
                errors.any(|(of, row, column)| of == id && cells.contains(*row, *column))
            } else {
                let mut cells = cells.iter();
                cells.any(|(row, column)| errors.contains(&(*id, row, column)))
            }
        };
        let starts = errors.iter().filter(|place| {
            let read = self.read_by(**place);
            !read.iter().any(has_error)
        });
        starts.copied().collect()
    }

    fn check_section(
        &self,
        tab: usize,
        id: Id,
        words: &Words,
        starts: &HashSet<Place>,
        findings: &mut Vec<Finding>,
    ) {
        let Ok(section) = self.section(id) else {
            return;
        };
        let name = quote(&section.name);
        let mut add = |trouble: Trouble, cells: Option<Cells>, message: String| {
            findings.push(Finding {
                trouble,
                tab,
                place: Some((id, cells)),
                name: match cells {
                    Some(cells) => format!("{name}!{cells}"),
                    None => name.clone(),
                },
                message,
            });
        };
        let (rows, columns) = section.size();
        let miscounts = match section.grid() {
            Some(grid) => grid.miscounts(),
            None => section.miscounts.clone(),
        };
        for miscount in &miscounts {
            let cells = match miscount {
                Miscount::Record { record, .. } => Area::Rows {
                    first: record + 1,
                    last: record + 1,
                }
                .within(rows, columns),
                _ => None,
            };
            add(Trouble::Miscounted, cells, explain_miscount(miscount));
        }
        for (cells, words) in self.unknown_words(section) {
            for word in words {
                add(Trouble::Unknown, cells, why_unknown(word));
            }
        }
        for (cells, is_place, message) in self.thing_troubles(id) {
            let trouble = match is_place {
                true => Trouble::NotDrawn,
                false => Trouble::Unknown,
            };
            let cells = (!section.is_charts()).then_some(cells);
            add(trouble, cells, message);
        }
        for message in self.button_troubles(section) {
            add(Trouble::Unknown, None, message);
        }
        for (trouble, cells, message) in self.rule_troubles(section, words) {
            add(trouble, cells, message);
        }
        let sheet = self.worksheet(id);
        if section.note().is_some() {
            self.check_note(section, &mut |trouble, message| add(trouble, None, message));
        }
        if !section.has_cells() {
            return;
        }
        if let Kind::Report(report) = &section.kind {
            if let Some(problem) = &report.problem {
                add(Trouble::Unanswered, None, problem.clone());
            }
            if let Some((cells, message)) = self.errors_of_formula(id, words) {
                add(Trouble::Error, Some(cells), message);
            }
            for column in section.columns() {
                if let Some(total) = column.look.get(Attribute::Total) {
                    let message = format!(
                        "`total={total}` of `{}` does nothing in a report: write `totals below` above its question",
                        column.name
                    );
                    add(Trouble::Unknown, None, message);
                }
            }
            return;
        }

        // Errors, by the column where they are.
        let mut errors: Vec<(Cells, String, String)> = Vec::new();
        let mut others = 0;
        let mut loops: Vec<Vec<Place>> = Vec::new();
        let mut changing: Vec<Cells> = Vec::new();
        let volatile: Vec<bool> = sheet
            .shared_formulas
            .iter()
            .map(|formula| {
                let text = match formula {
                    StoredFormula::Valid(text) => text,
                    StoredFormula::Invalid(_) => return false,
                };
                pieces(text).iter().any(|piece| {
                    matches!(piece, Piece::Function(name) if ["TODAY", "NOW", "RAND", "RANDBETWEEN", "RANDARRAY"].iter().any(|v| v.eq_ignore_ascii_case(name)))
                })
            })
            .collect();
        for (row, column, cell) in sheet.sheet_data.cells() {
            let (row, column) = (row as u32, column as u32);
            if row > rows || column > columns {
                continue;
            }
            let at = Cells::cell(row, column);
            if cell
                .get_formula()
                .is_some_and(|formula| volatile[formula as usize])
            {
                match changing.last_mut() {
                    Some(last) if last.column == column && last.last_row + 1 == row => {
                        last.last_row = row;
                    }
                    _ => changing.push(at),
                }
            }
            let Some(error) = is_error(&cell) else {
                continue;
            };
            let error = error.to_string();
            if error == "#CIRC!" {
                if loops
                    .iter()
                    .flatten()
                    .any(|place| *place == (id, row, column))
                {
                    continue;
                }
                let circle = self.loop_of((id, row, column));
                if circle.contains(&(id, row, column)) {
                    loops.push(circle);
                    continue;
                }
                if !circle.is_empty() {
                    // It only needs a cell of the loop.
                    continue;
                }
            }
            if !starts.is_empty() && !starts.contains(&(id, row, column)) {
                others += 1;
                continue;
            }
            let input = self.input_with(words, id, row, column);
            let said = match &input {
                // One that was typed is meant.
                Input::Error(_) => continue,
                Input::Formula(formula) => {
                    let message = self.why(formula, id, &error);
                    format!("={formula}{message}")
                }
                _ => String::new(),
            };
            let near = errors.iter_mut().find(|(cells, same, _)| {
                *same == error && cells.last_row + 1 == row && cells.column == column
            });
            match near {
                Some((cells, _, _)) => cells.last_row = row,
                None => errors.push((at, error, said)),
            }
        }
        for circle in loops {
            let steps = circle.iter().enumerate().flat_map(|(step, place)| {
                let next = circle.get(step + 1);
                let fields = next.map(|next| self.fields_between(*place, *next));
                std::iter::once(self.place_name(*place)).chain(fields.into_iter().flatten())
            });
            let names: Vec<_> = steps.collect();
            let (_, row, column) = circle[0];
            let more = if names.len() > 9 {
                let rest = names.len() - 9;
                let short = [&names[..8], &names[names.len() - 1..]].concat();
                format!("{} (and {rest} more)", short.join(" → "))
            } else {
                names.join(" → ")
            };
            let message = match &circle[..] {
                [first, rest @ ..]
                    if names.len() == circle.len() && rest.iter().all(|place| place == first) =>
                {
                    "it needs its own result".into()
                }
                _ => format!("these need each other: {more}"),
            };
            add(Trouble::Loop, Some(Cells::cell(row, column)), message);
        }
        let count = errors.len();
        for (cells, error, said) in errors.into_iter().take(20) {
            let message = if said.is_empty() {
                error
            } else {
                format!("{error} from {said}")
            };
            add(Trouble::Error, Some(cells), message);
        }
        if count > 20 {
            add(Trouble::Error, None, format!("{} more errors", count - 20));
        }
        if others > 0 {
            let cells = if others == 1 {
                "1 cell shows"
            } else {
                &format!("{others} cells show")
            };
            let message = format!("{cells} the error of another cell");
            add(Trouble::Error, None, message);
        }
        for cells in changing.into_iter().take(MANY) {
            let input = self.input_with(words, id, cells.row, cells.column);
            let message = format!("{} changes by itself", input.write());
            add(Trouble::Changing, Some(cells), message);
        }

        match &section.kind {
            Kind::Grid(grid) => {
                for item in &grid.checks {
                    let text = words.external(&self.item(*item), At::Item(id));
                    let cell = self.model.workbook.worksheets[0].cell(*item, 1);
                    let value = cell.map_or(Input::Empty, |cell| self.value_of(&cell));
                    let cells = first_cell(&text);
                    match explain_check(&text, &value) {
                        None => {}
                        Some(message) => add(Trouble::Check, cells, message),
                    }
                }
                let lists = grid.choices.iter().map(|(item, _)| {
                    area_of(&self.item(*item)).and_then(|area| area.within(rows, columns))
                });
                let lists: Vec<Cells> = lists.flatten().collect();
                for (index, cells) in lists.iter().enumerate() {
                    for (row, column) in cells.iter().take(10_000) {
                        // A later list has taken its place.
                        let later = &lists[index + 1..];
                        if later.iter().any(|cells| cells.contains(row, column)) {
                            continue;
                        }
                        let value = self.value(id, row, column);
                        if !self.is_choice(id, row, column, &value) {
                            add(
                                Trouble::Unfit,
                                Some(Cells::cell(row, column)),
                                format!("`{}` is not in the list", value.write()),
                            );
                        }
                    }
                }
                self.check_kinds(id, &mut add);
                self.check_neighbours(id, words, &mut add);
                self.check_left_out(id, words, &mut add);
            }
            Kind::Table(table) => {
                self.check_records(section, &mut add);
                for (index, column) in (1u32..).zip(&table.columns) {
                    if column.is_calculated() {
                        continue;
                    }
                    if let Some(message) = text_with_a_number_format(&column.typed()) {
                        let name = Cells::cell(1, index);
                        add(Trouble::LeftOut, Some(name), message);
                    }
                    let wrong = self.misfits(id, index);
                    if let Some(first) = wrong.first() {
                        let value = plain(&self.value(id, *first, index));
                        let more = match wrong.len() - 1 {
                            0 => String::new(),
                            more => format!(", and {more} more"),
                        };
                        add(
                            Trouble::Unfit,
                            Some(Cells::cell(*first, index)),
                            match column.typed().kind() {
                                Type::Text => {
                                    format!("`{value}` does not fit `{}`{more}", column.name)
                                }
                                kind => format!(
                                    "`{value}` does not fit `{}`, which takes {}{more}",
                                    column.name,
                                    kind.takes()
                                ),
                            },
                        );
                    }
                }
                self.check_questions(section, &mut add);
                self.check_found(section, &mut add);
                for (index, item) in table.checks.iter().enumerate() {
                    let text = words.external(&self.item(*item), At::Item(id));
                    let column = (table.columns.len() + 1 + index) as u32;
                    let wrong: Vec<u32> = (2..=rows)
                        .filter(|row| {
                            let value = self.value(id, *row, column);
                            !matches!(value, Input::Boolean(true))
                                && !matches!(value, Input::Number(number, _) if number != 0.0)
                        })
                        .collect();
                    if let Some(first) = wrong.first() {
                        let more = match wrong.len() - 1 {
                            0 => String::new(),
                            more => format!(", nor in {more} more"),
                        };
                        let row = Area::Rows {
                            first: *first,
                            last: *first,
                        };
                        let cells = row.within(rows, columns);
                        add(
                            Trouble::Check,
                            cells,
                            format!("{text} is not true in row {first}{more}"),
                        );
                    }
                }
            }
            Kind::Text(_) | Kind::Report(_) | Kind::Charts(_) | Kind::Buttons(_) => {}
        }
    }

    /// The words about the looks and the options of a section that are not known.
    fn unknown_words<'a>(&self, section: &'a Section) -> Vec<(Option<Cells>, &'a [String])> {
        let (rows, columns) = section.size();
        let mut words = vec![(None, &section.unknown[..])];
        let heading = |name: &str| {
            let mut named = (1u32..).zip(section.columns());
            let at = named.find(|(_, column)| column.name.eq_ignore_ascii_case(name));
            at.map(|(index, _)| Cells::cell(1, index))
        };
        match &section.kind {
            Kind::Text(_) | Kind::Charts(_) | Kind::Buttons(_) => {}
            Kind::Grid(grid) => words.extend(grid.unknown.iter().map(|(item, words)| {
                let area = area_of(&self.item(*item));
                (area.and_then(|area| area.within(rows, columns)), &words[..])
            })),
            Kind::Report(report) => {
                let looks = report.looks.iter();
                words.extend(looks.map(|(name, look)| (heading(name), look.unknown())));
            }
            Kind::Table(table) => words.extend(
                (1u32..)
                    .zip(&table.columns)
                    .map(|(i, column)| (Some(Cells::cell(1, i)), column.look.unknown())),
            ),
        }
        words
    }

    /// More about an error than its name.
    pub(crate) fn why(&self, formula: &str, id: Id, error: &str) -> String {
        match error {
            "#ERROR!" => {
                for piece in pieces(formula) {
                    if let Piece::Column {
                        table: Some(table),
                        inside,
                    } = piece
                    {
                        let name = crate::formula::unquote(table);
                        let has_problem = |section: &Section| {
                            section.report().is_some_and(|r| r.problem.is_some())
                        };
                        if let Some(why) = self.is_text_only(&name) {
                            return format!(": {why}");
                        }
                        match self.doc.named(&name) {
                            Some(section) if has_problem(section) => {
                                return format!(": `{name}` has no answer");
                            }
                            None => return format!(": there is no table called `{name}`"),
                            Some(section) if section.grid().is_some() => {
                                return format!(": `{name}` is a grid, which has no named columns");
                            }
                            Some(section) => {
                                let missing = missing_column(section, inside);
                                if let Some(column) = missing {
                                    return format!(": `{name}` has no column `{column}`");
                                }
                            }
                        }
                    }
                }
                ": it cannot be read as a formula".into()
            }
            "#VALUE!" => {
                for piece in pieces(formula) {
                    if let Piece::Reference {
                        sheet: Some(sheet), ..
                    } = piece
                        && let Some(why) = self.is_text_only(&crate::formula::unquote(sheet))
                    {
                        return format!(": {why}");
                    }
                }
                String::new()
            }
            "#REF!" => {
                for piece in pieces(formula) {
                    if let Piece::Reference {
                        sheet: Some(sheet), ..
                    } = piece
                    {
                        let name = crate::formula::unquote(sheet);
                        if self.doc.named(&name).is_none() {
                            return format!(": there is no section called `{name}`");
                        }
                    }
                }
                String::new()
            }
            "#NAME?" => {
                let words = Words::new(&self.doc);
                let formula = words.internal(formula, At::Item(id));
                let all = pieces(&formula);
                for piece in &all {
                    if let Piece::Name(name) | Piece::Function(name) = piece
                        && let Some(field) = field_in(name)
                        && self.documents().fields.get(field).is_none()
                    {
                        return format!(": there is no field `{field}`");
                    }
                    if let &Piece::Name(name) = piece
                        && !name.starts_with('_')
                        && !name.eq_ignore_ascii_case("true")
                        && !name.eq_ignore_ascii_case("false")
                    {
                        return format!(": there is no name `{name}`");
                    }
                    if let &Piece::Function(name) = piece
                        && !name.starts_with('_')
                        && !is_function(name)
                        // `LET` can give a function a name.
                        && !all.contains(&Piece::Name(name))
                    {
                        return format!(": there is no function `{name}`");
                    }
                }
                String::new()
            }
            _ => String::new(),
        }
    }

    /// A value, or another formula, in a column of cells with one formula.
    fn check_neighbours(
        &self,
        id: Id,
        words: &Words,
        add: &mut dyn FnMut(Trouble, Option<Cells>, String),
    ) {
        let sheet = self.worksheet(id);
        let formula = |row: i32, column: i32| sheet.cell(row, column)?.get_formula();
        let mut found = 0;
        for (row, column, cell) in sheet.sheet_data.cells() {
            if row < 2 || matches!(*cell, Cell::EmptyCell { .. }) {
                continue;
            }
            for (before, after, two) in [
                ((row - 1, column), (row + 1, column), (row - 2, column)),
                ((row, column - 1), (row, column + 1), (row, column - 2)),
            ] {
                if before.1 < 1 {
                    continue;
                }
                let (Some(a), Some(b)) = (formula(before.0, before.1), formula(after.0, after.1))
                else {
                    continue;
                };
                // Three of the same around make it a pattern.
                let next = (2 * after.0 - row, 2 * after.1 - column);
                let third = two.0 >= 1 && two.1 >= 1 && formula(two.0, two.1) == Some(a)
                    || formula(next.0, next.1) == Some(a);
                if a == b && third && cell.get_formula() != Some(a) {
                    found += 1;
                    if found <= MANY {
                        let (row, column) = (row as u32, column as u32);
                        let input = self.input_with(words, id, row, column).write();
                        add(
                            Trouble::TypedOver,
                            Some(Cells::cell(row, column)),
                            format!("`{input}` is where the cells around it have one formula"),
                        );
                    }
                    break;
                }
            }
        }
    }

    /// Numbers that a person would think are counted, and are not: one that is a
    /// text below a number, and those between a sum and the cells that it adds.
    fn check_left_out(
        &self,
        id: Id,
        words: &Words,
        add: &mut dyn FnMut(Trouble, Option<Cells>, String),
    ) {
        let sheet = self.worksheet(id);
        let number = |row: u32, column: u32| {
            let cell = sheet.cell(row as i32, column as i32);
            cell.is_some_and(|cell| is_number(&cell))
        };
        let sums: Vec<bool> = sheet
            .shared_formulas
            .iter()
            .map(|formula| match formula {
                StoredFormula::Valid(text) => text
                    .get(..4)
                    .is_some_and(|t| t.eq_ignore_ascii_case("SUM(")),
                StoredFormula::Invalid(_) => false,
            })
            .collect();
        let mut found = 0;
        for (row, column, cell) in sheet.sheet_data.cells() {
            let (row, column) = (row as u32, column as u32);
            let message = if matches!(*cell, Cell::SharedString { .. }) {
                if row < 2 || !number(row - 1, column) {
                    continue;
                }
                let input = self.input_with(words, id, row, column);
                let Some(text) = input.as_text() else {
                    continue;
                };
                // `00123` and `+44` are not amounts.
                let code = text.starts_with('+')
                    || text.starts_with('0') && text.len() > 1 && !text.starts_with("0.");
                if code || !matches!(Input::parse(text), Input::Number(..)) {
                    continue;
                }
                format!(
                    "`'{text}` is a text and sums leave it out: write `{text}` if it is a number"
                )
            } else {
                if !cell.get_formula().is_some_and(|f| sums[f as usize]) {
                    continue;
                }
                let Input::Formula(formula) = self.input_with(words, id, row, column) else {
                    continue;
                };
                let Some(sum) = only_sum(&formula) else {
                    continue;
                };
                let below = sum.column == column && sum.last_column == column;
                let right = sum.row == row && sum.last_row == row;
                let between: Vec<(u32, u32)> = if below {
                    (sum.last_row + 1..row).map(|row| (row, column)).collect()
                } else if right {
                    let columns = sum.last_column + 1..column;
                    columns.map(|column| (row, column)).collect()
                } else {
                    continue;
                };
                // A tax or a subtotal of the same cells is rightly left out.
                let counts = |&(row, column): &(u32, u32)| {
                    number(row, column)
                        && match self.input_with(words, id, row, column) {
                            Input::Formula(formula) => !needs(&formula, sum),
                            _ => true,
                        }
                };
                if between.is_empty() || !between.iter().all(counts) {
                    continue;
                }
                let (first, last) = (between[0], between[between.len() - 1]);
                let left = Cells {
                    row: first.0,
                    column: first.1,
                    last_row: last.0,
                    last_column: last.1,
                };
                format!("`={formula}` stops before {left}, which has numbers too")
            };
            found += 1;
            if found <= MANY {
                add(Trouble::LeftOut, Some(Cells::cell(row, column)), message);
            }
        }
    }
}

/// A column is one of text unless it says another kind. One with a format of
/// numbers or dates was meant to say it.
fn text_with_a_number_format(column: &Column) -> Option<String> {
    let format = column.look.get(Attribute::Format)?;
    let kind = if shows_a_date(format) {
        Type::Date
    } else if format.contains(['0', '#']) {
        Type::Number
    } else {
        return None;
    };
    if column.kind() != Type::Text {
        return None;
    }
    let mut look = column.look.clone();
    look.set_kind(kind);
    Some(format!(
        "`{}` is a column of text, although it has a format of {kind}s: write `{} {}`",
        column.name,
        column.name,
        look.write(),
        kind = kind.word(),
    ))
}

impl Book {
    /// The cells of a grid with something else than what they are for.
    fn check_kinds(&self, id: Id, add: &mut impl FnMut(Trouble, Option<Cells>, String)) {
        let mut wrong: BTreeMap<(u32, String, &str), (u32, String, usize)> = BTreeMap::new();
        for (row, column, cell) in self.worksheet(id).sheet_data.cells() {
            let holds = self.kind_of_style(cell.get_style()).0;
            let (row, column) = (row as u32, column as u32);
            if holds == Type::Text || self.fits_cell(id, row, column) {
                continue;
            }
            let value = plain(&self.value_of(&cell));
            let found = wrong.entry((column, holds.word(), holds.takes()));
            found.or_insert((row, value, 0)).2 += 1;
        }
        for ((column, word, takes), (row, value, count)) in wrong {
            let more = match count - 1 {
                0 => String::new(),
                more => format!(", and {more} more below"),
            };
            add(
                Trouble::Unfit,
                Some(Cells::cell(row, column)),
                format!("`{value}` does not fit `{{{word}}}`, which takes {takes}{more}"),
            );
        }
    }
}

fn is_number(cell: &Cell) -> bool {
    matches!(
        cell,
        Cell::NumberCell { .. }
            | Cell::CellFormula {
                v: FormulaValue::Number(_),
                ..
            }
            | Cell::ArrayFormula {
                v: FormulaValue::Number(_),
                ..
            }
            | Cell::SpillCell {
                v: SpillValue::Number(_),
                ..
            }
    )
}

/// The cells of `SUM(B2:B7)`, of a formula that is only that.
fn only_sum(formula: &str) -> Option<Cells> {
    match pieces(formula).as_slice() {
        [
            Piece::Function(_),
            Piece::Other("("),
            Piece::Reference { sheet: None, cells },
            Piece::Other(")"),
        ] => Cells::parse(cells),
        _ => None,
    }
}

/// Whether a formula refers to some of these cells of its section.
fn needs(formula: &str, these: Cells) -> bool {
    pieces(formula).iter().any(|piece| match piece {
        Piece::Reference { sheet: None, cells } => Cells::parse(cells).is_none_or(|cells| {
            cells.row <= these.last_row
                && these.row <= cells.last_row
                && cells.column <= these.last_column
                && these.column <= cells.last_column
        }),
        _ => false,
    })
}

fn first_cell(text: &str) -> Option<Cells> {
    pieces(text).iter().find_map(|piece| match piece {
        Piece::Reference { sheet: None, cells } => Cells::parse(&cells.replace('$', "")),
        _ => None,
    })
}

fn explain_miscount(miscount: &Miscount) -> String {
    let count = |count: &u32, what: &str| match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    };
    let added = |said: &u32, has: &u32, what: &str| {
        format!(
            "says {} and has {has}: {what}s were added in the text, so formulas and looks may point at the wrong cells. Add them with `insert`, or write `{what}s={has}` once the formulas are right",
            count(said, what)
        )
    };
    match miscount {
        Miscount::Rows { said, has } => added(said, has, "row"),
        Miscount::Columns { said, has } => added(said, has, "column"),
        Miscount::Record {
            record,
            places,
            columns,
            more,
        } => {
            let more = match more {
                0 => String::new(),
                more => format!(", and {more} more are so"),
            };
            format!(
                "record {record} has {} for {}{more}: they may be in the wrong ones. Write a place for each column, an empty one as `| |`",
                count(places, "value"),
                count(columns, "column"),
            )
        }
    }
}

/// What to say of a check, unless it is true.
fn explain_check(text: &str, value: &Input) -> Option<String> {
    match value {
        Input::Boolean(true) => None,
        Input::Number(number, _) if *number != 0.0 => None,
        Input::Error(error) => Some(format!("{text} gives {error}")),
        _ => Some(format!("{text} is not true")),
    }
}

/// The first column that is asked for and is not there.
fn missing_column(section: &Section, inside: &str) -> Option<String> {
    let asked = match part(inside) {
        Some(Part::Column(name) | Part::ThisRecord(name)) => vec![name],
        Some(Part::Columns(first, last)) => vec![first, last],
        Some(_) => return None,
        None => return Some(inside.into()),
    };
    let is_there = |name: &str| {
        let name = name.to_lowercase();
        let mut columns = section.columns().iter();
        columns.any(|column| column.name.to_lowercase() == name)
    };
    asked.into_iter().find(|name| !is_there(name))
}
