//! What a report makes of its question or of its formula: the columns that come
//! from values, and the chart of some cells.

use std::collections::{BTreeMap, HashMap, HashSet, hash_map::Entry};

use folio_format::NumberFormat;
use sheet_format::{
    Attribute, Cells, ChartKind, Input, Look, Report as Written, Section as WrittenSection,
};
use slide_format::{Kind as Drawn, Thing};

use crate::{
    book::{Book, Result, is_error},
    doc::{Column, Id, Item, Kind, Report},
    edit::tidy,
    formula::quote,
    look::GENERAL,
    pivot,
    pivot::{Asked, EMPTY, Field, Of, Order, Part, Pivot, Question, Show, Sum, Value},
    screen::Line,
    sql::{Answer, Made, shows_a_date},
    trace::Source,
    view::formatted,
    words::{At, Words},
};

/// So many values of a column become columns at most.
const MOST: usize = 200;

fn is_date(input: &Input) -> bool {
    matches!(input, Input::Number(_, Some(format)) if shows_a_date(format))
}

fn is_same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A number as a chart writes it.
pub fn number_text(value: f64, format: &str, numbers: NumberFormat) -> String {
    let shown = formatted(&Input::Number(value, None), format, numbers);
    shown.text.trim().to_owned()
}

/// Names that differ from each other, also without regard to capitals.
pub(crate) fn distinct(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut taken = HashSet::new();
    let names = names.into_iter();
    names
        .map(|first| {
            let mut name = first.clone();
            let mut number = 2;
            while !taken.insert(name.to_lowercase()) {
                name = format!("{first} {number}");
                number += 1;
            }
            name
        })
        .collect()
}

