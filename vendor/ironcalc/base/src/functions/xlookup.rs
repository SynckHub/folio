use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult,
    expressions::parser::{
        static_analysis::{run_static_analysis_on_node, StaticResult},
        ArrayNode, Node,
    },
    expressions::token::Error,
    model::Model,
};

use super::{
    binary_search::{
        binary_search_descending_or_greater, binary_search_descending_or_smaller,
        binary_search_or_greater, binary_search_or_smaller,
    },
    lookup_and_reference::array_node_to_calc_result,
    util::{compare_values_blanks_last, from_wildcard_to_regex, result_matches_regex},
};

#[derive(PartialEq)]
enum SearchMode {
    StartAtFirstItem = 1,
    StartAtLastItem = -1,
    BinarySearchDescending = -2,
    BinarySearchAscending = 2,
}

#[derive(PartialEq)]
enum MatchMode {
    ExactMatchSmaller = -1,
    ExactMatch = 0,
    ExactMatchLarger = 1,
    WildcardMatch = 2,
}

// lookup_value in array, match_mode search_mode
fn linear_search(
    lookup_value: &CalcResult,
    array: &[CalcResult],
    search_mode: SearchMode,
    match_mode: MatchMode,
) -> Option<usize> {
    let length = array.len();

    match match_mode {
        MatchMode::ExactMatch => {
            // exact match
            for l in 0..length {
                let index = if search_mode == SearchMode::StartAtFirstItem {
                    l
                } else {
                    length - l - 1
                };

                let value = &array[index];
                if compare_values_blanks_last(value, lookup_value) == 0 {
                    return Some(index);
                }
            }
            return None;
        }
        MatchMode::ExactMatchSmaller | MatchMode::ExactMatchLarger => {
            // exact match, if none found return the next smaller/larger item
            let mut found_index = 0;
            let mut approx = None;
            let m_mode = match_mode as i32;
            for l in 0..length {
                let index = if search_mode == SearchMode::StartAtFirstItem {
                    l
                } else {
                    length - l - 1
                };

                let value = &array[index];
                let c = compare_values_blanks_last(value, lookup_value);
                if c == 0 {
                    return Some(index);
                } else if c == m_mode {
                    match approx {
                        None => {
                            approx = Some(value.clone());
                            found_index = index;
                        }
                        Some(ref p) => {
                            if compare_values_blanks_last(p, value) == m_mode {
                                approx = Some(value.clone());
                                found_index = index;
                            }
                        }
                    }
                }
            }
            if approx.is_none() {
                return None;
            } else {
                return Some(found_index);
            }
        }
        MatchMode::WildcardMatch => {
            let result_matches: Box<dyn Fn(&CalcResult) -> bool> =
                if let CalcResult::String(s) = &lookup_value {
                    if let Ok(reg) = from_wildcard_to_regex(&s.to_lowercase(), true) {
                        Box::new(move |x| result_matches_regex(x, &reg))
                    } else {
                        Box::new(move |_| false)
                    }
                } else {
                    Box::new(move |x| compare_values_blanks_last(x, lookup_value) == 0)
                };
            for l in 0..length {
                let index = if search_mode == SearchMode::StartAtFirstItem {
                    l
                } else {
                    length - l - 1
                };
                let value = &array[index];
                if result_matches(value) {
                    return Some(index);
                }
            }
        }
    }
    None
}

impl<'a> Model<'a> {
    /// The XLOOKUP function searches a range or an array, and then returns the item corresponding
    /// to the first match it finds. If no match exists, then XLOOKUP can return the closest (approximate) match.
    /// =XLOOKUP(lookup_value, lookup_array, return_array, [if_not_found], [match_mode], [search_mode])
    ///
    /// lookup_array is a single row or column. return_array has as many rows as a column that is
    /// searched, or as many columns as a row, and the whole row or column is returned.
    /// Otherwise #VALUE! is returned
    /// [if_not_found]
    /// Where a valid match is not found, return the [if_not_found] text you supply.
    /// If a valid match is not found, and [if_not_found] is missing, #N/A is returned.
    ///
    /// [match_mode]
    /// Specify the match type:
    ///   *  0 - Exact match. If none found, return #N/A. This is the default.
    ///   * -1 - Exact match. If none found, return the next smaller item.
    ///   *  1 - Exact match. If none found, return the next larger item.
    ///   *  2 - A wildcard match where *, ?, and ~ have special meaning.
    ///
    /// [search_mode]
    /// Specify the search mode to use:
    ///   *  1 - Perform a search starting at the first item. This is the default.
    ///   * -1 - Perform a reverse search starting at the last item.
    ///   *  2 - Perform a binary search that relies on lookup_array being sorted
    ///      in ascending order. If not sorted, invalid results will be returned.
    ///   * -2 - Perform a binary search that relies on lookup_array being sorted
    ///     in descending order. If not sorted, invalid results will be returned.
    pub(crate) fn fn_xlookup(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        match self.xlookup_reference(args, cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            result => result,
        }
    }

