use crate::columns::Wanted;
use crate::constants::{LAST_COLUMN, LAST_ROW};
use crate::expressions::types::CellReferenceIndex;
use crate::functions::util::build_criteria;
use crate::{
    calc_result::{CalcResult, Range},
    expressions::parser::{ArrayNode, Node},
    expressions::token::Error,
    model::Model,
};

/// A compiled criterion predicate, as returned by `build_criteria`.
type Criterion<'c> = Box<dyn Fn(&CalcResult) -> bool + 'c>;

/// Converts a single array element into the equivalent scalar `CalcResult`,
/// used to feed `build_criteria` from an inline-array criteria argument.
fn array_node_to_calc_result(node: &ArrayNode, cell: CellReferenceIndex) -> CalcResult {
    match node {
        ArrayNode::Number(n) => CalcResult::Number(*n),
        ArrayNode::Boolean(b) => CalcResult::Boolean(*b),
        ArrayNode::String(s) => CalcResult::String(s.clone()),
        ArrayNode::Error(e) => CalcResult::Error {
            error: e.clone(),
            origin: cell,
            message: "".to_string(),
        },
        ArrayNode::Empty => CalcResult::EmptyCell,
    }
}

impl<'a> Model<'a> {
    pub(crate) fn fn_countif(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() == 2 {
            let arguments = vec![args[0].clone(), args[1].clone()];
            self.fn_countifs(&arguments, cell)
        } else {
            CalcResult::new_args_number_error(cell)
        }
    }

    /// AVERAGEIF(criteria_range, criteria, [average_range])
    /// if average_rage is missing then criteria_range will be used
    pub(crate) fn fn_averageif(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (criteria_range, criteria, average_range) = match args.len() {
            2 => (&args[0], &args[1], &args[0]),
            3 => (&args[0], &args[1], &args[2]),
            _ => return CalcResult::new_args_number_error(cell),
        };
        let (criteria_range, average_range) =
            match self.if_ranges(criteria_range, average_range, cell) {
                Ok(ranges) => ranges,
                Err(e) => return e,
            };
        let criterion = self.evaluate_node_in_context(criteria, cell);
        let fn_criteria = [build_criteria(&criterion, self.locale, self.date_system())];
        let wanted = [Wanted::of_criterion(
            &criterion,
            self.locale,
            self.date_system(),
        )];
        let mut total = 0.0;
        let mut count = 0.0;
        if let Err(e) = self.run_ifs(
            &average_range,
            std::slice::from_ref(&criteria_range),
            (&fn_criteria, &wanted),
            cell,
            |value| {
                total += value;
                count += 1.0;
            },
        ) {
            return e;
        }
        if count == 0.0 {
            return CalcResult::Error {
                error: Error::DIV,
                origin: cell,
                message: "division by 0".to_string(),
            };
        }
        CalcResult::Number(total / count)
    }

    /// Runs a function such as SUMIFS once for each value of a criterion that is
    /// a list, as in `SUM(SUMIFS(A:A, B:B, {1,2}))`. The criteria are every
    /// second argument from `first` on. Two lists go side by side if they have
    /// the same shape, and one is repeated along the other if it is a single
    /// row or column.
    pub(crate) fn for_each_criterion(
        &mut self,
        args: &[Node],
        first: usize,
        cell: CellReferenceIndex,
        function: fn(&mut Self, &[Node], CellReferenceIndex) -> CalcResult,
    ) -> CalcResult {
        let mut lists = Vec::new();
        for index in (first..args.len()).step_by(2) {
            // A list comes from an array, from a function or from an
            // operation. What refers to cells is left to the function.
            if matches!(
                args[index],
                Node::ReferenceKind { .. } | Node::NumberKind(_) | Node::StringKind(_)
            ) {
                continue;
            }
            match self.evaluate_node_in_context(&args[index], cell) {
                CalcResult::Array(list) => lists.push((index, list)),
                CalcResult::Range { left, right } if left != right => {
                    lists.push((index, self.evaluate_range(left, right)));
                }
                _ => {}
            }
        }
        if lists.is_empty() {
            return function(self, args, cell);
        }
        let rows = lists.iter().map(|(_, list)| list.len()).max().unwrap_or(0);
        let columns = lists
            .iter()
            .filter_map(|(_, list)| list.first().map(Vec::len))
            .max()
            .unwrap_or(0);
        let mut args = args.to_vec();
        let mut result = Vec::with_capacity(rows);
        for row in 0..rows {
            let mut results = Vec::with_capacity(columns);
            for column in 0..columns {
                let mut missing = false;
                for (index, list) in &lists {
                    let values = list.get(if list.len() == 1 { 0 } else { row });
                    let value = values
                        .and_then(|values| values.get(if values.len() == 1 { 0 } else { column }));
                    args[*index] = match value {
                        Some(ArrayNode::Number(number)) => Node::NumberKind(*number),
                        Some(ArrayNode::String(text)) => Node::StringKind(text.clone()),
                        Some(ArrayNode::Boolean(boolean)) => Node::BooleanKind(*boolean),
                        Some(ArrayNode::Error(error)) => Node::ErrorKind(error.clone()),
                        Some(ArrayNode::Empty) => Node::EmptyArgKind,
                        None => {
                            missing = true;
                            break;
                        }
                    };
                }
                results.push(if missing {
                    ArrayNode::Error(Error::NA)
                } else {
                    match function(self, &args, cell) {
                        CalcResult::Number(number) => ArrayNode::Number(number),
                        CalcResult::Error { error, .. } => ArrayNode::Error(error),
                        _ => ArrayNode::Error(Error::VALUE),
                    }
                });
            }
            result.push(results);
        }
        CalcResult::Array(result)
    }

