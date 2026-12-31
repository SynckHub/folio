//! Whether any formula can read some cells, going by what the formulas say.
//! If none can, what is typed in those cells changes no result, and nothing
//! has to be evaluated. Whatever is only known when it is evaluated counts as
//! a reader, so the answer is never no by mistake.

use std::collections::{HashMap, HashSet};

use crate::{
    calc_result::Range,
    expressions::{
        parser::Node,
        types::{CellReferenceIndex, CellReferenceRC},
    },
    functions::Function,
    names::ParsedDefinedName,
    types::{Cell, FormulaValue},
    Model,
};

/// A row or a column as a formula has it: itself, or counted from the cell.
#[derive(Clone, Copy)]
struct Line {
    is_absolute: bool,
    at: i32,
}

impl Line {
    fn seen_from(self, cell: i32) -> i32 {
        if self.is_absolute {
            self.at
        } else {
            self.at + cell
        }
    }

    fn moved(self, by: i32) -> Line {
        Line {
            at: self.at + by,
            ..self
        }
    }
}

/// An area in a formula, by two corners in any order.
#[derive(Clone, Copy)]
struct Area {
    sheet: u32,
    rows: [Line; 2],
    columns: [Line; 2],
}

/// From where to where some lines go for a formula in all of these cells.
fn extent(lines: [Line; 2], first: i32, last: i32) -> (i32, i32) {
    let ends = lines.map(|line| (line.seen_from(first), line.seen_from(last)));
    let [(a, b), (c, d)] = ends;
    (a.min(b).min(c).min(d), a.max(b).max(c).max(d))
}

fn overlap(a: (i32, i32), b: (i32, i32)) -> bool {
    a.0 <= b.1 && b.0 <= a.1
}

fn has(range: &Range, sheet: u32, rows: (i32, i32), columns: (i32, i32)) -> bool {
    range.left.sheet == sheet
        && overlap((range.left.row, range.right.row), rows)
        && overlap((range.left.column, range.right.column), columns)
}

impl Area {
    fn of_range(range: &Range) -> Area {
        let line = |at| Line {
            is_absolute: true,
            at,
        };
        Area {
            sheet: range.left.sheet,
            rows: [line(range.left.row), line(range.right.row)],
            columns: [line(range.left.column), line(range.right.column)],
        }
    }

    /// Whether it reaches one of `ranges` for a formula in a cell from `first`
    /// to `last`.
    fn reaches(&self, ranges: &[Range], first: (i32, i32), last: (i32, i32)) -> bool {
        let rows = extent(self.rows, first.0, last.0);
        let columns = extent(self.columns, first.1, last.1);
        let mut ranges = ranges.iter();
        ranges.any(|range| has(range, self.sheet, rows, columns))
    }
}

/// It is only known when it is evaluated.
struct Unknown;

type Known = Result<(), Unknown>;