    /// XLOOKUP where a reference is expected: `XLOOKUP(…):XLOOKUP(…)`. What it
    /// finds in cells is a reference to them, also to a single one.
    pub(crate) fn xlookup_reference(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() < 3 || args.len() > 6 {
            return CalcResult::new_args_number_error(cell);
        }
        let lookup_value = self.evaluate_node_in_context(&args[0], cell);
        if lookup_value.is_error() {
            return lookup_value;
        }
        // Get optional arguments
        let if_not_found = if args.len() >= 4 {
            let v = self.evaluate_node_in_context(&args[3], cell);
            match v {
                CalcResult::EmptyArg => CalcResult::Error {
                    error: Error::NA,
                    origin: cell,
                    message: "Not found".to_string(),
                },
                _ => v,
            }
        } else {
            // default
            CalcResult::Error {
                error: Error::NA,
                origin: cell,
                message: "Not found".to_string(),
            }
        };
        let match_mode = if args.len() >= 5 {
            match self.get_number(&args[4], cell) {
                Ok(c) => match c.floor() as i32 {
                    -1 => MatchMode::ExactMatchSmaller,
                    1 => MatchMode::ExactMatchLarger,
                    0 => MatchMode::ExactMatch,
                    2 => MatchMode::WildcardMatch,
                    _ => {
                        return CalcResult::Error {
                            error: Error::VALUE,
                            origin: cell,
                            message: "Unexpected number".to_string(),
                        };
                    }
                },
                Err(s) => return s,
            }
        } else {
            // default
            MatchMode::ExactMatch
        };
        let search_mode = if args.len() == 6 {
            match self.get_number(&args[5], cell) {
                Ok(c) => match c.floor() as i32 {
                    1 => SearchMode::StartAtFirstItem,
                    -1 => SearchMode::StartAtLastItem,
                    -2 => SearchMode::BinarySearchDescending,
                    2 => SearchMode::BinarySearchAscending,
                    _ => {
                        return CalcResult::Error {
                            error: Error::ERROR,
                            origin: cell,
                            message: "Unexpected number".to_string(),
                        };
                    }
                },
                Err(s) => return s,
            }
        } else {
            // default
            SearchMode::StartAtFirstItem
        };
        let lookup = self.evaluate_node_with_reference(&args[1], cell);
        // The size of what is searched, before it is clipped to the used area
        let (rows, columns) = match &lookup {
            CalcResult::Range { left, right } => {
                (right.row - left.row + 1, right.column - left.column + 1)
            }
            CalcResult::Array(array) => (
                array.len() as i32,
                array.first().map_or(0, |row| row.len() as i32),
            ),
            _ => (1, 1),
        };
        if rows > 1 && columns > 1 {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "Second argument must be a vector".to_string(),
            );
        }
        let is_column = columns == 1;
        let array = match lookup {
            CalcResult::Range { left, right } => {
                match self.clip_to_used_area(
                    left.sheet,
                    left.row,
                    left.column,
                    right.row,
                    right.column,
                ) {
                    Ok((row, column)) => {
                        let right = CellReferenceIndex {
                            sheet: left.sheet,
                            row,
                            column,
                        };
                        self.whole_vector(&left, &right, is_column)
                    }
                    Err(message) => return CalcResult::new_error(Error::ERROR, cell, message),
                }
            }
            CalcResult::Array(array) => array
                .iter()
                .flatten()
                .map(|value| array_node_to_calc_result(value, cell))
                .collect::<Vec<_>>()
                .into(),
            error @ CalcResult::Error { .. } => return error,
            value => vec![value].into(),
        };
        let index = match search_mode {
            SearchMode::StartAtFirstItem | SearchMode::StartAtLastItem => {
                let from_the_end = search_mode == SearchMode::StartAtLastItem;
                let is_it = |value: &_| compare_values_blanks_last(value, &lookup_value) == 0;
                let found = match match_mode {
                    MatchMode::ExactMatch => array.find(&lookup_value, from_the_end, is_it),
                    _ => None,
                };
                found.unwrap_or_else(|| {
                    linear_search(&lookup_value, array.values(), search_mode, match_mode)
                })
            }
            SearchMode::BinarySearchAscending | SearchMode::BinarySearchDescending => {
                let ascending = search_mode == SearchMode::BinarySearchAscending;
                let index = match (&match_mode, ascending) {
                    (MatchMode::WildcardMatch, _) => {
                        return CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Cannot use wildcard in binary search".to_string(),
                        )
                    }
                    (MatchMode::ExactMatchLarger, true) => {
                        binary_search_or_greater(&lookup_value, array.values())
                    }
                    (MatchMode::ExactMatchLarger, false) => {
                        binary_search_descending_or_greater(&lookup_value, array.values())
                    }
                    (_, true) => binary_search_or_smaller(&lookup_value, array.values()),
                    (_, false) => {
                        binary_search_descending_or_smaller(&lookup_value, array.values())
                    }
                };
                index.map(|index| index as usize).filter(|index| {
                    match_mode != MatchMode::ExactMatch
                        || compare_values_blanks_last(array.get(*index), &lookup_value) == 0
                })
            }
        };
        let Some(index) = index.map(|index| index as i32) else {
            return if_not_found;
        };
        let wrong_size = || {
            CalcResult::new_error(
                Error::VALUE,
                cell,
                "Arrays must be of the same size".to_string(),
            )
        };
        // What is found is the whole row, or column, of what is returned.
        match self.evaluate_node_with_reference(&args[2], cell) {
            CalcResult::Range {
                mut left,
                mut right,
            } => {
                if is_column && right.row - left.row + 1 == rows {
                    left.row += index;
                    right.row = left.row;
                } else if rows == 1 && right.column - left.column + 1 == columns {
                    left.column += index;
                    right.column = left.column;
                } else {
                    return wrong_size();
                }
                CalcResult::Range { left, right }
            }
            CalcResult::Array(array) => {
                let found: Vec<Vec<ArrayNode>> = if is_column && array.len() as i32 == rows {
                    vec![array[index as usize].clone()]
                } else if rows == 1 && array.iter().all(|row| row.len() as i32 == columns) {
                    array
                        .iter()
                        .map(|row| vec![row[index as usize].clone()])
                        .collect()
                } else {
                    return wrong_size();
                };
                match found.as_slice() {
                    [row] if row.len() == 1 => array_node_to_calc_result(&row[0], cell),
                    _ => CalcResult::Array(found),
                }
            }
            error @ CalcResult::Error { .. } => error,
            value if rows == 1 && columns == 1 => value,
            _ => wrong_size(),
        }
    }

    /// Runs a function that looks for its first argument once for each value,
    /// if that is a list. Each gives a single value: the first, if it finds
    /// more.
    pub(crate) fn for_each_lookup_value(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        function: fn(&mut Self, &[Node], CellReferenceIndex) -> CalcResult,
    ) -> CalcResult {
        let single = match args.first() {
            None | Some(Node::ReferenceKind { .. } | Node::NumberKind(_) | Node::StringKind(_)) => {
                true
            }
            Some(node) => matches!(run_static_analysis_on_node(node), StaticResult::Scalar),
        };
        if single {
            return function(self, args, cell);
        }
        let values = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::Array(values) => values,
            CalcResult::Range { left, right } if left != right => self.evaluate_range(left, right),
            _ => return function(self, args, cell),
        };
        let mut args = args.to_vec();
        let mut results = Vec::with_capacity(values.len());
        for row in values {
            let mut found = Vec::with_capacity(row.len());
            for value in row {
                args[0] = match value {
                    ArrayNode::Number(number) => Node::NumberKind(number),
                    ArrayNode::String(text) => Node::StringKind(text),
                    ArrayNode::Boolean(boolean) => Node::BooleanKind(boolean),
                    ArrayNode::Error(error) => Node::ErrorKind(error),
                    ArrayNode::Empty => Node::EmptyArgKind,
                };
                found.push(match function(self, &args, cell) {
                    CalcResult::Range { left, .. } => {
                        let value = self.evaluate_cell(left);
                        calc_result_to_array_node(value)
                    }
                    CalcResult::Array(array) => array
                        .into_iter()
                        .flatten()
                        .next()
                        .unwrap_or(ArrayNode::Empty),
                    value => calc_result_to_array_node(value),
                });
            }
            results.push(found);
        }
        CalcResult::Array(results)
    }
}

fn calc_result_to_array_node(value: CalcResult) -> ArrayNode {
    match value {
        CalcResult::Number(number) => ArrayNode::Number(number),
        CalcResult::String(text) => ArrayNode::String(text),
        CalcResult::Boolean(boolean) => ArrayNode::Boolean(boolean),
        CalcResult::Error { error, .. } => ArrayNode::Error(error),
        CalcResult::EmptyCell | CalcResult::EmptyArg => ArrayNode::Empty,
        _ => ArrayNode::Error(Error::VALUE),
    }
}
