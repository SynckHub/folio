use crate::{
    calc_result::CalcResult,
    cell::CellValue,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    model::Model,
};

const LEVELS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SparklineKind {
    Line,
    Column,
    WinLoss,
}

/// The chart in a cell, for who draws it finer than its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Sparkline {
    pub kind: SparklineKind,
    /// An empty cell, or one without a number, has none.
    pub values: Vec<Option<f64>>,
    /// The cells that they are from: the sheet, and `(row, column, last row,
    /// last column)`.
    pub source: Option<(u32, [i32; 4])>,
    pub text: String,
}

impl Sparkline {
    /// The values at its lower and its upper edge.
    pub fn ends(&self) -> (f64, f64) {
        let numbers = self.values.iter().flatten().copied();
        let lowest = numbers.clone().fold(f64::INFINITY, f64::min);
        let highest = numbers.fold(f64::NEG_INFINITY, f64::max);
        match self.kind {
            SparklineKind::Line => (lowest, highest),
            _ => (lowest.min(0.0), highest.max(0.0)),
        }
    }
}

impl<'a> Model<'a> {
    /// The chart that a cell shows, if all its formula gives is one.
    pub fn sparkline(&self, sheet: u32, row: i32, column: i32) -> Option<&Sparkline> {
        let chart = self.sparklines.get(&(sheet, row, column))?;
        let text = self.get_cell_value_by_index(sheet, row, column).ok()?;
        (text == CellValue::String(chart.text.clone())).then_some(chart)
    }

    /// The cells with a chart, in order.
    pub fn sparklines(&self) -> Vec<(u32, i32, i32)> {
        let mut cells: Vec<_> = self.sparklines.keys().copied().collect();
        cells.sort_unstable();
        cells
    }

    /// SPARKLINE(numbers, [kind]): a small chart of numbers as a text, a sign for
    /// each. The kind is "line", "column", or "winloss", which only tells what is
    /// over zero from what is under it. Who shows the cell can draw a finer one.
    pub(crate) fn fn_sparkline(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() || args.len() > 2 {
            return CalcResult::new_args_number_error(cell);
        }
        let kind = match args.get(1) {
            None => SparklineKind::Line,
            Some(kind) => match self.get_string(kind, cell) {
                Ok(kind) => match kind.to_lowercase().as_str() {
                    "line" => SparklineKind::Line,
                    "column" => SparklineKind::Column,
                    "winloss" => SparklineKind::WinLoss,
                    _ => {
                        let message = "The kind is line, column or winloss".to_string();
                        return CalcResult::new_error(Error::VALUE, cell, message);
                    }
                },
                Err(error) => return error,
            },
        };
        let mut values = Vec::new();
        let mut source = None;
        match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::Range { left, right } if left.sheet == right.sheet => {
                let sheet = left.sheet;
                source = Some((sheet, [left.row, left.column, right.row, right.column]));
                for row in left.row..=right.row {
                    for column in left.column..=right.column {
                        let place = CellReferenceIndex { sheet, row, column };
                        match self.evaluate_cell(place) {
                            CalcResult::Number(value) => values.push(Some(value)),
                            error @ CalcResult::Error { .. } => return error,
                            _ => values.push(None),
                        }
                    }
                }
            }
            CalcResult::Array(rows) => {
                for value in rows.into_iter().flatten() {
                    match value {
                        ArrayNode::Number(value) => values.push(Some(value)),
                        ArrayNode::Error(error) => {
                            return CalcResult::new_error(error, cell, String::new());
                        }
                        _ => values.push(None),
                    }
                }
            }
            CalcResult::Number(value) => values.push(Some(value)),
            error @ CalcResult::Error { .. } => return error,
            _ => {}
        }
        // Whole rows and columns end with empty cells.
        while values.last() == Some(&None) {
            values.pop();
        }
        let mut chart = Sparkline {
            kind,
            values,
            source,
            text: String::new(),
        };
        let (lowest, highest) = chart.ends();
        let sign = |value: &Option<f64>| match value {
            None => " ",
            Some(value) if kind == SparklineKind::WinLoss => match value {
                value if *value > 0.0 => "▀",
                value if *value < 0.0 => "▄",
                _ => " ",
            },
            Some(_) if highest <= lowest => LEVELS[3],
            Some(value) => LEVELS[((value - lowest) / (highest - lowest) * 7.0).round() as usize],
        };
        chart.text = chart.values.iter().map(sign).collect();
        let text = chart.text.clone();
        self.sparklines
            .insert((cell.sheet, cell.row, cell.column), chart);
        CalcResult::String(text)
    }
}