impl Model<'_> {
    /// Whether a formula can give something else than now if other values are
    /// typed in these cells. They hold no formula, and did not.
    pub fn can_change_results(&self, typed: &[Range]) -> bool {
        // They are called by names that look like variables.
        if !self.parsed_named_functions.is_empty() {
            return true;
        }
        let tables = self.evaluation.sensitivity_tables.iter();
        let mut tables = tables.map(|table| {
            // With what is above and on the left, which the inputs take.
            let rows = (table.row - 1, table.last_row);
            (table.sheet, rows, (table.column - 1, table.last_column))
        });
        let is_in = |(sheet, rows, columns)| typed.iter().any(|t| has(t, sheet, rows, columns));
        if tables.any(is_in) {
            return true;
        }
        for (sheet, worksheet) in (0u32..).zip(&self.workbook.worksheets) {
            if !worksheet.conditional_formatting.is_empty() {
                return true;
            }
            if worksheet.shared_formulas.is_empty() {
                continue;
            }
            let mut areas: HashMap<i32, Vec<Area>> = HashMap::new();
            for (row, column, cell) in worksheet.sheet_data.cells() {
                let formula = match &*cell {
                    Cell::CellFormula { f, .. } => *f,
                    Cell::ArrayFormula { f, r, v, .. } => {
                        // One without a place can get it, and one with a place
                        // can lose it.
                        let there = ((row, row + r.1 - 1), (column, column + r.0 - 1));
                        if matches!(v, FormulaValue::Error { .. })
                            || is_in((sheet, there.0, there.1))
                        {
                            return true;
                        }
                        *f
                    }
                    _ => continue,
                };
                let areas = match areas.entry(formula) {
                    std::collections::hash_map::Entry::Occupied(known) => known.into_mut(),
                    std::collections::hash_map::Entry::Vacant(new) => {
                        let node = &self.parsed_formulas[sheet as usize][formula as usize].0;
                        let Ok(mut areas) = self.areas_read(node) else {
                            return true;
                        };
                        areas.retain(|area| typed.iter().any(|t| t.left.sheet == area.sheet));
                        new.insert(areas)
                    }
                };
                let at = (row, column);
                if areas.iter().any(|area| area.reaches(typed, at, at)) {
                    return true;
                }
            }
        }
        false
    }

    /// The same for one formula in all cells from `first` to `last`, which is
    /// written for the first, as in [`Model::evaluate_in_cells`].
    pub fn can_change_in_cells(
        &mut self,
        formula: &str,
        first: CellReferenceIndex,
        last: CellReferenceIndex,
        typed: &[Range],
    ) -> bool {
        let Ok(sheet) = self.workbook.worksheet(first.sheet) else {
            return true;
        };
        let context = CellReferenceRC {
            sheet: sheet.get_name(),
            row: first.row,
            column: first.column,
        };
        let node = self.parse_internal_formula(formula, &context);
        let (first, last) = ((first.row, first.column), (last.row, last.column));
        match self.areas_read(&node) {
            Ok(areas) => areas.iter().any(|area| area.reaches(typed, first, last)),
            Err(Unknown) => true,
        }
    }

    /// All that a formula names. It reads nothing else.
    fn areas_read(&self, node: &Node) -> Result<Vec<Area>, Unknown> {
        let mut areas = Vec::new();
        self.find_areas(node, &mut areas, &mut HashSet::new())?;
        Ok(areas)
    }

    fn find_areas<'n>(
        &'n self,
        node: &'n Node,
        areas: &mut Vec<Area>,
        names: &mut HashSet<(Option<u32>, String)>,
    ) -> Known {
        if let Some(area) = self.area_of(node) {
            areas.push(area);
            return Ok(());
        }
        match node {
            // Those have an area.
            Node::ReferenceKind { .. } | Node::RangeKind { .. } => Err(Unknown),
            Node::BooleanKind(_)
            | Node::NumberKind(_)
            | Node::StringKind(_)
            | Node::ArrayKind(_)
            | Node::ErrorKind(_)
            | Node::ParseErrorKind(_)
            | Node::WrongReferenceKind { .. }
            | Node::WrongRangeKind { .. }
            | Node::NamedVariableKind { .. }
            | Node::EmptyArgKind => Ok(()),
            // What is between two results, a table of the engine, a function
            // that has a name.
            Node::OpRangeKind { .. }
            | Node::TableNameKind(_)
            | Node::NamedFunctionKind { .. } => Err(Unknown),
            Node::OpIntersectKind { left, right }
            | Node::OpConcatenateKind { left, right }
            | Node::OpSumKind { left, right, .. }
            | Node::OpProductKind { left, right, .. }
            | Node::OpPowerKind { left, right }
            | Node::CompareKind { left, right, .. } => {
                self.find_areas(left, areas, names)?;
                self.find_areas(right, areas, names)
            }
            Node::UnaryKind { right: child, .. }
            | Node::ImplicitIntersection { child, .. }
            | Node::LambdaDefKind { body: child, .. }
            // What it spilled over holds nothing that is typed.
            | Node::SpillRangeOperator { child } => self.find_areas(child, areas, names),
            Node::OpUnionKind(nodes) => self.find_all(nodes, areas, names),
            Node::LambdaCallKind { lambda, args } => {
                self.find_areas(lambda, areas, names)?;
                self.find_all(args, areas, names)
            }
            Node::DefinedNameKind { name, scope, .. } => {
                let name = (*scope, name.to_lowercase());
                match self.parsed_defined_names.get(&name) {
                    Some(ParsedDefinedName::Formula(formula)) if names.insert(name) => {
                        self.find_areas(formula, areas, names)
                    }
                    _ => Ok(()),
                }
            }
            Node::FunctionKind { kind, args } => {
                match kind {
                    // They make an address, look at more than a value, or give
                    // something else each time.
                    Function::Indirect
                    | Function::Offset
                    | Function::Cell
                    | Function::Info
                    | Function::Now
                    | Function::Today
                    | Function::Rand
                    | Function::Randbetween
                    | Function::Randarray => return Err(Unknown),
                    // The third is as large as the first, whatever it says.
                    Function::Sumif | Function::Averageif if args.len() == 3 => {
                        let of = self.area_of(&args[0]).ok_or(Unknown)?;
                        let mut values = self.area_of(&args[2]).ok_or(Unknown)?;
                        values.rows = as_long(values.rows, of.rows).ok_or(Unknown)?;
                        values.columns = as_long(values.columns, of.columns).ok_or(Unknown)?;
                        areas.push(values);
                    }
                    _ => {}
                }
                self.find_all(args, areas, names)
            }
        }
    }

    fn find_all<'n>(
        &'n self,
        nodes: &'n [Node],
        areas: &mut Vec<Area>,
        names: &mut HashSet<(Option<u32>, String)>,
    ) -> Known {
        let mut nodes = nodes.iter();
        nodes.try_for_each(|node| self.find_areas(node, areas, names))
    }

    /// The area that a reference, or a name of one, stands for.
    fn area_of(&self, node: &Node) -> Option<Area> {
        let line = |is_absolute: &bool, at: &i32| Line {
            is_absolute: *is_absolute,
            at: *at,
        };
        match node {
            Node::ReferenceKind {
                sheet_index,
                absolute_row,
                absolute_column,
                row,
                column,
                ..
            } => Some(Area {
                sheet: *sheet_index,
                rows: [line(absolute_row, row); 2],
                columns: [line(absolute_column, column); 2],
            }),
            Node::RangeKind {
                sheet_index,
                absolute_row1,
                absolute_column1,
                row1,
                column1,
                absolute_row2,
                absolute_column2,
                row2,
                column2,
                ..
            } => Some(Area {
                sheet: *sheet_index,
                rows: [line(absolute_row1, row1), line(absolute_row2, row2)],
                columns: [
                    line(absolute_column1, column1),
                    line(absolute_column2, column2),
                ],
            }),
            Node::DefinedNameKind { name, scope, .. } => {
                match self
                    .parsed_defined_names
                    .get(&(*scope, name.to_lowercase()))?
                {
                    ParsedDefinedName::CellReference(cell) => Some(Area::of_range(&Range {
                        left: *cell,
                        right: *cell,
                    })),
                    ParsedDefinedName::RangeReference(range) => Some(Area::of_range(range)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// Lines from the first of these, and at least as many as those. Not if how
/// many there are depends on the cell.
fn as_long(lines: [Line; 2], those: [Line; 2]) -> Option<[Line; 2]> {
    let length = |[a, b]: [Line; 2]| (a.is_absolute == b.is_absolute).then(|| (b.at - a.at).abs());
    let length = length(lines)?.max(length(those)?);
    let first = if lines[0].at <= lines[1].at {
        lines[0]
    } else {
        lines[1]
    };
    Some([first, first.moved(length)])
}
