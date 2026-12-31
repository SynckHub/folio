//! Functions that take single values, over each value of a range or an array.

use crate::{
    calc_result::CalcResult,
    cast::calc_result_to_array_node,
    expressions::{
        parser::{
            static_analysis::{run_static_analysis_on_node, StaticResult},
            ArrayNode, Node,
        },
        types::CellReferenceIndex,
    },
    functions::Function,
    model::Model,
};

use super::text::common::TextArg;

/// Those that do not look for arrays by themselves.
pub(super) fn takes_one_value(kind: &Function) -> bool {
    matches!(
        kind,
        Function::Round
            | Function::Roundup
            | Function::Rounddown
            | Function::Trunc
            | Function::Mod
            | Function::Quotient
            | Function::Ceiling
            | Function::CeilingMath
            | Function::Floor
            | Function::FloorMath
            | Function::Mround
            | Function::Value
            | Function::Pmt
    )
}

pub(super) fn can_be_array(args: &[Node]) -> bool {
    let mut args = args.iter();
    args.any(|arg| !matches!(run_static_analysis_on_node(arg), StaticResult::Scalar))
}

/// A value as if it was typed in the formula.
fn literal(value: &ArrayNode) -> Node {
    match value {
        ArrayNode::Boolean(value) => Node::BooleanKind(*value),
        ArrayNode::Number(value) => Node::NumberKind(*value),
        ArrayNode::String(value) => Node::StringKind(value.clone()),
        ArrayNode::Error(error) => Node::ErrorKind(error.clone()),
        ArrayNode::Empty => Node::NumberKind(0.0),
    }
}

impl<'a> Model<'a> {
    pub(super) fn evaluate_elementwise(
        &mut self,
        kind: &Function,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(match self.text_arg(arg, cell) {
                Ok(value) => value,
                Err(error) => return error,
            });
        }
        let (rows, columns) = values.iter().fold((1, 1), |(rows, columns), value| {
            let (r, c) = value.dims();
            (rows.max(r), columns.max(c))
        });
        let mut one = |i: usize, j: usize| {
            let args: Vec<Node> = values
                .iter()
                .map(|value| literal(value.elem(i, j)))
                .collect();
            self.evaluate_function_once(kind, &args, cell)
        };
        if rows == 1 && columns == 1 {
            // An argument that is an error is the result, as it came.
            for value in &values {
                if let TextArg::Error(_, error) = value {
                    return error.clone();
                }
            }
            return one(0, 0);
        }
        let array = (0..rows).map(|i| {
            let row = (0..columns).map(|j| calc_result_to_array_node(one(i, j)));
            row.collect()
        });
        CalcResult::Array(array.collect())
    }
}
