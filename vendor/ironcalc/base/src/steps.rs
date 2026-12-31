//! A formula, calculated one part at a time, as a person would do it.

use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{stringify::to_english_string, Node},
        types::{CellReferenceIndex, CellReferenceRC},
    },
    functions::Function,
    Model,
};

/// Whether nothing is left to calculate in it. A range is a value for the
/// function that takes it.
fn is_value(node: &Node) -> bool {
    matches!(
        node,
        Node::NumberKind(_)
            | Node::StringKind(_)
            | Node::BooleanKind(_)
            | Node::ErrorKind(_)
            | Node::ArrayKind(_)
            | Node::RangeKind { .. }
            | Node::WrongRangeKind { .. }
            | Node::EmptyArgKind
            | Node::ParseErrorKind(_)
    )
}

/// The parts that are calculated before the whole. Some functions look at a
/// reference and not at its value, some have variables, and some need only
/// their first argument to know which of the others counts.
fn parts(node: &mut Node) -> Vec<&mut Node> {
    match node {
        Node::OpConcatenateKind { left, right }
        | Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right }
        | Node::CompareKind { left, right, .. } => vec![left, right],
        Node::UnaryKind { right, .. } => vec![right],
        Node::FunctionKind { kind, args } => match kind {
            Function::Let
            | Function::Lambda
            | Function::Map
            | Function::Reduce
            | Function::Scan
            | Function::Makearray
            | Function::Byrow
            | Function::Bycol
            | Function::Isomitted
            | Function::Offset
            | Function::Row
            | Function::Rows
            | Function::Column
            | Function::Columns
            | Function::Cell
            | Function::Areas
            | Function::Isref
            | Function::Isformula
            | Function::Formulatext
            | Function::Sheet
            | Function::Sheets => Vec::new(),
            Function::If
            | Function::Ifs
            | Function::Iferror
            | Function::Ifna
            | Function::Choose
            | Function::Switch => args.iter_mut().take(1).collect(),
            _ => args.iter_mut().collect(),
        },
        _ => Vec::new(),
    }
}

impl Model<'_> {
    /// What is written of a formula in a cell (row, column) after each step of
    /// its calculation, first the formula itself. The last one is its value. No
    /// more than `most`. It can calculate other cells, so who wants to keep
    /// the state restores it.
    pub fn formula_steps(
        &mut self,
        sheet: u32,
        formula: &str,
        (row, column): (i32, i32),
        most: usize,
    ) -> Result<Vec<String>, String> {
        let context = CellReferenceRC {
            sheet: self.workbook.worksheet(sheet)?.get_name(),
            row,
            column,
        };
        let cell = CellReferenceIndex { sheet, row, column };
        let mut whole = self.parse_internal_formula(formula, &context);
        let mut shown = whole.clone();
        let mut steps = vec![to_english_string(&shown, &context)];
        while steps.len() < most && self.step(&mut shown, &mut whole, cell) {
            let text = to_english_string(&shown, &context);
            if steps.last() != Some(&text) {
                steps.push(text);
            }
        }
        Ok(steps)
    }

    /// Calculates the next part. Every value comes from the formula as it was
    /// written, and only what is shown gets it: a function can do something else
    /// with a cell than with its value.
    fn step(&mut self, shown: &mut Node, whole: &mut Node, cell: CellReferenceIndex) -> bool {
        if is_value(shown) {
            return false;
        }
        for (shown, whole) in parts(shown).into_iter().zip(parts(whole)) {
            if self.step(shown, whole, cell) {
                return true;
            }
        }
        // Only the part that counts goes on.
        if let (
            Node::FunctionKind {
                kind: Function::If,
                args,
            },
            Node::FunctionKind {
                args: whole_args, ..
            },
        ) = (&*shown, &*whole)
        {
            let is_true = match whole_args.first() {
                Some(condition) => match self.evaluate_node_in_context(condition, cell) {
                    CalcResult::Boolean(yes) => Some(yes),
                    CalcResult::Number(number) => Some(number != 0.0),
                    CalcResult::EmptyCell => Some(false),
                    _ => None,
                },
                None => None,
            };
            if let Some(is_true) = is_true {
                let index = if is_true { 1 } else { 2 };
                if let (Some(next), Some(next_whole)) = (args.get(index), whole_args.get(index)) {
                    if !matches!(next, Node::EmptyArgKind) {
                        let (next, next_whole) = (next.clone(), next_whole.clone());
                        *shown = next;
                        *whole = next_whole;
                        return true;
                    }
                }
            }
        }
        let mut result = self.evaluate_node_in_context(whole, cell);
        if let CalcResult::Range { left, right } = &result {
            if left == right {
                result = self.evaluate_cell(*left);
            }
        }
        let value = match result {
            CalcResult::Number(number) => Node::NumberKind(number),
            CalcResult::String(text) => Node::StringKind(text.replace('"', "\"\"")),
            CalcResult::Boolean(yes) => Node::BooleanKind(yes),
            CalcResult::Error { error, .. } => Node::ErrorKind(error),
            CalcResult::EmptyCell | CalcResult::EmptyArg => Node::NumberKind(0.0),
            CalcResult::Array(rows) => Node::ArrayKind(rows),
            CalcResult::Range { left, right } => {
                let sheet_name = match left.sheet == cell.sheet {
                    true => None,
                    false => self
                        .workbook
                        .worksheet(left.sheet)
                        .ok()
                        .map(|sheet| sheet.get_name()),
                };
                Node::RangeKind {
                    sheet_name,
                    sheet_index: left.sheet,
                    absolute_row1: true,
                    absolute_column1: true,
                    row1: left.row,
                    column1: left.column,
                    absolute_row2: true,
                    absolute_column2: true,
                    row2: right.row,
                    column2: right.column,
                }
            }
            // It has a value only in what is around it.
            CalcResult::Union(_) | CalcResult::Lambda(_) => return false,
        };
        *shown = value;
        true
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use crate::test::util::new_empty_model;

    #[test]
    fn each_step_shows_one_more_value() {
        let mut model = new_empty_model();
        model._set("A1", "4");
        model._set("A2", "=A1*2");
        model._set("A3", "text");
        model.evaluate();
        let mut steps = |formula: &str| model.formula_steps(0, formula, (5, 5), 50).unwrap();
        assert_eq!(
            steps("IF(A1>3,SUM(A1:A2)+A2,A3)"),
            [
                "IF(A1>3,SUM(A1:A2)+A2,A3)",
                "IF(4>3,SUM(A1:A2)+A2,A3)",
                "IF(TRUE,SUM(A1:A2)+A2,A3)",
                "SUM(A1:A2)+A2",
                "12+A2",
                "12+8",
                "20",
            ]
        );
        // A cell counts otherwise than its value: the text of one is no error.
        assert_eq!(steps("SUM(A3)").last().unwrap(), "0");
        assert_eq!(steps("IFERROR(1/0,A3)").last().unwrap(), "\"text\"");
        assert_eq!(steps("ROW(A3)"), ["ROW(A3)", "3"]);
    }
}