/// A shown value as the name of a column, which a formula can write in brackets.
pub(crate) fn as_name(text: &str) -> String {
    let text = text.replace('[', "(").replace(']', ")");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Report {
    /// The values that went across, one for each of their columns.
    pub fn crossed(&self) -> &[Input] {
        &self.crossed
    }

    /// Whether the values that went across are called so.
    pub(crate) fn is_value(&self, name: &str) -> bool {
        let value = self.turned.as_ref();
        value.is_some_and(|(_, value)| value.to_lowercase() == name.to_lowercase())
    }

    /// The look that is written for a name.
    pub(crate) fn written_look(&self, name: &str) -> Look {
        let name = name.to_lowercase();
        let mut looks = self.looks.iter();
        let look = looks.find(|(of, _)| of.to_lowercase() == name);
        look.map(|(_, look)| look.clone()).unwrap_or_default()
    }

    /// What a column has from the values that went across.
    fn shared_look(&self, index: usize) -> Look {
        match &self.turned {
            Some((left, value)) if index >= *left => self.written_look(value),
            _ => Look::default(),
        }
    }

    /// Whether a column has the colour scale of all the values.
    pub(crate) fn shares_scale(&self, index: usize) -> bool {
        let name = &self.columns[index].name;
        let own = self.written_look(name);
        self.shared_look(index).get(Attribute::Scale).is_some()
            && (self.is_value(name) || own.get(Attribute::Scale).is_none())
    }

    fn whole_look(&self, index: usize) -> Look {
        let mut look = self.shared_look(index);
        look.extend(&self.written_look(&self.columns[index].name));
        tidy(&look)
    }

    pub(crate) fn looks_differ(&self) -> bool {
        (0..self.columns.len()).any(|index| self.columns[index].look != self.whole_look(index))
    }

    /// Gives the columns the looks that are written.
    pub(crate) fn give_looks(&mut self) {
        for index in 0..self.columns.len() {
            self.columns[index].look = self.whole_look(index);
        }
    }

    /// Writes the look of one column: only what is its own.
    pub(crate) fn set_look(&mut self, index: usize, look: &Look) {
        let shared = self.shared_look(index);
        let mut own = Look::default();
        for (attribute, value) in look.iter() {
            if shared.get(attribute) != Some(value) {
                own.set(attribute, value);
            }
        }
        if look.has_spelled_format()
            && let Some(format) = own.get(Attribute::Format).map(str::to_string)
        {
            own.set_spelled_format(&format);
        }
        for (attribute, _) in shared.iter() {
            if look.get(attribute).is_none() {
                own.set(attribute, attribute.default());
            }
        }
        let unknown = look.unknown().iter();
        let unknown = unknown.filter(|word| !shared.unknown().contains(word));
        own.add_unknown(&unknown.cloned().collect::<Vec<_>>());
        let name = self.columns[index].name.clone();
        let lower = name.to_lowercase();
        let there = self
            .looks
            .iter()
            .position(|(of, _)| of.to_lowercase() == lower);
        match (there, own.is_empty()) {
            (Some(at), true) => _ = self.looks.remove(at),
            (Some(at), false) => self.looks[at].1 = own,
            (None, true) => {}
            (None, false) => self.looks.push((name, own)),
        }
        self.give_looks();
    }

    /// Puts these colour scales, by the names of columns, in the place of all.
    pub(crate) fn set_scales(&mut self, scales: &[(String, String)]) {
        for (_, look) in &mut self.looks {
            // A column can go without the one of all the values.
            if look.get(Attribute::Scale) != Some(Attribute::Scale.default()) {
                look.remove(Attribute::Scale);
            }
        }
        for (name, scale) in scales {
            let lower = name.to_lowercase();
            let mut looks = self.looks.iter_mut();
            match looks.find(|(of, _)| of.to_lowercase() == lower) {
                Some((_, look)) => look.set(Attribute::Scale, scale),
                None => {
                    let mut look = Look::default();
                    look.set(Attribute::Scale, scale);
                    self.looks.push((name.clone(), look));
                }
            }
        }
        self.looks.retain(|(_, look)| !look.is_empty());
        self.give_looks();
    }

    /// The looks in the order of the columns, and then those that no column has
    /// now, which have none.
    pub(crate) fn looks_in_order(&self) -> Vec<(String, Look)> {
        let mut names: Vec<&str> = self.columns.iter().map(|c| c.name.as_str()).collect();
        if let Some((left, value)) = &self.turned {
            names.insert(*left, value);
        }
        let places: HashMap<String, usize> = (0..)
            .zip(names)
            .map(|(place, name)| (name.to_lowercase(), place))
            .collect();
        let mut looks = self.looks.clone();
        looks.sort_by_cached_key(|(name, _)| {
            let place = places.get(&name.to_lowercase());
            (place.copied().unwrap_or(usize::MAX), name.clone())
        });
        looks
    }
}

impl Book {
    /// Its formula, when the names in it are known.
    pub(crate) fn fill_report(&mut self, id: Id, report: &Written) {
        if report.note.is_some() {
            self.mark_note(id, true);
        }
        let item = self.doc.section(id).and_then(|section| {
            let report = section.report()?;
            report.formula
        });
        if let (Some(item), Some(formula)) = (item, &report.formula) {
            let words = Words::new(&self.doc);
            let formula = self.internal(&words, formula, At::Item(id));
            self.set_item(item, &formula, false);
        }
    }

    /// The formula of a report as it is written, without `=`.
    pub fn report_formula(&self, id: Id) -> Option<String> {
        let item = self.section(id).ok()?.report()?.formula?;
        let words = Words::new(&self.doc);
        Some(words.external(&self.item(item), At::Item(id)))
    }

    /// The cells that a formula gives. The first row has the names.
    pub(crate) fn results_of_formula(&mut self, id: Id, item: Item) -> Result<Answer> {
        let formula = self.item(item);
        let results = self.model.results_of(&formula);
        let shown = |book: &Self| {
            let words = Words::new(&book.doc);
            words.external(&formula, At::Item(id))
        };
        if results.len() == 1 && results[0].len() == 1 {
            let written = shown(self);
            if let Some(error) = results[0][0].as_ref().and_then(is_error) {
                let error = error.to_string();
                let why = self.why(&written, id, &error);
                return Err(format!("`= {written}` gives {error}{why}"));
            }
            return Err(format!(
                "`= {written}` gives one value: a report needs several cells, such as `= Plan!A1:G9`, and the first row has the names of its columns"
            ));
        }
        let mut rows = results.into_iter();
        let first = rows.next().unwrap_or_default();
        let names = (1..).zip(&first).map(|(number, cell)| {
            let text = cell
                .as_ref()
                .map(|cell| self.show_cell(cell, NumberFormat::ENGLISH).text);
            match as_name(&text.unwrap_or_default()) {
                name if name.is_empty() => format!("Column {number}"),
                name => name,
            }
        });
        let columns = distinct(names);
        let rows = rows.map(|row| {
            let cells = row.iter();
            let values = cells.map(|cell| match cell {
                Some(cell) => self.value_of(cell),
                None => Input::Empty,
            });
            values.collect()
        });
        Ok(Answer {
            sources: vec![None; columns.len()],
            totals: vec![None; columns.len()],
            rows: rows.collect(),
            columns,
            ..Default::default()
        })
    }

    /// Makes columns of the values of one. The last column has what goes in
    /// them, and the others make the rows.
    pub(crate) fn turn(
        &self,
        id: Id,
        answer: Answer,
        made: Vec<Made>,
        across: &str,
        order: &[Input],
    ) -> Result<Answer> {
        let report = self.section(id)?.report().ok_or("it is not a report")?;
        let lower = across.to_lowercase();
        let named = answer.columns.iter();
        let Some(at) = named
            .map(|name| name.to_lowercase())
            .position(|name| name == lower)
        else {
            return Err(format!(
                "there is no column `{across}` to go across: it has {}",
                answer.columns.join(", ")
            ));
        };
        let last = answer.columns.len() - 1;
        if at == last {
            return Err(format!(
                "`{across}` cannot go across, because it is the last column, which has the values: put it before them"
            ));
        }
        let value = answer.columns[last].clone();
        let left: Vec<usize> = (0..last).filter(|index| *index != at).collect();
        let column = Column {
            question: None,
            key: 0,
            name: across.into(),
            look: report.written_look(across),
            formula: None,
        };
        let (look, is_yes) = self.look_of_answer(&column, answer.sources[at], answer.totals[at]);
        let name_of = |input: &Input| {
            let own = match input {
                Input::Number(_, Some(format)) => format,
                _ => GENERAL,
            };
            let name = match input {
                Input::Number(number, _) if is_yes => match *number != 0.0 {
                    true => "Yes".into(),
                    false => "No".into(),
                },
                input => {
                    formatted(
                        input,
                        look.get(Attribute::Format).unwrap_or(own),
                        NumberFormat::ENGLISH,
                    )
                    .text
                }
            };
            match as_name(&name) {
                name if name.is_empty() => EMPTY.into(),
                name => name,
            }
        };
        let mut new: HashMap<String, usize> = HashMap::new();
        let mut names = Vec::new();
        let mut crossed = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        // What stays at the left, what went across, and its total.
        let mut rows: Vec<(Vec<Input>, Vec<Input>, Input)> = Vec::new();
        let mut total_rows = BTreeMap::new();
        let mut column_of = |input: &Input| match new.entry(name_of(input)) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                names.push(entry.key().clone());
                crossed.push(input.clone());
                *entry.insert(names.len() - 1)
            }
        };
        for input in order {
            column_of(input);
        }
        let has_side = made.iter().any(|row| row.is_side);
        for Made {
            values: row,
            total_of,
            is_side,
        } in &made
        {
            let start: Vec<Input> = left.iter().map(|index| row[*index].clone()).collect();
            let place = *places
                .entry(format!("{total_of:?} {start:?}"))
                .or_insert_with(|| {
                    rows.push((start, Vec::new(), Input::Empty));
                    rows.len() - 1
                });
            if let Some(depth) = total_of {
                total_rows.insert(place, *depth);
            }
            if *is_side {
                rows[place].2 = row[last].clone();
                continue;
            }
            let column = column_of(&row[at]);
            if column >= MOST {
                continue;
            }
            let values = &mut rows[place].1;
            if values.len() <= column {
                values.resize(column + 1, Input::Empty);
            }
            let input = &row[last];
            if *input == Input::Empty {
                continue;
            }
            if values[column] != Input::Empty {
                let of = rows[place].0.iter().map(|input| input.write());
                let of = match of.collect::<Vec<_>>().join(", ") {
                    of if of.is_empty() => String::new(),
                    of => format!(" of `{of}`"),
                };
                let how = match report.formula {
                    Some(_) => "add them up in the cells that it reads".into(),
                    None => format!(
                        "add them up in the question, with `sum(…) as {}` and `group by`",
                        crate::edit::question_name(&value)
                    ),
                };
                return Err(format!(
                    "there are two values of `{value}` for `{}`{of}: {how}",
                    name_of(&row[at])
                ));
            }
            values[column] = input.clone();
        }
        if names.len() > MOST {
            return Err(format!(
                "`{across}` has {} values, and {MOST} can go across at most: ask for fewer, or without `across`",
                names.len()
            ));
        }
        let width = names.len();
        let rows = rows.into_iter().map(|(mut row, mut values, total)| {
            values.resize(width, Input::Empty);
            row.append(&mut values);
            row.extend(has_side.then_some(total));
            row
        });
        names.extend(has_side.then(|| "Total".to_owned()));
        let turned = |from: &[Option<(Id, u32)>]| {
            let mut to: Vec<_> = left.iter().map(|index| from[*index]).collect();
            to.resize(left.len() + width + usize::from(has_side), from[last]);
            to
        };
        let (sources, totals) = (turned(&answer.sources), turned(&answer.totals));
        let kept = left.iter().map(|index| answer.columns[*index].clone());
        Ok(Answer {
            columns: distinct(kept.chain(names)),
            sources,
            totals,
            rows: rows.collect(),
            turned: Some((left.len(), value)),
            crossed,
            total_rows,
            has_side,
        })
    }

    /// An error in a report that none of the cells it reads has.
    pub(crate) fn errors_of_formula(&self, id: Id, words: &Words) -> Option<(Cells, String)> {
        let section = self.section(id).ok()?;
        let report = section.report()?;
        let formula = self.item(report.formula?);
        if report.problem.is_some() {
            return None;
        }
        let first_error = |id: Id, cells: Cells| {
            let all = self.worksheet(id).sheet_data.cells();
            let mut errors = all.filter_map(|(row, column, cell)| {
                let (row, column) = (row as u32, column as u32);
                let error = is_error(&cell)?.to_string();
                cells.contains(row, column).then_some((row, column, error))
            });
            errors.next()
        };
        let (rows, columns) = section.size();
        let whole = |rows: u32, columns: u32| Cells {
            row: 1,
            column: 1,
            last_row: rows,
            last_column: columns.max(1),
        };
        let (row, column, error) = first_error(id, whole(rows, columns))?;
        let is_read = self.sources(&formula, id).into_iter().any(|source| {
            let cells = match source {
                Source::Cells(_, cells) => cells,
                Source::Column(..) => whole(sheet_format::MAX_ROWS, sheet_format::MAX_COLUMNS),
            };
            first_error(source.section(), cells).is_some()
        });
        if is_read {
            return None;
        }
        let written = words.external(&formula, At::Item(id));
        Some((
            Cells::cell(row, column),
            format!("`= {written}` gives {error}"),
        ))
    }

    pub(crate) fn report_mut(&mut self, id: Id) -> Result<&mut Report> {
        let section = self.doc_mut().section_mut(id);
        match section.map(|section| &mut section.kind) {
            Some(Kind::Report(report)) => Ok(report),
            _ => Err("it is not a report".into()),
        }
    }

    /// What a report is made from, as someone changes it: `across` and the
    /// question, the formula with its `=`, or the question for an AI with its
    /// `?`, without the text.
    pub fn report_question(&self, id: Id) -> Option<String> {
        let section = self.section(id).ok()?;
        if let Some(note) = section.note() {
            return Some(format!("? {}", note.question));
        }
        let report = section.report()?;
        let across = report.across.iter().map(|name| format!("across {name}\n"));
        let question = match self.report_formula(id) {
            Some(formula) => format!("= {formula}"),
            None => report.sql.clone(),
        };
        let totals = report.totals.line().map(|line| line + "\n");
        Some(across.chain(totals).collect::<String>() + &question)
    }

    /// Takes the question of a report, or a formula with `=`. It can have the
    /// lines of a report above it: `across` and `totals` are as it says here, and looks that it
    /// does not name stay. So does the text of a question for an AI.
    pub fn set_question(&mut self, id: Id, text: &str) -> Result<()> {
        self.report_mut(id)?;
        let groups = self.groups_of(id);
        let mut new = Written::read(text)?;
        let is_note = new.note.is_some();
        self.set_note(id, new.note.take());
        let report = self.report_mut(id)?;
        report.across = new.across;
        report.totals = new.totals;
        report.sql = new.sql;
        for (name, look) in new.columns {
            let lower = name.to_lowercase();
            report.looks.retain(|(of, _)| of.to_lowercase() != lower);
            if !look.is_empty() {
                report.looks.push((name, look));
            }
        }
        // A text has no columns.
        if is_note {
            report.looks.clear();
        }
        report.give_looks();
        // Those that it does not name stay here too.
        let is_new = |of: &Option<String>| {
            let of = of.as_ref().map(|of| of.to_lowercase());
            new.rules
                .iter()
                .any(|rule| rule.of.as_ref().map(|of| of.to_lowercase()) == of)
        };
        let (old, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut report.rules)
            .into_iter()
            .partition(|rule| is_note || is_new(&rule.of));
        report.rules = stay;
        for rule in old {
            self.remove_item(rule.when);
        }
        self.add_column_rules(id, new.rules);
        let report = self.report_mut(id)?;
        let old = report.formula.take();
        if let Some(formula) = new.formula {
            let words = Words::new(&self.doc);
            let formula = self.internal(&words, &formula, At::Item(id));
            let item = match old {
                Some(item) => {
                    self.set_item(item, &formula, false);
                    item
                }
                None => self.add_item(&formula, false),
            };
            self.report_mut(id)?.formula = Some(item);
        } else if let Some(item) = old {
            self.remove_item(item);
        }
        // Other groups, or none, have others that are folded.
        if !new.folded.is_empty() {
            self.report_mut(id)?.folded = new.folded;
        } else if self.groups_of(id) != groups {
            self.report_mut(id)?.folded.clear();
        }
        Ok(())
    }

    /// What the groups with a total are of.
    fn groups_of(&self, id: Id) -> Option<Vec<Of>> {
        let mut pivot = self.pivot(id).filter(|pivot| pivot.totals.groups)?;
        pivot.question.fields.truncate(pivot.rows());
        let fields = pivot.question.fields.into_iter();
        Some(fields.map(|field| field.of).collect())
    }

    /// The rows of the groups of a report, one level deeper for each that they are in.
    pub(crate) fn group_lines(&self, id: Id, report: &Report) -> Vec<Line> {
        if !report.totals.groups {
            return Vec::new();
        }
        let mut rows = vec![(0, false); report.records as usize + 2];
        for (total, group) in report.total_rows.iter().filter(|(_, of)| of.depth > 0) {
            let is_folded = !report.folded.is_empty()
                && report
                    .folded
                    .contains(&self.group_path(id, *total, group.depth));
            for row in &mut rows[group.first as usize..*total as usize] {
                *row = (row.0 + 1, row.1 || is_folded);
            }
        }
        let mut lines: Vec<Line> = Vec::new();
        for (row, (level, folded)) in (0..).zip(rows).filter(|(_, (level, _))| *level > 0) {
            match lines.last_mut() {
                Some(line) if (line.last + 1, line.level, line.folded) == (row, level, folded) => {
                    line.last = row;
                }
                _ => lines.push(Line {
                    first: row,
                    last: row,
                    size: None,
                    hidden: folded,
                    level,
                    folded,
                }),
            }
        }
        lines
    }

    /// What the group of a total is of, as it is written.
    fn group_path(&self, id: Id, total: u32, depth: usize) -> String {
        Written::path((1..=depth as u32).map(|column| self.value(id, total, column)))
    }

    /// Folds the group whose total stands under these rows, or opens it.
    pub(crate) fn fold_group(&mut self, id: Id, last: u32, folded: bool) -> Result<()> {
        let report = self.report_mut(id)?;
        let group = report.total_rows.get(&(last + 1)).copied();
        let Some(group) = group.filter(|group| group.depth > 0) else {
            return Ok(());
        };
        let path = self.group_path(id, last + 1, group.depth);
        let all = &mut self.report_mut(id)?.folded;
        all.retain(|there| *there != path);
        all.extend(folded.then_some(path));
        Ok(())
    }

    /// The report as one chooses it, if it can be asked so.
    pub fn pivot(&self, id: Id) -> Option<Pivot> {
        let report = self.section(id).ok()?.report()?;
        if report.formula.is_some() || report.note.is_some() {
            return None;
        }
        let mut question = Question::read(&report.sql)?;
        let is_across = report.across.is_some();
        if let Some(across) = &report.across {
            let is_it = |field: &Field| field.name.to_lowercase() == across.to_lowercase();
            let at = question.fields.iter().position(is_it)?;
            let field = question.fields.remove(at);
            question.fields.push(field);
            if at < question.order.len() {
                let order = question.order.remove(at);
                question.order.push(order);
            }
        }
        Some(Pivot {
            question,
            is_across,
            totals: report.totals,
        })
    }

    /// Makes a report of pivot. What its columns look like goes with their names.
    pub fn set_pivot(&mut self, id: Id, new: &Pivot) -> Result<()> {
        let old = self
            .pivot(id)
            .map(|old| old.question.names())
            .unwrap_or_default();
        let names = new.question.names();
        let across = new.across().map(|field| format!("across {}\n", field.name));
        let totals = new.totals.line().map(|line| line + "\n");
        let lines = across.into_iter().chain(totals).collect::<String>();
        self.set_question(id, &(lines + &new.question.write()))?;
        let has = |names: &[String], name: &str| names.iter().any(|own| is_same(own, name));
        for (at, was) in old.iter().enumerate().filter(|(_, was)| !has(&names, was)) {
            // One that is called otherwise now is at the same place.
            let now = names.get(at).filter(|_| old.len() == names.len());
            let now = now.filter(|now| !has(&old, now));
            let report = self.report_mut(id)?;
            let mut gone = Vec::new();
            match now {
                Some(now) => {
                    let looks = report.looks.iter_mut().map(|(name, _)| name);
                    let rules = report.rules.iter_mut().filter_map(|rule| rule.of.as_mut());
                    for name in looks.chain(rules).filter(|name| is_same(name, was)) {
                        name.clone_from(now);
                    }
                    let rules: Vec<Item> = report.rules.iter().map(|rule| rule.when).collect();
                    self.rename_in_conditions(id, &rules, was, now);
                }
                None => {
                    report.looks.retain(|(name, _)| !is_same(name, was));
                    report.rules.retain(|rule| {
                        let stays = !rule.of.as_ref().is_some_and(|of| is_same(of, was));
                        gone.extend((!stays).then_some(rule.when));
                        stays
                    });
                }
            }
            gone.into_iter().for_each(|item| self.remove_item(item));
        }
        let report = self.report_mut(id)?;
        let values = new.question.values.iter();
        for value in values.filter(|value| value.show == Show::Share) {
            if !report
                .looks
                .iter()
                .any(|(name, _)| is_same(name, &value.name))
            {
                let mut look = Look::default();
                look.set(Attribute::Type, "percent");
                report.looks.push((value.name.clone(), look));
            }
        }
        report.give_looks();
        Ok(())
    }

    /// The columns that a question finds in a section, and what each holds.
    pub fn columns_to_ask(&self, id: Id) -> Vec<(String, Asked)> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        let last = section.last_record().min(50);
        let named = match section.grid() {
            Some(_) => self.columns_named(section),
            None => section.columns().to_vec(),
        };
        let columns = named.iter().zip(1..).map(|(column, index)| {
            let at = if section.grid().is_some() {
                column.key
            } else {
                index
            };
            let values = (2..=last).map(|row| self.value(id, row, at));
            let values: Vec<_> = values.filter(|value| *value != Input::Empty).collect();
            let kind = column.look.kind();
            let is_number = |value: &Input| matches!(value, Input::Number(..));
            let holds = if kind.is_date() || values.iter().any(is_date) {
                Asked::Date
            } else if kind.is_number() || !values.is_empty() && values.iter().all(is_number) {
                Asked::Number
            } else {
                Asked::Other
            };
            (column.name.clone(), holds)
        });
        columns.collect()
    }

    /// The question that a new report has: what the first numbers of a section add up to, among
    /// these cells if there are some, for each value of its first other column. `count` is the
    /// name for how many there are, if it has no numbers.
    pub fn first_question(&self, id: Id, cells: Option<Cells>, count: &str) -> Result<Question> {
        let columns = self.columns_to_ask(id);
        let label = columns
            .iter()
            .position(|(_, holds)| *holds != Asked::Number);
        let label = label.unwrap_or_default();
        let (name, holds) = columns.get(label).ok_or("it has no columns")?;
        let is_here = |at: &usize| {
            cells
                .is_some_and(|cells| (cells.column..=cells.last_column).contains(&(*at as u32 + 1)))
        };
        let numbers =
            (0..columns.len()).filter(|at| *at != label && columns[*at].1 == Asked::Number);
        let number = numbers.clone().find(is_here).or(numbers.clone().next());
        let mut question = Question::of_all(&self.section(id)?.name);
        question.fields.push(Field {
            of: Of {
                column: name.clone(),
                part: Part::Whole,
                has_blanks: false,
            },
            name: name.clone(),
        });
        if *holds == Asked::Date {
            question.order.push(Order::default());
        }
        let number = number.map(|at| columns[at].0.clone());
        question.values.push(Value {
            sum: if number.is_some() {
                Sum::Sum
            } else {
                Sum::Count
            },
            show: Show::Plain,
            name: number.clone().unwrap_or_else(|| count.into()),
            column: number,
        });
        Ok(question)
    }

    /// What there is of a column of a section to leave out.
    pub fn values_to_leave(&mut self, from: &str, of: &Of) -> Result<Vec<pivot::Item>> {
        let answer = self.query(&Question::values_of(from, of))?;
        let values = answer.rows.iter().filter_map(|row| row.first());
        Ok(values.map(pivot::Item::of).collect())
    }

    /// The rows behind a number of a report, as a question, if its question is one of pivot.
    pub fn behind(&self, id: Id, row: u32, column: u32) -> Option<Question> {
        let pivot = self.pivot(id)?;
        let question = &pivot.question;
        let left = question.fields.len() - usize::from(pivot.is_across);
        let section = self.section(id).ok()?;
        if question.values.is_empty()
            || row < 2
            || row > section.size().0
            || column > section.size().1
            || column as usize <= left
        {
            return None;
        }
        let is_side = column > section.columns_of_records();
        let is_total = section.is_total(row);
        let mut values: Vec<(usize, Input)> = (0..left)
            .map(|at| (at, self.value(id, row, at as u32 + 1)))
            .collect();
        if is_total {
            // Up to the word that says so.
            while values.pop()?.1 == Input::Empty {}
        }
        if pivot.is_across && !is_side {
            let crossed = &section.report()?.crossed;
            values.push((left, crossed.get(column as usize - left - 1)?.clone()));
        }
        Some(question.behind(&values))
    }

    /// Whether the records of a section have a day after what they are called, and no numbers: only
    /// a timeline shows them.
    fn is_of_days(&self, id: Id) -> bool {
        let columns = self.columns_to_ask(id);
        let has = |what: Asked| columns.iter().any(|(_, holds)| *holds == what);
        has(Asked::Date) && has(Asked::Other) && !has(Asked::Number)
    }

    /// The same for some cells of a grid, by their first record.
    fn are_of_days(&self, id: Id, cells: Cells) -> bool {
        let values = cells.column..=cells.last_column;
        let values: Vec<_> = values.map(|at| self.value(id, cells.row + 1, at)).collect();
        let is_number = |value: &Input| matches!(value, Input::Number(..)) && !is_date(value);
        let is_word = |value: &Input| matches!(value, Input::Text(_));
        values.iter().any(is_date) && values.iter().any(is_word) && !values.iter().any(is_number)
    }

    /// Where a chart of a kind reads what these cells are about, if they do not have it themselves:
    /// a big number a total, from a new report, and a timeline of a report the records with their
    /// days that it asks about. The report goes to this place of a tab.
    fn source_for(
        &mut self,
        (tab, block): (usize, usize),
        (id, cells): (Id, Option<Cells>),
        kind: ChartKind,
        report_name: &str,
    ) -> Result<Option<String>> {
        if self.section(id)?.grid().is_some() {
            return Ok(None);
        }
        let pivot = self.pivot(id).map(|pivot| pivot.question);
        match kind {
            ChartKind::Timeline => {
                let columns = self.columns_to_ask(id);
                let has_days = columns.iter().any(|(_, holds)| *holds == Asked::Date);
                let of = pivot.filter(|_| !has_days);
                let of = of.and_then(|question| self.doc().named(&question.from));
                let of = of.filter(|of| {
                    let columns = self.columns_to_ask(of.id);
                    columns.iter().any(|(_, holds)| *holds == Asked::Date)
                });
                Ok(of.map(|of| of.name.clone()))
            }
            ChartKind::Number => {
                let is_report = self.section(id)?.report().is_some();
                let mut question = match pivot {
                    Some(question) if question.fields.is_empty() => return Ok(None),
                    Some(question) => question,
                    None if is_report => return Ok(None),
                    None => self.first_question(id, cells, "Count")?,
                };
                question.fields.clear();
                question.order.clear();
                question.first = None;
                question.values.truncate(1);
                if question.values.is_empty() {
                    return Ok(None);
                }
                for value in &mut question.values {
                    value.show = Show::Plain;
                }
                let report = Written {
                    name: report_name.into(),
                    sql: question.write(),
                    ..Default::default()
                };
                let new = self.add_section(tab, block, WrittenSection::Report(report))?;
                Ok(Some(self.section(new)?.name.clone()))
            }
            _ => Ok(None),
        }
    }

    /// Makes a chart one of another kind. If its cells have nothing that this kind draws, it reads
    /// what they are about, and what it said of the old ones goes.
    pub fn show_as(
        &mut self,
        place: (usize, usize),
        chart: &mut Thing,
        kind: ChartKind,
        report_name: &str,
    ) -> Result<()> {
        chart.attributes.set("show", Some(kind.name()));
        let Drawn::Window(from) = &chart.kind else {
            return Ok(());
        };
        let Ok((id, None)) = self.place_of(from) else {
            return Ok(());
        };
        if self.section(id)?.has_cells()
            && let Some(from) = self.source_for(place, (id, None), kind, report_name)?
        {
            chart.kind = Drawn::Window(from);
            chart.things.clear();
            for word in ["columns", "labels", "names", "series"] {
                chart.attributes.remove(word);
            }
        }
        Ok(())
    }

    /// A chart of what is in some cells: of a part of a grid as it stands, of a report, and of a
    /// table through a new report, which goes to this place of a tab and adds its first column of
    /// numbers for each of the first one of words or dates. Without a kind it is the one that
    /// shows them best.
    pub fn chart_of(
        &mut self,
        (tab, block): (usize, usize),
        (id, mut cells): (Id, Cells),
        report_name: &str,
        wanted: Option<ChartKind>,
    ) -> Result<Thing> {
        let section = self.section(id)?;
        if !section.has_cells() {
            return Err("it has no cells to draw".into());
        }
        let mut kind = ChartKind::Column;
        let from = if section.grid().is_some() {
            if wanted == Some(ChartKind::Number) {
                // The words before it are its name.
                let before = cells.column.checked_sub(1).filter(|before| *before > 0);
                let before = before.filter(|_| cells.last_row == cells.row);
                let is_name = |at: &u32| matches!(self.value(id, cells.row, *at), Input::Text(_));
                if let Some(before) = before.filter(is_name) {
                    cells.column = before;
                }
            } else if cells.last_row == cells.row || cells.last_column == cells.column {
                return Err(
                    "select the numbers with their names, above them and on their left".into(),
                );
            }
            let (rows, columns) = (cells.last_row - cells.row, cells.last_column - cells.column);
            // What there is more of goes along the chart, as months do.
            let is_wide = columns > rows;
            let label = match is_wide {
                true => self.value(id, cells.row, cells.column + 1),
                false => self.value(id, cells.row + 1, cells.column),
            };
            if self.are_of_days(id, cells) {
                kind = ChartKind::Timeline;
            } else if is_date(&label) {
                kind = ChartKind::Line;
            }
            format!("{}!{cells}", quote(&section.name))
        } else {
            let own = section.name.clone();
            let is_report = section.report().is_some();
            let is_total = self
                .pivot(id)
                .is_some_and(|pivot| pivot.question.fields.is_empty());
            if self.is_of_days(id) {
                kind = ChartKind::Timeline;
            } else if is_total {
                kind = ChartKind::Number;
            } else if is_report && is_date(&self.value(id, 2, 1)) {
                kind = ChartKind::Line;
            }
            let kind_now = wanted.unwrap_or(kind);
            let source = self.source_for((tab, block), (id, Some(cells)), kind_now, report_name)?;
            match source {
                Some(source) => source,
                None if is_report || kind_now == ChartKind::Timeline => own,
                None => {
                    let mut report = Written {
                        name: report_name.into(),
                        ..Default::default()
                    };
                    let question = self.first_question(id, Some(cells), "Count")?;
                    if !question.order.is_empty() {
                        kind = ChartKind::Line;
                    }
                    report.sql = question.write();
                    let new = self.add_section(tab, block, WrittenSection::Report(report))?;
                    self.section(new)?.name.clone()
                }
            }
        };
        let mut chart = Thing::new(Drawn::Window(from));
        chart
            .attributes
            .set("show", Some(wanted.unwrap_or(kind).name()));
        Ok(chart)
    }
}
