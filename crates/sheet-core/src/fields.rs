//! The fields of the folio in formulas: `=price.total * 10%`. For the engine each is a name. One
//! that comes from a cell stands for that cell, so that fields and sheets are one calculation.

use std::collections::{BTreeMap, HashSet};

use folio_format::{
    Evaluation, FieldType, FieldValue, Fields, FormulaError, field_name, formula_for_sheets,
};
use sheet_format::{Area, Kind};

use crate::{
    book::{Again, Book, HIDDEN},
    doc::Id,
    formula::{Piece, is_function, pieces, quote},
    trace::Place,
    words::fixed,
};

/// Before the name of a field, in a formula of the engine.
pub(crate) const FIELD: &str = "_f.";
/// Before the name of a calculated field, for its value before that is rounded to be shown.
const EXACT: &str = "_e.";

/// The name of a field, in a formula of the engine.
pub(crate) fn field_in(name: &str) -> Option<&str> {
    name.strip_prefix(FIELD).or(name.strip_prefix(EXACT))
}

/// Whether a word in a formula can only be a field: `price.total`.
pub(crate) fn is_field(name: &str) -> bool {
    name.contains('.') && field_name(name)
}

/// A formula of a sheet that uses fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldUse {
    /// The fields, each once.
    pub names: Vec<String>,
    /// The first cell that has it, its column, or its section, as a formula names it.
    pub place: String,
    /// As a person sees it, without `=`.
    pub formula: String,
}

#[derive(Default)]
struct Basis {
    /// Something comes from a cell.
    has_cells: bool,
    /// Something has no value.
    has_empty: bool,
}

impl Book {
    /// What the engine has to know of the fields: each name with its formula.
    pub(crate) fn names_of_fields(&self) -> BTreeMap<String, String> {
        let fields = &self.documents().fields;
        let mut names = BTreeMap::new();
        let mut evaluation = Evaluation::new(fields);
        for (name, field) in fields.of_files() {
            if !is_field(name) {
                continue;
            }
            let (exact, shown) = self.field_for_engine(fields, name, field, &mut evaluation);
            names.insert(format!("{FIELD}{name}"), shown);
            names.extend(exact.map(|exact| (format!("{EXACT}{name}"), exact)));
        }
        names
    }

    /// The number formats of the fields that have one, by the names of the engine.
    pub(crate) fn formats_of_fields(&self) -> impl Iterator<Item = (String, String)> {
        let usual = self.usual();
        let fields = self.documents().fields.of_files();
        fields.filter_map(move |(name, field)| {
            let kind = match field.kind() {
                FieldType::Money(currency) => Kind::Money(*currency),
                FieldType::Percent => Kind::Percent,
                FieldType::Date => Kind::Date,
                FieldType::Time => Kind::Time,
                _ => return None,
            };
            Some((format!("{FIELD}{name}"), usual.format(kind)?))
        })
    }

    /// The formula of a field, after the one of its exact value if it needs that.
    fn field_for_engine(
        &self,
        fields: &Fields,
        name: &str,
        field: &FieldValue,
        evaluation: &mut Evaluation,
    ) -> (Option<String>, String) {
        let rounded = |formula: String| match field.kind() {
            FieldType::Money(currency) => format!("ROUND({formula},{})", currency.digits()),
            _ => formula,
        };
        if let Some(cell) = field.source().and_then(|from| self.cell_of_source(from)) {
            let section = self.doc.section(cell.0).expect("it was found");
            let cell = fixed(&sheet_format::cell_name(cell.1, cell.2));
            return (None, rounded(format!("{}!{cell}", quote(&section.name))));
        }
        let Some(formula) = field.formula() else {
            return (None, constant(field));
        };
        let from = self.basis_of(fields, name);
        if !field.inputs().is_empty() {
            let result = |formula: String| {
                let mut inputs = String::new();
                for (input, _) in field.inputs() {
                    inputs += &input_for_engine(input);
                    inputs.push(',');
                }
                format!("LAMBDA({inputs}{formula})")
            };
            let formula = match evaluation.check(name) {
                Err(FormulaError::Cycle(_)) => "#CIRC!".into(),
                Err(_) => "#VALUE!".into(),
                Ok(()) if from.has_empty => constant(&FieldValue::unfilled(field.kind().clone())),
                Ok(()) => {
                    let exact = self.exact_for_engine(fields, field, formula);
                    return (Some(result(exact.clone())), result(rounded(exact)));
                }
            };
            return (Some(result(formula.clone())), result(formula));
        }
        let value = match evaluation.value(name) {
            Ok(value) => constant(&value),
            Err(FormulaError::DivisionByZero) => "#DIV/0!".into(),
            Err(FormulaError::Cycle(_)) => return (None, "#CIRC!".into()),
            Err(_) => return (None, "#VALUE!".into()),
        };
        // What a cell has now may not be in the field yet, but one without a value has none here.
        if from.has_empty {
            return (None, constant(&FieldValue::unfilled(field.kind().clone())));
        }
        if !from.has_cells {
            return (None, value);
        }
        let exact = self.exact_for_engine(fields, field, formula);
        (Some(exact), rounded(format!("{EXACT}{name}")))
    }

