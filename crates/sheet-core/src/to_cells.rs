//! A table that becomes cells, with all that reads it.

use std::fmt::Write;

use sheet_format::{
    self as format, Area, Attribute, Cells, Input, Look, Section as Written, column_name,
};

use crate::{
    book::{Again, Book, Result, of_cells},
    doc::{Anchor, Id},
    formula::{Part, Piece, is_plain_name, part, pieces, quote, unquote},
    rules::look_of_head,
    words::{fixed, in_brackets},
};

/// What formulas say of a table, in cells.
struct Respell<'a> {
    table: &'a str,
    columns: Vec<String>,
    /// The last record.
    last: u32,
}

impl Respell<'_> {
    fn column(&self, name: &str) -> Option<u32> {
        let name = name.replace("''", "'").to_lowercase();
        let at = self.columns.iter().position(|own| *own == name)?;
        Some(at as u32 + 1)
    }

    /// A formula with the cells of the table in the place of its names. In one about each record,
    /// `own` says what stands for a column of that record.
    fn formula(&self, formula: &str, own: Option<&dyn Fn(u32) -> String>) -> String {
        let mut text = String::with_capacity(formula.len());
        for piece in pieces(formula) {
            match &piece {
                Piece::Name(name) => match (own, self.column(name)) {
                    (Some(own), Some(column)) => text += &own(column),
                    _ => text += name,
                },
                Piece::Column { table, inside } => match self.cells(*table, inside, own) {
                    Some(cells) => text += &cells,
                    None => _ = write!(text, "{piece}"),
                },
                // The cells of another section are the same for every record.
                Piece::Reference { sheet: Some(_), .. } if own.is_some() => {
                    text += &fixed(&piece.to_string());
                }
                piece => _ = write!(text, "{piece}"),
            }
        }
        text
    }

    fn cells(
        &self,
        table: Option<&str>,
        inside: &str,
        own: Option<&dyn Fn(u32) -> String>,
    ) -> Option<String> {
        if match table {
            Some(table) => !unquote(table).eq_ignore_ascii_case(self.table),
            None => own.is_none(),
        } {
            return None;
        }
        let all = self.columns.len() as u32;
        let (first, last, rows) = match part(inside)? {
            Part::ThisRecord(name) => return Some(own?(self.column(&name)?)),
            Part::Column(name) if table.is_none() => return Some(own?(self.column(&name)?)),
            Part::Column(name) => {
                let column = self.column(&name)?;
                (column, column, 2..=self.last)
            }
            Part::Columns(first, last) => {
                (self.column(&first)?, self.column(&last)?, 2..=self.last)
            }
            Part::Records => (1, all, 2..=self.last),
            Part::All => (1, all, 1..=self.last),
            Part::Headings => (1, all, 1..=1),
        };
        let cells = Cells {
            row: *rows.start(),
            column: first.min(last),
            last_row: *rows.end(),
            last_column: first.max(last),
        };
        Some(match own {
            Some(_) => fixed(&cells.to_string()),
            None => fixed(&format!("{}!{cells}", quote(self.table))),
        })
    }

    /// A check of each record as one of all of them: `MAP(B2:B9,LAMBDA(Fee,Fee>0))`.
    fn check(&self, check: &str) -> String {
        let used = std::cell::RefCell::new(Vec::new());
        let names = |column: u32| {
            let mut used = used.borrow_mut();
            if !used.contains(&column) {
                used.push(column);
            }
            let name = &self.columns[column as usize - 1];
            match is_plain_name(name) {
                true => name.clone(),
                false => format!("value_{column}"),
            }
        };
        let check = self.formula(check, Some(&names));
        let used = used.take();
        if used.is_empty() {
            return check;
        }
        let mut text = String::from("MAP(");
        for column in &used {
            let name = column_name(*column);
            _ = write!(text, "{name}2:{name}{},", self.last);
        }
        text += "LAMBDA(";
        for column in &used {
            text += &names(*column);
            text.push(',');
        }
        text + &check + "))"
    }
}