    // FIXME: This function shares a lot of code with apply_ifs. Can we merge them?
    pub(crate) fn fn_countifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let args_count = args.len();
        if args_count < 2 || !args_count.is_multiple_of(2) {
            return CalcResult::new_args_number_error(cell);
        }

        let case_count = args_count / 2;
        // NB: this is a beautiful example of the borrow checker
        // The order of these two definitions cannot be swapped.
        let mut criteria = Vec::new();
        let mut fn_criteria = Vec::new();
        let ranges = &mut Vec::new();
        for case_index in 0..case_count {
            let criterion = self.evaluate_node_in_context(&args[case_index * 2 + 1], cell);
            criteria.push(criterion);
            // NB: We cannot do:
            // fn_criteria.push(build_criteria(&criterion));
            // because criterion doesn't live long enough
            // TODO test ranges are all of the same size
            match self.node_to_range(&args[case_index * 2], cell) {
                Ok(range) => ranges.push(range),
                Err(e) => return e,
            }
        }
        let mut wanted = Vec::with_capacity(criteria.len());
        for criterion in criteria.iter() {
            fn_criteria.push(build_criteria(criterion, self.locale, self.date_system()));
            wanted.push(Wanted::of_criterion(
                criterion,
                self.locale,
                self.date_system(),
            ));
        }

        let mut total = 0.0;
        let first_range = &ranges[0];
        let left_row = first_range.left.row;
        let left_column = first_range.left.column;
        let right_row = first_range.right.row;
        let right_column = first_range.right.column;

        // The ranges can be on different sheets: past the used area of all of
        // them, every cell of every range is empty.
        let mut max_row = 0;
        let mut max_column = 0;
        for range in ranges.iter() {
            let (row, column) = match self.used_area(range.left.sheet) {
                Ok(area) => area,
                Err(message) => return CalcResult::new_error(Error::ERROR, cell, message),
            };
            max_row = max_row.max(row);
            max_column = max_column.max(column);
        }

        let open_row = left_row == 1 && right_row == LAST_ROW;
        let open_column = left_column == 1 && right_column == LAST_COLUMN;

        // The cells beyond the used area are taken as empty without being
        // read; every range depends on them, so they go on record first.
        for range in ranges.iter() {
            let sheet = range.left.sheet;
            let (top, left) = (range.left.row, range.left.column);
            let (bottom, right) = (range.right.row, range.right.column);
            if open_row {
                let first_skipped = top + (max_row + 1 - left_row);
                self.record_seen_empty_range(sheet, first_skipped, left, bottom, right);
            }
            if open_column {
                let first_skipped = left + (max_column + 1 - left_column);
                let last_walked_row = if open_row {
                    top + (max_row - left_row)
                } else {
                    bottom
                };
                self.record_seen_empty_range(sheet, top, first_skipped, last_walked_row, right);
            }
        }