    /// The formula of a field before its result is rounded.
    fn exact_for_engine(&self, fields: &Fields, field: &FieldValue, formula: &str) -> String {
        formula_for_sheets(formula, |name| {
            if field.inputs().iter().any(|(input, _)| input == name) {
                return input_for_engine(name);
            }
            let used = fields.get(name).filter(|used| used.formula().is_some());
            let is_exact = used.is_some_and(|used| {
                !used.inputs().is_empty() || self.basis_of(fields, name).has_cells
            });
            format!("{}{name}", if is_exact { EXACT } else { FIELD })
        })
    }

    /// What a field is calculated from, through others too.
    fn basis_of(&self, fields: &Fields, name: &str) -> Basis {
        let mut basis = Basis::default();
        let mut wait = vec![name.to_owned()];
        let mut seen = HashSet::new();
        while let Some(name) = wait.pop() {
            let Some(field) = fields.get(&name) else {
                continue;
            };
            let cell = field.source().and_then(|from| self.cell_of_source(from));
            basis.has_cells |= cell.is_some();
            if field.formula().is_none() {
                basis.has_empty |= cell.is_none() && field.canonical().is_none();
                continue;
            }
            for (name, _) in field.references() {
                if seen.insert(name.to_owned()) {
                    wait.push(name.to_owned());
                }
            }
        }
        basis
    }

    /// The one cell that a field comes from.
    fn cell_of_source(&self, from: &str) -> Option<Place> {
        let (id, area) = self.place_of(from).ok()?;
        let section = self.doc.section(id)?;
        let (rows, columns) = section.size();
        let mut cells = area?.within(rows, columns)?;
        // The column of a table with one record.
        if matches!(area, Some(Area::Columns { .. })) && section.grid().is_none() {
            cells.row += 1;
        }
        let is_one = (cells.row, cells.column) == (cells.last_row, cells.last_column);
        is_one.then_some((id, cells.row, cells.column))
    }

    /// The fields are others, or those that come from cells come from others: calculates again
    /// what uses them, and says whether it did. It is no step to undo.
    pub(crate) fn take_fields(&mut self) -> bool {
        let before = self.step("");
        let there: Vec<String> = self.engine_fields().cloned().collect();
        if !self.define_names() {
            return false;
        }
        if !self.uses_fields() {
            self.now = self.model.snapshot(Some(&before.snapshot));
            return false;
        }
        // A formula that was read before a name was there does not know it.
        if !there.iter().eq(self.engine_fields()) {
            self.model.parse_again();
        }
        if self.calculates {
            self.calculate();
        }
        self.now = self.model.snapshot(Some(&before.snapshot));
        self.forget_texts(&before);
        true
    }

    /// The names of the fields that the engine has.
    fn engine_fields(&self) -> impl Iterator<Item = &String> {
        let names = self.model.workbook.defined_names.iter();
        names
            .map(|name| &name.name)
            .filter(|name| name.starts_with(FIELD))
    }

    fn uses_fields(&self) -> bool {
        self.all_formulas().any(|text| text.contains(FIELD))
    }