impl Book {
    /// Makes cells of a table: its names in the first row, its records, and its totals below them.
    /// What its columns say of themselves is said of those cells, and what reads the table reads
    /// them.
    pub fn cells_from_table(&mut self, id: Id) -> Result<Id> {
        let Written::Table(written) = self.written(id)? else {
            return Err("this works only in a table".into());
        };
        let name = written.name.clone();
        // One without records has an empty one, so that there are cells to speak of.
        let last = written.records.len().max(1) as u32 + 1;
        let columns = written.columns.iter();
        let respell = Respell {
            table: &name,
            columns: columns.map(|column| column.name.to_lowercase()).collect(),
            last,
        };
        let grid = self.grid_of(id, &written, &respell);

        // Who reads it: formulas, lists, the columns that name its records, and comments.
        let words = [name.to_lowercase()];
        let mut again = self.formulas_with(&[format!("_q{id}")], &words);
        for again in &mut again {
            let (Again::Item(_, _, text) | Again::Cells(_, _, text)) = again;
            *text = respell.formula(text, None);
        }
        let names = self.key_column(id).map(|key| {
            let key = column_name(key);
            fixed(&format!("={}!{key}2:{key}{last}", quote(&name)))
        });
        let relates = |look: &Look| {
            let there = look.get(Attribute::In);
            there.is_some_and(|there| there.eq_ignore_ascii_case(&name))
        };
        let mut related = Vec::new();
        for section in self.doc.sections().filter(|section| section.id != id) {
            let columns = (1u32..).zip(section.columns());
            let columns = columns.filter(|(_, column)| relates(&column.look));
            related.extend(columns.map(|(column, _)| (section.id, column)));
        }
        let (tab, block) = self.doc.place(id).ok_or("it is not there")?;
        let mut threads = self.doc.tabs[tab].threads.clone();
        let places: Vec<Option<String>> = threads
            .iter()
            .map(|thread| match &thread.anchor {
                Anchor::Cells(of, item) if *of == id => Some(self.item(*item)),
                _ => None,
            })
            .collect();

        self.delete_section(id)?;
        let new = self.add_section(tab, block, Written::Grid(grid))?;
        for (thread, place) in threads.iter_mut().zip(places) {
            if let Some(place) = place {
                thread.anchor = Anchor::Cells(new, self.add_item(&place, false));
            }
        }
        self.doc_mut().tabs[tab].threads = threads;
        self.type_again(again);
        for (of, column) in related {
            let area = Area::Columns {
                first: column,
                last: column,
            };
            self.set_choice(of, area, names.as_deref())?;
        }
        Ok(new)
    }

