//! One formula in many cells, without putting it in any of them: the condition
//! of a look. What is the same in all of a column is calculated once, so that
//! the average or the duplicates of a long column do not take a long time.

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::{
    calc_result::{CalcResult, Range},
    expressions::{
        parser::Node,
        token::Error,
        types::{CellReferenceIndex, CellReferenceRC},
    },
    functions::{
        util::{compare_numbers, parse_date_criterion},
        Function,
    },
    number_format::parse_finite_number,
    Model,
};

/// What a condition says of a cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Is(bool),
    Error(Error),
    /// A text, or several values.
    Neither,
}

/// How often each value is in a range, for `COUNTIF`.
struct Counts {
    numbers: Vec<f64>,
    /// In lower case.
    texts: HashMap<String, f64>,
    empty: Option<f64>,
}

type Corners = (u32, i32, i32, i32, i32);

fn corners(range: &Range) -> Corners {
    let Range { left, right } = range;
    (left.sheet, left.row, left.column, right.row, right.column)
}

/// The parts of a formula that take the place of others in the same cell.
fn parts(node: &mut Node) -> Vec<&mut Node> {
    match node {
        Node::OpConcatenateKind { left, right }
        | Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right }
        | Node::CompareKind { left, right, .. } => vec![left, right],
        Node::UnaryKind { right, .. } => vec![right],
        // Their variables have a value only inside.
        Node::FunctionKind {
            kind: Function::Let | Function::Lambda,
            ..
        } => Vec::new(),
        Node::FunctionKind { args, .. } => args.iter_mut().collect(),
        _ => Vec::new(),
    }
}

/// Whether a formula reads the same in every row.
fn is_fixed(node: &Node) -> bool {
    match node {
        Node::NumberKind(_) | Node::BooleanKind(_) | Node::StringKind(_) => true,
        Node::ReferenceKind { absolute_row, .. } => *absolute_row,
        Node::RangeKind {
            absolute_row1,
            absolute_row2,
            ..
        } => *absolute_row1 && *absolute_row2,
        Node::OpSumKind { left, right, .. } | Node::OpProductKind { left, right, .. } => {
            is_fixed(left) && is_fixed(right)
        }
        Node::FunctionKind { kind, args } => is_summary(kind) && args.iter().all(is_fixed),
        _ => false,
    }
}

/// The functions that take many cells for one number.
fn is_summary(kind: &Function) -> bool {
    matches!(
        kind,
        Function::Average
            | Function::Count
            | Function::Int
            | Function::Counta
            | Function::Large
            | Function::Max
            | Function::Median
            | Function::Min
            | Function::PercentileCompat
            | Function::PercentileInc
            | Function::Round
            | Function::Rounddown
            | Function::Small
            | Function::Stdev
            | Function::StDevP
            | Function::StDevS
            | Function::Sum
    )
}