    /// What the formulas have from the fields, or nothing if none uses one.
    pub(crate) fn fields_read(&self) -> String {
        if !self.uses_fields() {
            return String::new();
        }
        let names = self.model.workbook.defined_names.iter();
        let mut fields: Vec<String> = names
            .filter(|name| field_in(&name.name).is_some())
            .map(|name| format!("{}={}\n", name.name, name.formula))
            .collect();
        fields.sort();
        fields.concat()
    }

    /// Every formula that uses a field, also one that is not there. A calculated column has it
    /// once, with its first record.
    pub fn uses_of_fields(&self) -> Vec<FieldUse> {
        if !self.uses_fields() {
            return Vec::new();
        }
        let found = self.formulas_with(&[FIELD.trim_end_matches('.').into()], &[]);
        let order: Vec<Id> = self.doc.sections().map(|section| section.id).collect();
        let uses = found.into_iter().map(|found| {
            let (id, at, formula) = match found {
                Again::Cells(id, cells, formula) => {
                    let (row, column) = cells[0];
                    (id, Some((row as u32, column as u32)), formula)
                }
                Again::Item(id, item, formula) => {
                    let columns = self.doc.section(id).map_or(&[][..], |s| s.columns());
                    let column = columns
                        .iter()
                        .position(|column| column.formula == Some(item));
                    (id, column.map(|column| (1, column as u32 + 1)), formula)
                }
            };
            let section = self.doc.section(id).expect("it has the formula");
            let place = match at {
                Some((_, column)) if section.table().is_some() => {
                    let column = &section.columns()[column as usize - 1];
                    format!("{}[{}]", quote(&section.name), column.name)
                }
                Some((row, column)) => self.place_name((id, row, column)),
                None => section.name.clone(),
            };
            let mut names: Vec<String> = Vec::new();
            for piece in pieces(&formula) {
                if let Piece::Name(name) | Piece::Function(name) = piece
                    && is_field(name)
                    && !is_function(name)
                    && !names.iter().any(|there| there == name)
                {
                    names.push(name.into());
                }
            }
            let order = (order.iter().position(|there| *there == id), at);
            (
                order,
                FieldUse {
                    names,
                    place,
                    formula,
                },
            )
        });
        let mut uses: Vec<_> = uses.filter(|(_, of)| !of.names.is_empty()).collect();
        uses.sort_by_key(|(order, _)| *order);
        uses.into_iter().map(|(_, of)| of).collect()
    }

    /// What a field is in a formula of another program, which has it as a name: the cell that it
    /// comes from, its value or its calculation.
    pub fn field_elsewhere(&self, name: &str) -> Option<String> {
        let field = self.documents().fields.get(name)?;
        let formula = self.formula_of_name(&format!("{FIELD}{name}"))?;
        if !field.inputs().is_empty() {
            // There is no value that could stand for it.
            return Some(
                self.whole_formula(formula)
                    .replace(&constant_of_empty(), "0"),
            );
        }
        let value = || match field.kind() {
            kind if formula.starts_with(&quote(HIDDEN)) => match kind {
                FieldType::Text | FieldType::Choice(_) => "\"\"".into(),
                _ => "0".into(),
            },
            _ => match Evaluation::new(&self.documents().fields).value(name) {
                Ok(value) => constant(&value),
                Err(_) => "#VALUE!".into(),
            },
        };
        if field.formula().is_none() && !formula.starts_with(&quote(HIDDEN)) {
            return Some(formula.into());
        }
        let whole = self.whole_formula(formula);
        // Not every program has functions without a name.
        let is_everywhere = !whole.contains("LAMBDA(") && !whole.contains(&quote(HIDDEN));
        Some(if is_everywhere { whole } else { value() })
    }

