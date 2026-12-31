//! Pivot tables. Here each is a report with its question, and the cells where it stood read that
//! report with one formula, so that it grows, and what reads those cells goes on.

mod place;
mod plan;
mod read;
mod slicers;
mod write;

use sheet_core::quote;
use sheet_format::{Cells, column_name};

pub use place::{Known, Placed, Reports, charts};
pub use plan::{Plan, plan};
pub use read::{Pivot, read};
pub use sheet_core::pivot::{self as question, Item, Part, Question, Show, Sum};
pub use slicers::{Beside, Slicer};
pub use write::{shown, write};

/// How the cells of a pivot table show what its report says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// As the report.
    Flat,
    /// Each value of the first column on a row of its own, with those of the second below it.
    Nested,
    /// The values of a column stand along the top. They are those of the first one of the
    /// question if `is_first`, or else of the second.
    Crossed { is_first: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub shape: Shape,
    /// The word of the last row with what everything adds up to, if there is one.
    pub total: Option<String>,
    /// That of the last column.
    pub side: Option<String>,
    /// Whether each value of the first fields has a row with what it adds up to below it.
    pub has_groups: bool,
    /// What stands above the first column.
    pub head: String,
}

fn text(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn column_of(section: &str, name: &str) -> String {
    format!("{}[{}]", quote(section), name.replace('\'', "''"))
}

/// The rows of the source that count, as a formula that gives yes or no for each.
fn kept(question: &Question) -> Option<String> {
    let filters = question.filters.iter().map(|filter| {
        let items = filter.items.iter().map(|item| match item {
            Item::Text(text) if text == question::BLANK => None,
            Item::Text(own) => Some(vec![text(own)]),
            // No function gives a quarter.
            Item::Number(quarter) if filter.of.part == Part::Quarter => {
                let months = (0..3).map(|month| (quarter * 3. - f64::from(month)).to_string());
                Some(months.collect())
            }
            Item::Number(number) => Some(vec![number.to_string()]),
        });
        let items = items.collect::<Option<Vec<_>>>()?.concat().join(",");
        let from = column_of(&question.from, &filter.of.column);
        let of = match filter.of.part {
            Part::Whole => from,
            Part::Year => format!("YEAR({from})"),
            Part::Quarter | Part::Month => format!("MONTH({from})"),
            Part::MonthOfYear => return None,
        };
        let is_there = if filter.is_not { "ISNA" } else { "ISNUMBER" };
        Some(format!("{is_there}(MATCH({of},{{{items}}},0))"))
    });
    Some(filters.collect::<Option<Vec<_>>>()?.join("*"))
}

/// The one formula with the rows of a pivot table, below its names. A crossed one has its second
/// row of names too, as those grow with it.
pub fn formula(question: &Question, layout: &Layout, report: &str) -> Option<String> {
    let of = |name: &str| column_of(report, name);
    let total = |value: &question::Value| {
        if value.show == Show::Running {
            return Some("\"\"".into());
        }
        if value.sum != Sum::Average {
            return Some(format!("{}({})", value.sum.function(), of(&value.name)));
        }
        // What it is cannot be known from those of the parts.
        let from = column_of(&question.from, value.column.as_ref()?);
        Some(match question.filters.is_empty() {
            true => format!("AVERAGE({from})"),
            false => format!("AVERAGE(FILTER({from},{}))", kept(question)?),
        })
    };
    let totals = || -> Option<Option<String>> {
        let Some(word) = &layout.total else {
            return Some(None);
        };
        let columns = match layout.shape {
            Shape::Flat => question.fields.len(),
            _ => 1,
        };
        let mut row = vec![text(word)];
        row.extend((1..columns).map(|_| "\"\"".into()));
        for value in &question.values {
            row.push(total(value)?);
        }
        Some(Some(format!("HSTACK({})", row.join(","))))
    };
    let stacked = |rows: String| {
        Some(match totals()? {
            Some(totals) => format!("VSTACK({rows},{totals})"),
            None => rows,
        })
    };
    match layout.shape {
        Shape::Flat => stacked(format!("{}[]", quote(report))),
        Shape::Nested => {
            let [first, second] = &question.fields[..] else {
                return None;
            };
            let first = of(&first.name);
            let mut group = vec!["this".to_owned()];
            for value in &question.values {
                (value.sum != Sum::Average).then_some(())?;
                let function = value.sum.function();
                let own = of(&value.name);
                group.push(match value.show {
                    Show::Running => "\"\"".into(),
                    _ => format!("{function}(FILTER({own},{first}=this))"),
                });
            }
            let last = &question.values.last()?.name;
            let rows = format!("{}[[{}]:[{last}]]", quote(report), second.name);
            stacked(format!(
                "DROP(REDUCE(\"\",UNIQUE({first}),LAMBDA(rows,this,VSTACK(rows,HSTACK({}),FILTER({rows},{first}=this)))),1)",
                group.join(",")
            ))
        }
        Shape::Crossed { is_first } => {
            let ([a, b], [value]) = (&question.fields[..], &question.values[..]) else {
                return None;
            };
            (value.sum != Sum::Average && value.show != Show::Running).then_some(())?;
            let function = value.sum.function();
            let (rows, columns) = if is_first { (b, a) } else { (a, b) };
            // Those of the first one are in order already, and the others start anew in each.
            let unique = |field: &question::Field| {
                let unique = format!("UNIQUE({})", of(&field.name));
                match field.name == a.name {
                    true => unique,
                    false => format!("SORT({unique})"),
                }
            };
            let along = format!("{},rows,{},columns", of(&rows.name), of(&columns.name));
            let mut heads = vec![text(&layout.head), "columns".into()];
            let mut lines = vec!["rows".to_owned(), "values".into()];
            if let Some(word) = &layout.side {
                heads.push(text(word));
                lines.push(format!("BYROW(values,LAMBDA(row,{function}(row)))"));
            }
            let mut all = vec![
                format!("HSTACK({})", heads.join(",")),
                format!("HSTACK({})", lines.join(",")),
            ];
            if let Some(word) = &layout.total {
                let mut last = vec![
                    text(word),
                    format!("BYCOL(values,LAMBDA(column,{function}(column)))"),
                ];
                last.extend(layout.side.is_some().then(|| format!("{function}(values)")));
                all.push(format!("HSTACK({})", last.join(",")));
            }
            Some(format!(
                "LET(rows,{},columns,TRANSPOSE({}),values,IF(COUNTIFS({along})=0,\"\",SUMIFS({},{along})),VSTACK({}))",
                unique(rows),
                unique(columns),
                of(&value.name),
                all.join(",")
            ))
        }
    }
}

/// Which rows of a pivot table stand out, as rules for its columns: the one with what everything
/// adds up to, and those with a value of the first field alone. Excel does it by itself.
pub fn rows(
    question: &Question,
    layout: &Layout,
    report: &str,
    column: u32,
) -> [Option<String>; 2] {
    let cell = format!("${}1", column_name(column));
    let total = layout.total.as_ref();
    let total = total.map(|word| format!("{cell}={}", text(word)));
    let group = (layout.shape == Shape::Nested).then(|| {
        let first = column_of(report, &question.fields[0].name);
        format!("ISNUMBER(MATCH({cell},{first},0))")
    });
    [total, group]
}

/// The cells below the names, which the formula fills.
pub fn filled(shape: Shape, location: Cells, first_row: u32) -> Cells {
    let above = first_row - u32::from(matches!(shape, Shape::Crossed { .. }));
    Cells {
        row: location.row + above,
        ..location
    }
}