        let mut first_row = left_row;
        if left_column == right_column {
            let last_row = if open_row { max_row } else { right_row };
            let rows = last_row - left_row;
            if let Some(rows) = self.rows_that_match(ranges, rows, &fn_criteria, &wanted) {
                total = rows.len() as f64;
                first_row = last_row + 1;
            }
        }
        for row in first_row..right_row + 1 {
            if open_row && row > max_row {
                // If the row is larger than the max row in the sheet then all cells are empty.
                // We compute it only once
                let mut is_true = true;
                for fn_criterion in fn_criteria.iter() {
                    if !fn_criterion(&CalcResult::EmptyCell) {
                        is_true = false;
                        break;
                    }
                }
                if is_true {
                    total += ((LAST_ROW - max_row) * (right_column - left_column + 1)) as f64;
                }
                break;
            }
            for column in left_column..right_column + 1 {
                if open_column && column > max_column {
                    // If the column is larger than the max column in the sheet then all cells are empty.
                    // We compute it only once
                    let mut is_true = true;
                    for fn_criterion in fn_criteria.iter() {
                        if !fn_criterion(&CalcResult::EmptyCell) {
                            is_true = false;
                            break;
                        }
                    }
                    if is_true {
                        total += (LAST_COLUMN - max_column) as f64;
                    }
                    break;
                }
                let mut is_true = true;
                for case_index in 0..case_count {
                    // We check if value in range n meets criterion n
                    let range = &ranges[case_index];
                    let fn_criterion = &fn_criteria[case_index];
                    let value = self.evaluate_cell(CellReferenceIndex {
                        sheet: range.left.sheet,
                        row: range.left.row + row - first_range.left.row,
                        column: range.left.column + column - first_range.left.column,
                    });
                    if !fn_criterion(&value) {
                        is_true = false;
                        break;
                    }
                }
                if is_true {
                    total += 1.0;
                }
            }
        }
        CalcResult::Number(total)
    }

    pub(crate) fn apply_ifs<F>(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        apply: F,
    ) -> Result<(), CalcResult>
    where
        F: FnMut(f64),
    {
        let args_count = args.len();
        if args_count < 3 || args_count.is_multiple_of(2) {
            return Err(CalcResult::new_args_number_error(cell));
        }
        let sum_range = self.node_to_range(&args[0], cell)?;

        let case_count = (args_count - 1) / 2;
        // NB: this is a beautiful example of the borrow checker
        // The order of these two definitions cannot be swapped.
        let mut criteria = Vec::new();
        let mut fn_criteria = Vec::new();
        let ranges = &mut Vec::new();
        for case_index in 1..=case_count {
            let criterion = self.evaluate_node_in_context(&args[case_index * 2], cell);
            // NB: criterion might be an error. That's ok
            criteria.push(criterion);
            // NB: We cannot do:
            // fn_criteria.push(build_criteria(&criterion));
            // because criterion doesn't live long enough
            // TODO test ranges are of the same size as sum_range
            ranges.push(self.node_to_range(&args[case_index * 2 - 1], cell)?);
        }
        let mut wanted = Vec::with_capacity(criteria.len());
        for criterion in criteria.iter() {
            fn_criteria.push(build_criteria(criterion, self.locale, self.date_system()));
            wanted.push(Wanted::of_criterion(
                criterion,
                self.locale,
                self.date_system(),
            ));
        }

        self.run_ifs(
            &sum_range,
            ranges.as_slice(),
            (&fn_criteria, &wanted),
            cell,
            apply,
        )
    }

    /// Walks `sum_range` and applies `apply` to every numeric cell whose parallel
    /// cell in each criteria range satisfies the matching criterion. `ranges` and
    /// `fn_criteria` are parallel (one criteria range and one predicate per case).
    ///
    /// Shared by [`Model::apply_ifs`] and the array-criteria path of SUMIF.
    pub(crate) fn run_ifs<F>(
        &mut self,
        sum_range: &Range,
        ranges: &[Range],
        (fn_criteria, wanted): (&[Criterion<'_>], &[Option<Wanted>]),
        cell: CellReferenceIndex,
        mut apply: F,
    ) -> Result<(), CalcResult>
    where
        F: FnMut(f64),
    {
        let left_row = sum_range.left.row;
        let left_column = sum_range.left.column;
        let mut right_row = sum_range.right.row;
        let mut right_column = sum_range.right.column;

        // A range that reaches the last row or column is clipped wherever it
        // starts: SUMIF over a whole column moves its range of values to end
        // there, and the cells past the used area are empty all the same.
        let clip_row = if right_row == LAST_ROW { 1 } else { left_row };
        let clip_column = if right_column == LAST_COLUMN {
            1
        } else {
            left_column
        };
        match self.clip_to_used_area(
            sum_range.left.sheet,
            clip_row,
            clip_column,
            right_row,
            right_column,
        ) {
            Ok((r, c)) => {
                right_row = r;
                right_column = c;
            }
            Err(message) => return Err(CalcResult::new_error(Error::ERROR, cell, message)),
        }

        if left_column == right_column {
            let rows = right_row - left_row;
            if let Some(rows) = self.rows_that_match(ranges, rows, fn_criteria, wanted) {
                for row in rows {
                    let v = self.evaluate_cell(CellReferenceIndex {
                        sheet: sum_range.left.sheet,
                        row: left_row + row,
                        column: left_column,
                    });
                    match v {
                        CalcResult::Number(n) => apply(n),
                        CalcResult::Error { .. } => return Err(v),
                        _ => {}
                    }
                }
                return Ok(());
            }
        }

        for row in left_row..right_row + 1 {
            for column in left_column..right_column + 1 {
                let mut is_true = true;
                for (range, fn_criterion) in ranges.iter().zip(fn_criteria.iter()) {
                    // We check if value in range n meets criterion n
                    let value = self.evaluate_cell(CellReferenceIndex {
                        sheet: range.left.sheet,
                        row: range.left.row + row - sum_range.left.row,
                        column: range.left.column + column - sum_range.left.column,
                    });
                    if !fn_criterion(&value) {
                        is_true = false;
                        break;
                    }
                }
                if is_true {
                    let v = self.evaluate_cell(CellReferenceIndex {
                        sheet: sum_range.left.sheet,
                        row,
                        column,
                    });
                    match v {
                        CalcResult::Number(n) => apply(n),
                        CalcResult::Error { .. } => return Err(v),
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    /// The rows where the first column of every range meets its criterion,
    /// counted from their top, up to `last`. `None` if the first range is not
    /// kept: then each row has to be looked at.
    fn rows_that_match(
        &mut self,
        ranges: &[Range],
        last: i32,
        fn_criteria: &[Criterion<'_>],
        wanted: &[Option<Wanted>],
    ) -> Option<Vec<i32>> {
        let mut kept = Vec::with_capacity(ranges.len());
        for (index, range) in ranges.iter().enumerate() {
            let rows = (range.left.row, range.left.row + last);
            let place = (range.left.sheet, range.left.column);
            // All of the first range is read, and of the others only the rows
            // where those before match. Where reads are on record they are
            // made one by one.
            let column = match index {
                0 => Some(self.column(place, rows, true)?),
                _ if self.evaluation.record_reads => None,
                _ => self.column(place, rows, false),
            };
            kept.push(column);
        }
        let candidates = kept.iter().zip(ranges).zip(wanted);
        let candidates = candidates.filter_map(|((column, range), wanted)| {
            Some((column.as_ref()?, range.left.row, wanted.as_ref()?))
        });
        let fewest = candidates
            .min_by_key(|(column, first, wanted)| column.count_with(wanted, *first, first + last));
        let candidates: Vec<i32> = match fewest {
            Some((column, first, wanted)) => {
                let rows = column.rows_with(wanted, first, first + last);
                rows.into_iter().map(|row| row - first).collect()
            }
            None => (0..=last).collect(),
        };
        let mut found = Vec::new();
        'rows: for row in candidates {
            for ((range, column), fn_criterion) in ranges.iter().zip(&kept).zip(fn_criteria) {
                let at = range.left.row + row;
                let is_met = match column {
                    Some(column) => fn_criterion(column.value(at)),
                    None => fn_criterion(&self.evaluate_cell(CellReferenceIndex {
                        sheet: range.left.sheet,
                        row: at,
                        column: range.left.column,
                    })),
                };
                if !is_met {
                    continue 'rows;
                }
            }
            found.push(row);
        }
        Some(found)
    }

    /// The range that is tested and the range of the values of SUMIF and
    /// AVERAGEIF.
    ///
    /// Only the top left cell of the range of values counts: the values are the
    /// cells in the positions of the range that is tested, so
    /// `SUMIF(A1:A9,"x",B1)` adds over B1:B9 and `SUMIF(A1:A3,"x",B1:B9)` over
    /// B1:B3.
    fn if_ranges(
        &mut self,
        criteria_range: &Node,
        value_range: &Node,
        cell: CellReferenceIndex,
    ) -> Result<(Range, Range), CalcResult> {
        let mut value_range = self.node_to_range(value_range, cell)?;
        let criteria_range = self.node_to_range(criteria_range, cell)?;
        value_range.right.row = (value_range.left.row + criteria_range.right.row
            - criteria_range.left.row)
            .min(LAST_ROW);
        value_range.right.column = (value_range.left.column + criteria_range.right.column
            - criteria_range.left.column)
            .min(LAST_COLUMN);
        Ok((criteria_range, value_range))
    }

    /// Evaluates `node` and requires it to be a single-sheet range.
    ///
    /// The node is evaluated in reference context, so a reference stays a range
    /// even when it points at a single cell: `COUNTIF(A1,"x")` counts over the
    /// 1x1 range A1, as in Excel.
    pub(crate) fn node_to_range(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Range, CalcResult> {
        let value = self.evaluate_node_with_reference(node, cell);
        if value.is_error() {
            return Err(value);
        }
        if let CalcResult::Range { left, right } = value {
            if left.sheet != right.sheet {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Ranges are in different sheets".to_string(),
                ));
            }
            Ok(Range { left, right })
        } else {
            Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected a range".to_string(),
            ))
        }
    }

    /// SUMIF where the `criteria` argument may be a single value, a range or an
    /// array. A scalar criterion yields a single sum; a range or array criterion
    /// spills one sum per criterion element, preserving the criteria's shape.
    pub(crate) fn sumif(
        &mut self,
        criteria_range: &Node,
        criteria: &Node,
        sum_range: &Node,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let (criteria_range, sum_range) = match self.if_ranges(criteria_range, sum_range, cell) {
            Ok(ranges) => ranges,
            Err(e) => return e,
        };
        let criteria_value = self.evaluate_node_in_context(criteria, cell);

        // Collect the criteria into a 2-D grid of scalar values. A scalar
        // criterion gives a single sum.
        let criteria_grid: Vec<Vec<CalcResult>> = match criteria_value {
            CalcResult::Range { left, right } => {
                if left.sheet != right.sheet {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Ranges are in different sheets".to_string(),
                    );
                }
                let mut grid = Vec::new();
                for r in left.row..=right.row {
                    let mut row = Vec::new();
                    for c in left.column..=right.column {
                        row.push(self.evaluate_cell(CellReferenceIndex {
                            sheet: left.sheet,
                            row: r,
                            column: c,
                        }));
                    }
                    grid.push(row);
                }
                grid
            }
            CalcResult::Array(array) => array
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|node| array_node_to_calc_result(node, cell))
                        .collect()
                })
                .collect(),
            criterion => {
                let fn_criteria = [build_criteria(&criterion, self.locale, self.date_system())];
                let wanted = [Wanted::of_criterion(
                    &criterion,
                    self.locale,
                    self.date_system(),
                )];
                let mut total = 0.0;
                return match self.run_ifs(
                    &sum_range,
                    std::slice::from_ref(&criteria_range),
                    (&fn_criteria, &wanted),
                    cell,
                    |v| total += v,
                ) {
                    Ok(()) => CalcResult::Number(total),
                    Err(e) => e,
                };
            }
        };

        // Range/array criteria: compute one sum per criterion and spill the
        // results.
        let mut output: Vec<Vec<ArrayNode>> = Vec::with_capacity(criteria_grid.len());
        for criteria_row in &criteria_grid {
            let mut out_row: Vec<ArrayNode> = Vec::with_capacity(criteria_row.len());
            for criterion in criteria_row {
                let fn_criteria = [build_criteria(criterion, self.locale, self.date_system())];
                let wanted = [Wanted::of_criterion(
                    criterion,
                    self.locale,
                    self.date_system(),
                )];
                let mut total = 0.0;
                let node = match self.run_ifs(
                    &sum_range,
                    std::slice::from_ref(&criteria_range),
                    (&fn_criteria, &wanted),
                    cell,
                    |v| total += v,
                ) {
                    Ok(()) => ArrayNode::Number(total),
                    Err(CalcResult::Error { error, .. }) => ArrayNode::Error(error),
                    Err(_) => ArrayNode::Error(Error::ERROR),
                };
                out_row.push(node);
            }
            output.push(out_row);
        }
        CalcResult::Array(output)
    }

    pub(crate) fn fn_averageifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let mut total = 0.0;
        let mut count = 0.0;

        let average = |value: f64| {
            total += value;
            count += 1.0;
        };
        if let Err(e) = self.apply_ifs(args, cell, average) {
            return e;
        }

        if count == 0.0 {
            return CalcResult::Error {
                error: Error::DIV,
                origin: cell,
                message: "division by 0".to_string(),
            };
        }
        CalcResult::Number(total / count)
    }

    pub(crate) fn fn_minifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let mut min = f64::INFINITY;
        let apply_min = |value: f64| min = value.min(min);
        if let Err(e) = self.apply_ifs(args, cell, apply_min) {
            return e;
        }

        if min.is_infinite() {
            min = 0.0;
        }
        CalcResult::Number(min)
    }

    pub(crate) fn fn_maxifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let mut max = -f64::INFINITY;
        let apply_max = |value: f64| max = value.max(max);
        if let Err(e) = self.apply_ifs(args, cell, apply_max) {
            return e;
        }
        if max.is_infinite() {
            max = 0.0;
        }
        CalcResult::Number(max)
    }
}