impl Model<'_> {
    /// Evaluates a formula in each of these cells, (row, column). It is
    /// written for the cell `first`, and moves along as if it was copied. To
    /// be called right after [`Model::evaluate`].
    pub fn evaluate_in_cells(
        &mut self,
        sheet: u32,
        formula: &str,
        first: (i32, i32),
        cells: impl IntoIterator<Item = (i32, i32)>,
    ) -> Result<Vec<Verdict>, String> {
        let context = CellReferenceRC {
            sheet: self.workbook.worksheet(sheet)?.get_name(),
            row: first.0,
            column: first.1,
        };
        let node = self.parse_internal_formula(formula, &context);
        // The formula of each column, with what is the same in all of its rows.
        let mut of_columns: HashMap<i32, Node> = HashMap::new();
        let mut counts: HashMap<Corners, Counts> = HashMap::new();
        let mut verdicts = Vec::new();
        for (row, column) in cells {
            let cell = CellReferenceIndex { sheet, row, column };
            let of_column = of_columns.entry(column).or_insert_with(|| {
                let mut node = node.clone();
                self.fold(&mut node, cell);
                node
            });
            let mut node = of_column.clone();
            self.put_counts(&mut node, cell, &mut counts);
            verdicts.push(match self.evaluate_node_in_context(&node, cell) {
                CalcResult::Boolean(yes) => Verdict::Is(yes),
                CalcResult::Number(number) => Verdict::Is(number != 0.0),
                CalcResult::EmptyCell | CalcResult::EmptyArg => Verdict::Is(false),
                CalcResult::Error { error, .. } => Verdict::Error(error),
                _ => Verdict::Neither,
            });
        }
        Ok(verdicts)
    }

    /// Puts a number in the place of each summary that is the same in all rows.
    fn fold(&mut self, node: &mut Node, cell: CellReferenceIndex) {
        if matches!(node, Node::FunctionKind { .. }) && is_fixed(node) {
            if let CalcResult::Number(number) = self.evaluate_node_in_context(node, cell) {
                *node = Node::NumberKind(number);
            }
            return;
        }
        for part in parts(node) {
            self.fold(part, cell);
        }
    }

    /// Puts a number in the place of each `COUNTIF` that looks for one value.
    fn put_counts(
        &mut self,
        node: &mut Node,
        cell: CellReferenceIndex,
        counts: &mut HashMap<Corners, Counts>,
    ) {
        for part in parts(node) {
            self.put_counts(part, cell, counts);
        }
        let Node::FunctionKind {
            kind: Function::Countif,
            args,
        } = &*node
        else {
            return;
        };
        let [range, wanted] = &args[..] else { return };
        let is_same_range = matches!(
            range,
            Node::RangeKind {
                absolute_row1: true,
                absolute_row2: true,
                ..
            }
        );
        if !is_same_range {
            return;
        }
        let Ok(range) = self.node_to_range(range, cell) else {
            return;
        };
        let wanted = self.evaluate_node_in_context(wanted, cell);
        let key = corners(&range);
        if !counts.contains_key(&key) {
            let new = self.counts(&range);
            counts.insert(key, new);
        }
        let there = &counts[&key];
        let count = match &wanted {
            CalcResult::Number(number) => {
                let first = there
                    .numbers
                    .partition_point(|there| compare_numbers(*there, *number) == Ordering::Less);
                let after = there
                    .numbers
                    .partition_point(|there| compare_numbers(*there, *number) != Ordering::Greater);
                Some((after - first) as f64)
            }
            // Others can be a comparison, a pattern, a number or a date.
            CalcResult::String(text)
                if text.starts_with(char::is_alphabetic)
                    && !text.contains(['*', '?'])
                    && text.to_lowercase().parse::<bool>().is_err()
                    && parse_finite_number(text).is_none()
                    && parse_date_criterion(text, self.locale, self.date_system()).is_none() =>
            {
                let count = there.texts.get(&text.to_lowercase());
                Some(count.copied().unwrap_or(0.0))
            }
            CalcResult::EmptyCell => there.empty,
            _ => return,
        };
        let count = count.or_else(|| match self.evaluate_node_in_context(node, cell) {
            CalcResult::Number(count) => Some(count),
            _ => None,
        });
        let Some(count) = count else { return };
        if matches!(wanted, CalcResult::EmptyCell) {
            counts
                .entry(key)
                .and_modify(|there| there.empty = Some(count));
        }
        *node = Node::NumberKind(count);
    }

    fn counts(&mut self, range: &Range) -> Counts {
        let mut numbers = Vec::new();
        let mut texts: HashMap<String, f64> = HashMap::new();
        let sheet = range.left.sheet;
        let (rows, columns) = self.used_area(sheet).unwrap_or_default();
        for row in range.left.row..=range.right.row.min(rows) {
            for column in range.left.column..=range.right.column.min(columns) {
                match self.evaluate_cell(CellReferenceIndex { sheet, row, column }) {
                    CalcResult::Number(number) => numbers.push(number),
                    CalcResult::String(text) => {
                        // One that is written as a number or a date is that one.
                        let is_like = text.trim_start().starts_with(|c: char| c.is_ascii_digit());
                        let date = || parse_date_criterion(&text, self.locale, self.date_system());
                        let like = parse_finite_number(&text);
                        numbers.extend(like.or_else(|| is_like.then(date).flatten()));
                        *texts.entry(text.to_lowercase()).or_default() += 1.0;
                    }
                    _ => {}
                }
            }
        }
        numbers.sort_by(f64::total_cmp);
        Counts {
            numbers,
            texts,
            empty: None,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::Verdict;
    use crate::test::util::new_empty_model;
    use crate::{calc_result::CalcResult, expressions::types::CellReferenceIndex};

    #[test]
    fn it_gives_what_the_formula_gives_in_its_cell() {
        let mut model = new_empty_model();
        let values = [
            "5",
            "'5",
            "5",
            "abc",
            "ABC",
            "a*",
            "",
            "TRUE",
            "2026-01-02",
            "'2026-01-02",
            "=1/0",
            "'<5",
            "0.3",
            "=0.1+0.2",
            "",
            "'true",
            "x",
        ];
        for (row, value) in (1..).zip(values) {
            model.set_user_input(0, row, 1, value.to_string()).unwrap();
        }
        let formulas = [
            "COUNTIF(A$1:A$17,HERE)>1",
            "COUNTIF($A$1:$A$17,HERE)=1",
            "IF(COUNTIF(A$1:A$17,BELOW)>1,HERE=BELOW,HERE<>\"x\")",
            "HERE>AVERAGE(A$1:A$10)",
            "HERE>=LARGE(A$1:A$10,ROUND(COUNT(A$1:A$10)*50/100,0))",
            "COUNTIF(A$1:HERE,HERE)>1",
            "LET(b,HERE,COUNTIF(A$1:A$17,b)>1)",
        ];
        for formula in formulas {
            let of_row = |row: i32| {
                let formula = formula.replace("HERE", &format!("A{row}"));
                formula.replace("BELOW", &format!("A{}", row + 1))
            };
            for row in 1..=values.len() as i32 {
                let formula = format!("={}", of_row(row));
                model.set_user_input(0, row, 3, formula).unwrap();
            }
            model.evaluate();
            let rows = 1..=values.len() as i32;
            let cells = rows.clone().map(|row| (row, 1));
            let verdicts = model
                .evaluate_in_cells(0, &of_row(1), (1, 1), cells)
                .unwrap();
            for (row, verdict) in rows.zip(verdicts) {
                let (sheet, column) = (0, 3);
                let expected = match model.evaluate_cell(CellReferenceIndex { sheet, row, column })
                {
                    CalcResult::Boolean(yes) => Verdict::Is(yes),
                    CalcResult::Error { error, .. } => Verdict::Error(error),
                    _ => Verdict::Neither,
                };
                assert_eq!(verdict, expected, "{formula} in row {row}");
            }
        }
    }
}