    fn grid_of(&self, id: Id, table: &format::Table, respell: &Respell) -> format::Grid {
        let (count, last) = (table.columns.len() as u32, respell.last);
        let has_totals = table
            .columns
            .iter()
            .any(|column| column.look.get(Attribute::Total).is_some());
        let mut grid = format::Grid {
            name: table.name.clone(),
            rows: last + u32::from(has_totals),
            columns: count,
            freeze: Some((2, 1)),
            unknown: table.unknown.clone(),
            ..Default::default()
        };
        let of_records = |column: u32, last_column: u32| Cells {
            row: 2,
            column,
            last_row: last,
            last_column,
        };
        let row = |row: u32| Cells {
            row,
            column: 1,
            last_row: row,
            last_column: count,
        };

        let mut heading = Look::default();
        heading.set(Attribute::Bold, "yes");
        if let Some(fill) = table.look.get(Attribute::Head) {
            heading.extend(&look_of_head(fill));
        }
        grid.looks.push((Area::Cells(row(1)), heading));
        if has_totals {
            let mut totals = Look::default();
            totals.set(Attribute::Bold, "yes");
            totals.set(Attribute::Top, "thin");
            grid.looks.push((Area::Cells(row(last + 1)), totals));
        }
        for (at, column) in (1u32..).zip(&table.columns) {
            let mut whole = Look::default();
            for attribute in [
                Attribute::Width,
                Attribute::Level,
                Attribute::Folded,
                Attribute::Hidden,
            ] {
                if let Some(value) = column.look.get(attribute) {
                    whole.set(attribute, value);
                }
            }
            if !whole.is_empty() {
                let area = Area::Columns {
                    first: at,
                    last: at,
                };
                grid.looks.push((area, whole));
            }
            let mut look = of_cells(&column.look);
            let mut total = look.clone();
            for attribute in [Attribute::Choice, Attribute::Scale] {
                if let Some(value) = column.look.get(attribute) {
                    look.set(attribute, value);
                }
            }
            if let Some(choice) = look.choice_mut()
                && let Some(formula) = choice.strip_prefix('=')
            {
                *choice = format!(
                    "={}",
                    respell.formula(
                        formula,
                        Some(&|column| format!("${}2", column_name(column)))
                    )
                );
            }
            if let Some((there, key)) = self.related(id, at)
                && let Ok(there) = self.section(there)
            {
                let key = in_brackets(&there.columns()[key as usize - 1].name);
                let choice = format!("={}[{key}]", quote(&there.name));
                look.set(Attribute::Choice, &choice);
            }
            if !look.is_empty() {
                grid.looks.push((Area::Cells(of_records(at, at)), look));
            }
            // How many there are is no amount.
            total.remove(Attribute::Fill);
            if matches!(
                column.look.get(Attribute::Total),
                Some("sum" | "average" | "min" | "max")
            ) && !total.is_empty()
            {
                grid.looks
                    .push((Area::Cells(Cells::cell(last + 1, at)), total));
            }
            // A name stands where its values do.
            let is_number =
                column.kind().is_number() || matches!(self.value(id, 2, at), Input::Number(..));
            if is_number && column.look.get(Attribute::Align).is_none() {
                let mut right = Look::default();
                right.set(Attribute::Align, "right");
                grid.looks.push((Area::Cells(Cells::cell(1, at)), right));
            }
        }

        // The columns with a fill of their own have no bands.
        if let Some(bands) = table.look.get(Attribute::Bands) {
            let mut look = Look::default();
            look.set(Attribute::Fill, bands);
            let is_free = |column: &format::Column| column.look.get(Attribute::Fill).is_none();
            let mut at = 1;
            for run in table.columns.chunk_by(|a, b| is_free(a) == is_free(b)) {
                let next = at + run.len() as u32;
                if is_free(&run[0]) {
                    grid.rules.push(format::Rule {
                        of: Area::Cells(of_records(at, next - 1)),
                        look: look.clone(),
                        when: "ISODD(ROW())".into(),
                    });
                }
                at = next;
            }
        }
        for rule in &table.rules {
            let of = match &rule.of {
                Some(name) => match respell.column(name) {
                    Some(column) => of_records(column, column),
                    None => continue,
                },
                None => of_records(1, count),
            };
            grid.rules.push(format::Rule {
                of: Area::Cells(of),
                look: rule.look.clone(),
                when: respell.formula(
                    &rule.when,
                    Some(&|column| format!("${}2", column_name(column))),
                ),
            });
        }
        grid.checks = table
            .checks
            .iter()
            .map(|check| respell.check(check))
            .collect();

        grid.cells.push(
            table
                .columns
                .iter()
                .map(|c| Input::Text(c.name.clone()))
                .collect(),
        );
        let typed: Vec<usize> = (0..table.columns.len())
            .filter(|at| table.columns[*at].formula.is_none())
            .collect();
        for record in &table.records {
            let mut cells = vec![Input::Empty; table.columns.len()];
            for (at, input) in typed.iter().zip(record) {
                cells[*at] = input.clone();
            }
            grid.cells.push(cells);
        }
        grid.cells.resize(last as usize, Vec::new());
        for ((record, place), marks) in &table.marks {
            let column = typed[*place as usize - 1] as u32 + 1;
            grid.marks.insert((record + 1, column), *marks);
        }
        for (at, column) in (1u32..).zip(&table.columns) {
            if let Some(formula) = &column.formula {
                let own = |column: u32| format!("{}2", column_name(column));
                let formula = respell.formula(formula, Some(&own));
                grid.fills.push((of_records(at, at), formula));
            }
        }
        if has_totals {
            let totals = (1u32..).zip(&table.columns).map(|(at, column)| {
                let function = match column.look.get(Attribute::Total) {
                    Some("sum") => "SUM",
                    Some("average") => "AVERAGE",
                    Some("count") => "COUNTA",
                    Some("min") => "MIN",
                    Some("max") => "MAX",
                    _ => return Input::Empty,
                };
                Input::Formula(format!("{function}({})", of_records(at, at)))
            });
            grid.cells.push(totals.collect());
        }
        grid
    }
}