    /// A formula of the engine with the calculations of fields in place of their names.
    fn whole_formula(&self, formula: &str) -> String {
        let pieces = pieces(formula).into_iter().map(|piece| match piece {
            Piece::Name(name) | Piece::Function(name)
                if let Some(field) = name.strip_prefix(FIELD) =>
            {
                field.into()
            }
            Piece::Name(name) if name.starts_with(EXACT) => {
                let formula = self.formula_of_name(name).unwrap_or_default();
                format!("({})", self.whole_formula(formula))
            }
            // The brackets with what it is given come after it.
            Piece::Function(name) if name.starts_with(EXACT) => {
                self.whole_formula(self.formula_of_name(name).unwrap_or_default())
            }
            piece => piece.to_string(),
        });
        pieces.collect()
    }

    /// The formulas call fields by their new names.
    pub fn rename_fields(&mut self, renamed: impl Fn(&str) -> Option<String>) -> crate::Result<()> {
        if !self.uses_fields() {
            return Ok(());
        }
        let mut found = self.formulas_with(&[FIELD.trim_end_matches('.').into()], &[]);
        for found in &mut found {
            let (Again::Item(_, _, formula) | Again::Cells(_, _, formula)) = found;
            let pieces = pieces(formula).into_iter().map(|piece| match piece {
                Piece::Name(name) | Piece::Function(name) if is_field(name) => {
                    renamed(name).unwrap_or_else(|| name.into())
                }
                piece => piece.to_string(),
            });
            *formula = pieces.collect();
        }
        self.type_again(found);
        Ok(())
    }

    /// The fields that lead from a formula to a cell that it looks at through them.
    pub(crate) fn fields_between(&self, from: Place, to: Place) -> Vec<String> {
        let leads = |formula: &str| {
            let cells = self.cells_of_sources(formula, from.0).into_iter();
            cells
                .into_iter()
                .any(|(id, cells)| id == to.0 && cells.contains(to.1, to.2))
        };
        let mut formula = self.raw_formula(from).unwrap_or_default();
        let mut fields: Vec<String> = Vec::new();
        // Each step is a field nearer to the cell.
        loop {
            let next = pieces(&formula).into_iter().find_map(|piece| match piece {
                Piece::Name(name) | Piece::Function(name)
                    if field_in(name).is_some() && leads(name) =>
                {
                    Some(name)
                }
                _ => None,
            });
            let Some(name) = next.map(str::to_owned) else {
                return fields;
            };
            let field = field_in(&name).expect("it is one").to_owned();
            if fields.last() != Some(&field) {
                fields.push(field);
            }
            formula = self.formula_of_name(&name).unwrap_or_default().to_owned();
        }
    }

    /// What a name of the engine stands for.
    pub(crate) fn formula_of_name(&self, name: &str) -> Option<&str> {
        let mut names = self.model.workbook.defined_names.iter();
        let found = names.find(|there| there.name == name)?;
        Some(&found.formula)
    }
}

/// The value of a field as a formula of the engine.
fn constant(field: &FieldValue) -> String {
    let Some(value) = field.canonical() else {
        return constant_of_empty();
    };
    match field.kind() {
        FieldType::Number | FieldType::Money(_) | FieldType::Percent => value.into(),
        FieldType::YesNo => value.to_uppercase(),
        FieldType::Date => format!("DATE({})", numbers_of(value, '-')),
        FieldType::Time => format!("TIME({})", numbers_of(value, ':')),
        FieldType::Text | FieldType::Choice(_) => format!("\"{}\"", value.replace('"', "\"\"")),
    }
}

/// A cell where nobody wrote anything.
fn constant_of_empty() -> String {
    format!("{}!$B$1", quote(HIDDEN))
}

/// The name of an input in formulas of the engine and of Excel, where `q1` is a cell.
fn input_for_engine(name: &str) -> String {
    let is_cell = !matches!(pieces(name)[..], [Piece::Name(_)]);
    if is_cell || matches!(name, "r" | "c" | "true" | "false") {
        format!("_{name}")
    } else {
        name.into()
    }
}

/// `2026-01-05` as `2026,1,5`, and `14:30` as `14,30,0`.
fn numbers_of(value: &str, between: char) -> String {
    let mut numbers: Vec<u32> = value.split(between).flat_map(str::parse).collect();
    numbers.resize(3, 0);
    let numbers: Vec<String> = numbers.iter().map(u32::to_string).collect();
    numbers.join(",")
}
