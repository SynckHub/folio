//! Writes the pivot tables of a file. Excel asks them again when it opens the file, and what they
//! say now is in it too.

use std::{cmp::Ordering, collections::HashMap, fmt::Write as _};

use folio_docx::Escaped;
use ironcalc::export::File;
use ironcalc_base::types::{Workbook, Worksheet};
use sheet_core::{Book, Id};
use sheet_format::{Cells, Input, column_name};

use super::{
    Item, Part, Question, Shape, Show,
    plan::{Plan, Table, measure, pages},
    question::{BLANK, Filter, Of, Order},
    slicers::{self, Slicers, Wanted},
};

pub(super) const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
pub(super) const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const KIND: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
pub(super) const NEW: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// For the fields of one with a column for each.
const WIDE: &str = r#" compact="0" outline="0""#;

/// The parts of a day in the order in which they stand there.
const PARTS: [Part; 3] = [Part::Month, Part::Quarter, Part::Year];

#[derive(Default)]
pub struct Written {
    pub files: Vec<File>,
    /// The paths by the section that has them.
    pub tables: HashMap<Id, Vec<String>>,
    pub caches: Vec<String>,
    /// The reports that are only their values there after all.
    pub lost: Vec<Id>,
    pub slicers: Slicers,
}

/// A value of the source.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(f64),
    /// `2026-01-05`, with or without an hour.
    Day(String),
    Text(String),
    YesNo(bool),
    Blank,
    /// What stands for the days before the first one and after the last one.
    Outside(String),
}

impl Value {
    fn of(input: &Input) -> Self {
        match input {
            Input::Number(_, Some(_)) => Value::Day(input.write()),
            Input::Number(number, None) => Value::Number(*number),
            Input::Boolean(value) => Value::YesNo(*value),
            Input::Text(text) | Input::Error(text) | Input::Formula(text) if !text.is_empty() => {
                Value::Text(text.clone())
            }
            _ => Value::Blank,
        }
    }

    fn order(&self) -> u8 {
        match self {
            Value::Number(_) => 0,
            Value::Day(_) => 1,
            Value::Text(_) | Value::Outside(_) => 2,
            Value::YesNo(_) => 3,
            Value::Blank => 4,
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Value::Number(a), Value::Number(b)) => a.total_cmp(b),
            (Value::Day(a), Value::Day(b)) => a.cmp(b),
            (Value::Text(a), Value::Text(b)) => (a.to_lowercase(), a).cmp(&(b.to_lowercase(), b)),
            (Value::YesNo(a), Value::YesNo(b)) => a.cmp(b),
            (a, b) => a.order().cmp(&b.order()),
        }
    }

    fn xml(&self) -> String {
        match self {
            Value::Number(number) => format!(r#"<n v="{number}"/>"#),
            Value::Day(day) => match day.split_once(' ') {
                Some((day, hour)) if hour.len() == 5 => format!(r#"<d v="{day}T{hour}:00"/>"#),
                Some((day, hour)) => format!(r#"<d v="{day}T{hour}"/>"#),
                None => format!(r#"<d v="{day}T00:00:00"/>"#),
            },
            Value::Text(text) | Value::Outside(text) => {
                format!(r#"<s v="{}"/>"#, Escaped(text))
            }
            Value::YesNo(value) => format!(r#"<b v="{}"/>"#, u8::from(*value)),
            Value::Blank => "<m/>".into(),
        }
    }

    /// Whether the answer to the question says it so.
    fn is(&self, said: &Input) -> bool {
        match (self, said) {
            (Value::Blank, Input::Text(text)) => text == BLANK || text.is_empty(),
            (Value::Blank, said) => *said == Input::Empty,
            (Value::Number(a), Input::Number(b, _)) => a == b,
            (Value::Number(a), Input::Text(b)) => a.to_string() == *b,
            (Value::YesNo(a), Input::Boolean(b)) => a == b,
            (Value::YesNo(a), Input::Number(b, _)) => f64::from(u8::from(*a)) == *b,
            (Value::Day(a), said) => *a == said.write() || matches!(said, Input::Text(b) if a == b),
            (Value::Text(a), Input::Text(b) | Input::Error(b)) => a == b,
            _ => false,
        }
    }

    fn show(&self) -> String {
        match self {
            Value::Number(number) => number.to_string(),
            Value::Day(text) | Value::Text(text) | Value::Outside(text) => text.clone(),
            Value::YesNo(value) => Input::Boolean(*value).write(),
            Value::Blank => BLANK.into(),
        }
    }
}

/// A field with the values that it has.
struct Field {
    name: String,
    /// The column of the source, from the first one of the rows, and the part of its days.
    column: usize,
    part: Part,
    /// They are only known where something needs them.
    values: Option<Vec<Value>>,
}

impl Field {
    /// Whether a filter keeps a value.
    fn keeps(&self, filter: &Filter, at: usize, value: &Value) -> bool {
        let is = |item: &Item| match (self.part, item, value) {
            (_, _, Value::Outside(_)) => false,
            (Part::Whole, Item::Text(text), value) => match value {
                Value::Blank => text == BLANK,
                value => value.show() == *text,
            },
            (Part::Whole, Item::Number(number), Value::Number(own)) => own == number,
            (Part::Whole, Item::Number(number), Value::YesNo(own)) => {
                f64::from(u8::from(*own)) == *number
            }
            (Part::Whole, ..) => false,
            (Part::Year, item, own) => match item {
                Item::Number(number) => own.show() == number.to_string(),
                Item::Text(text) => own.show() == *text,
            },
            (_, Item::Number(number), _) => at as f64 == *number,
            _ => false,
        };
        // An empty cell is never in a list, nor out of it, unless it is called so.
        let is_empty = *value == Value::Blank && !filter.of.has_blanks;
        !is_empty && filter.items.iter().any(is) != filter.is_not
    }
}

/// Some rows of the file, which one pivot table or several read.
struct Cache {
    source: Id,
    rows: Cells,
    /// The first ones are the columns, and then the parts of their days.
    fields: Vec<Field>,
    columns: usize,
    /// The days of each column that has parts: its first and its last one.
    ends: HashMap<usize, (String, String)>,
}

impl Cache {
    fn new(book: &Book, source: Id, rows: Cells) -> Self {
        let columns = (rows.column..=rows.last_column).enumerate();
        let fields: Vec<_> = columns
            .map(|(column, at)| Field {
                name: match book.value(source, rows.row, at) {
                    Input::Text(text) => text,
                    other => other.write(),
                },
                column,
                part: Part::Whole,
                values: None,
            })
            .collect();
        Self {
            source,
            rows,
            columns: fields.len(),
            fields,
            ends: HashMap::new(),
        }
    }

    fn values(&self, book: &Book, column: usize) -> Vec<Value> {
        let rows = self.rows.row + 1..=self.rows.last_row;
        let at = self.rows.column + column as u32;
        let mut values: Vec<_> = rows
            .map(|row| Value::of(&book.value(self.source, row, at)))
            .collect();
        values.sort_by(Value::compare);
        values.dedup();
        values
    }

    /// Makes its values known, and those of a part of its days. `None` if they are no days.
    fn need(&mut self, book: &Book, column: usize, part: Part) -> Option<()> {
        if self.fields[column].values.is_none() {
            self.fields[column].values = Some(self.values(book, column));
        }
        if part == Part::Whole || self.find(column, part).is_some() {
            return Some(());
        }
        let days = self.fields[column].values.as_ref()?.iter();
        let days = days.map(|value| match value {
            Value::Day(day) => Some(day.split(' ').next()?.to_owned()),
            _ => None,
        });
        let days = days.collect::<Option<Vec<_>>>()?;
        let (first, last) = (days.first()?.clone(), days.last()?.clone());
        let year = |day: &str| day.split('-').next()?.parse::<i32>().ok();
        let inside: Vec<Value> = match part {
            Part::Month => MONTHS.iter().map(|m| Value::Text((*m).into())).collect(),
            Part::Quarter => (1..5).map(|q| Value::Text(format!("Qtr{q}"))).collect(),
            _ => (year(&first)?..=year(&last)?)
                .map(|year| Value::Text(year.to_string()))
                .collect(),
        };
        let mut values = vec![Value::Outside(format!("<{first}"))];
        values.extend(inside);
        values.push(Value::Outside(format!(">{last}")));
        self.ends.insert(column, (first, last));
        let called = match part {
            Part::Month => "Months",
            Part::Quarter => "Quarters",
            _ => "Years",
        };
        self.fields.push(Field {
            name: format!("{called} ({})", self.fields[column].name),
            column,
            part,
            values: Some(values),
        });
        Some(())
    }

    /// Those with the parts of days stand in one order.
    fn put_in_order(&mut self) {
        let place = |field: &Field| PARTS.iter().position(|part| *part == field.part);
        self.fields[self.columns..].sort_by_key(|field| (field.column, place(field)));
    }

    fn find(&self, column: usize, part: Part) -> Option<usize> {
        let mut fields = self.fields.iter();
        fields.position(|field| field.column == column && field.part == part)
    }

    fn xml(&self, source: &str, count: u32, id: usize) -> String {
        let mut fields = String::new();
        for (at, field) in self.fields.iter().enumerate() {
            let items = field.values.as_deref().unwrap_or_default();
            let all: String = items.iter().map(Value::xml).collect();
            let _ = write!(fields, r#"<cacheField name="{}""#, Escaped(&field.name));
            if field.part == Part::Whole {
                let of_days = items.iter().any(|value| matches!(value, Value::Day(_)));
                let _ = write!(fields, r#" numFmtId="{}">"#, if of_days { 14 } else { 0 });
                let _ = write!(fields, "<sharedItems{}>{all}</sharedItems>", kinds(items));
                // The largest part that it has.
                let mut parts = self.fields[self.columns..].iter();
                let last = parts.rposition(|part| part.column == at);
                if let Some(last) = last {
                    let _ = write!(fields, r#"<fieldGroup par="{}"/>"#, self.columns + last);
                }
            } else {
                let (first, last) = &self.ends[&field.column];
                let by = match field.part {
                    Part::Month => "months",
                    Part::Quarter => "quarters",
                    _ => "years",
                };
                let _ = write!(
                    fields,
                    r#" numFmtId="0" databaseField="0"><fieldGroup base="{}"><rangePr groupBy="{by}" startDate="{first}T00:00:00" endDate="{last}T00:00:00"/><groupItems count="{}">{all}</groupItems></fieldGroup>"#,
                    field.column,
                    items.len()
                );
            }
            fields += "</cacheField>";
        }
        format!(
            r#"{XML}<pivotCacheDefinition xmlns="{MAIN}" xmlns:r="{OFFICE}" saveData="0" refreshOnLoad="1" refreshedBy="Folio" createdVersion="6" refreshedVersion="6" minRefreshableVersion="3" recordCount="{count}"><cacheSource type="worksheet"><worksheetSource {source}/></cacheSource><cacheFields count="{}">{fields}</cacheFields><extLst><ext uri="{{725AE2AE-9491-48be-B2B4-4EB974FC3084}}" xmlns:x14="{NEW}"><x14:pivotCacheDefinition pivotCacheId="{id}"/></ext></extLst></pivotCacheDefinition>"#,
            self.fields.len()
        )
    }
}

/// What the values of a field are, as Excel wants to know it.
fn kinds(values: &[Value]) -> String {
    if values.is_empty() {
        return String::new();
    }
    let has = |is: fn(&Value) -> bool| values.iter().any(is);
    let has_text = has(|value| matches!(value, Value::Text(_)));
    let has_number = has(|value| matches!(value, Value::Number(_)));
    let has_day = has(|value| matches!(value, Value::Day(_)));
    let has_blank = values.contains(&Value::Blank);
    let has_yes_no = has(|value| matches!(value, Value::YesNo(_)));
    let mut xml = String::new();
    let several = [has_text, has_number, has_day, has_yes_no];
    if several.iter().filter(|there| **there).count() > 1 {
        xml += r#" containsMixedTypes="1""#;
    }
    if !has_text && !has_blank && !has_yes_no {
        xml += r#" containsSemiMixedTypes="0""#;
    }
    if has_day && !has_text && !has_number && !has_yes_no {
        xml += r#" containsNonDate="0""#;
    }
    if has_day {
        xml += r#" containsDate="1""#;
    }
    if !has_text {
        xml += r#" containsString="0""#;
    }
    if has_blank {
        xml += r#" containsBlank="1""#;
    }
    let numbers = values.iter().filter_map(|value| match value {
        Value::Number(number) => Some(*number),
        _ => None,
    });
    if has_number {
        xml += r#" containsNumber="1""#;
        if numbers.clone().all(|number| number.fract() == 0.) {
            xml += r#" containsInteger="1""#;
        }
        let least = numbers.clone().fold(f64::INFINITY, f64::min);
        let most = numbers.fold(f64::NEG_INFINITY, f64::max);
        let _ = write!(xml, r#" minValue="{least}" maxValue="{most}""#);
    }
    let _ = write!(xml, r#" count="{}""#, values.len());
    xml
}

/// How the values of a field stand in a pivot table.
struct Items {
    /// Their places among those of the field.
    all: Vec<usize>,
    is_kept: Vec<bool>,
    order: Order,
    /// The value of the pivot table that puts them in order.
    by_value: Option<usize>,
}

struct Writer<'a> {
    book: &'a Book,
    table: &'a Table,
    cache: &'a Cache,
    /// The columns of the source as the question calls them, in small letters.
    columns: &'a [String],
    items: HashMap<usize, Items>,
    /// The rows of its groups fold.
    has_groups: bool,
}

fn place(columns: &[String], name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    columns.iter().position(|column| *column == name)
}

impl Writer<'_> {
    fn field(&self, of: &Of) -> Option<usize> {
        self.cache.find(place(self.columns, &of.column)?, of.part)
    }

    /// The place of what a cell of the answer says among the items of a field.
    fn item(&self, field: usize, said: &Input) -> Option<usize> {
        let values = self.cache.fields[field].values.as_ref()?;
        let items = &self.items[&field].all;
        items.iter().position(|at| values[*at].is(said))
    }

    /// What a field is in this pivot table.
    fn known(&mut self) -> Option<()> {
        let question = &self.table.question;
        let mut wanted: Vec<(usize, Order)> = Vec::new();
        for (index, field) in question.fields.iter().enumerate() {
            let order = question.order.get(index).copied().unwrap_or_default();
            wanted.push((self.field(&field.of)?, order));
        }
        let buttons = self.table.buttons.iter().map(|filter| &filter.of);
        for of in pages(question).into_iter().chain(buttons) {
            let at = self.field(of)?;
            if wanted.iter().all(|(there, _)| *there != at) {
                wanted.push((at, Order::default()));
            }
        }
        for (at, order) in wanted {
            let field = &self.cache.fields[at];
            let values = field.values.as_ref()?;
            let mut all: Vec<_> = (0..values.len()).collect();
            if order.is_down && order.by_value.is_none() {
                all.reverse();
            }
            let filters: Vec<_> = question
                .filters
                .iter()
                .chain(&self.table.buttons)
                .filter(|filter| self.field(&filter.of) == Some(at))
                .collect();
            let is_kept = all.iter().map(|value| {
                let mut filters = filters.iter();
                filters.all(|filter| field.keeps(filter, *value, &values[*value]))
            });
            self.items.insert(
                at,
                Items {
                    is_kept: is_kept.collect(),
                    all,
                    order,
                    by_value: order.by_value,
                },
            );
        }
        Some(())
    }

    /// `<i r="1"><x v="2"/></i>`
    fn line(same: usize, items: &[usize]) -> String {
        let mut xml = match same {
            0 => "<i>".to_owned(),
            same => format!(r#"<i r="{same}">"#),
        };
        for item in items {
            match item {
                0 => xml += "<x/>",
                item => _ = write!(xml, r#"<x v="{item}"/>"#),
            }
        }
        xml + "</i>"
    }

    /// The rows and the columns as they are now.
    fn lines(&self, rows: &[usize], columns: &[usize]) -> Option<(Vec<String>, Vec<String>)> {
        let Table {
            question,
            layout,
            report,
            ..
        } = self.table;
        let section = self.book.doc().section(*report)?;
        let own = section.report()?;
        let crossed = own.crossed();
        // The values of the last field can be its columns.
        let count = question.fields.len() - usize::from(own.across.is_some());
        let records = (2..=section.size().0).filter(|row| !section.is_total(*row));
        let said = records.map(|row| {
            let cells = (1..=count as u32).map(|column| self.book.value(*report, row, column));
            cells.collect::<Vec<_>>()
        });
        let said: Vec<_> = said.collect();
        let at = |field: usize| {
            let mut fields = question.fields.iter();
            fields.position(|own| self.field(&own.of) == Some(field))
        };
        let distinct = |field: usize| -> Option<Vec<usize>> {
            let own = at(field)?;
            let mut found = Vec::new();
            let all: Vec<&Input> = match own < count {
                true => said.iter().map(|row| &row[own]).collect(),
                false => crossed.iter().collect(),
            };
            for said in all {
                let item = self.item(field, said)?;
                if !found.contains(&item) {
                    found.push(item);
                }
            }
            if self.items[&field].by_value.is_none() {
                found.sort_unstable();
            }
            Some(found)
        };
        let total = |is_there: bool| is_there.then(|| r#"<i t="grand"><x/></i>"#.to_owned());
        // The rows with what each group that ends has.
        let ends = |before: &[usize], same: usize| -> Vec<String> {
            let groups = (same..before.len().saturating_sub(1)).rev();
            let groups = groups.filter(|_| layout.has_groups);
            let of = groups.map(|at| {
                let line = Self::line(at, &before[at..=at]);
                line.replacen("<i", r#"<i t="default""#, 1)
            });
            of.collect()
        };
        let one = |item: usize| Self::line(0, &[item]);
        let mut across: Vec<String> = Vec::new();
        let mut down: Vec<String> = Vec::new();
        match columns.first() {
            Some(column) => {
                across.extend(distinct(*column)?.into_iter().map(one));
                across.extend(total(layout.side.is_some()));
            }
            None => match question.values.len() {
                1 => across.push("<i/>".into()),
                count => across.extend((0..count).map(|at| match at {
                    0 => "<i><x/></i>".into(),
                    at => format!(r#"<i i="{at}"><x v="{at}"/></i>"#),
                })),
            },
        }
        match rows {
            [row] => down.extend(distinct(*row)?.into_iter().map(one)),
            _ => {
                let mut before: Vec<usize> = Vec::new();
                for row in &said {
                    let items = rows.iter().zip(row);
                    let items = items.map(|(field, said)| self.item(*field, said));
                    let items = items.collect::<Option<Vec<_>>>()?;
                    let same = before
                        .iter()
                        .zip(&items)
                        .take_while(|(a, b)| a == b)
                        .count();
                    down.append(&mut ends(&before, same));
                    if layout.shape == Shape::Nested {
                        if same == 0 {
                            down.push(Self::line(0, &items[..1]));
                        }
                        down.push(Self::line(1, &items[1..]));
                    } else {
                        down.push(Self::line(same, &items[same..]));
                    }
                    before = items;
                }
                down.append(&mut ends(&before, 0));
            }
        }
        down.extend(total(layout.total.is_some()));
        Some((down, across))
    }

    fn xml(&self, number: usize, cache: usize, format: &dyn Fn(u32, u32) -> i32) -> Option<String> {
        let Table {
            question,
            layout,
            filled,
            names,
            ..
        } = self.table;
        let mut asked = Vec::new();
        for field in &question.fields {
            asked.push(self.field(&field.of)?);
        }
        let (rows, columns) = match layout.shape {
            Shape::Crossed { is_first: true } => (vec![asked[1]], vec![asked[0]]),
            Shape::Crossed { is_first: false } => {
                let (across, rows) = asked.split_last()?;
                (rows.to_vec(), vec![*across])
            }
            _ => (asked.clone(), Vec::new()),
        };
        let is_crossed = !columns.is_empty();
        // Several columns with names, each value on every row.
        let is_wide = layout.shape != Shape::Nested && rows.len() > 1;
        let filters = pages(question);
        let mut of_pages = Vec::new();
        for of in &filters {
            of_pages.push(self.field(of)?);
        }
        let mut of_values = Vec::new();
        for value in &question.values {
            of_values.push(match &value.column {
                Some(column) => place(self.columns, column)?,
                // It only counts the rows where the column has something.
                None => (0..self.cache.columns).find(|column| {
                    let mut rows = self.cache.rows.row + 1..=self.cache.rows.last_row;
                    let column = self.cache.rows.column + *column as u32;
                    rows.all(|row| self.book.value(self.cache.source, row, column) != Input::Empty)
                })?,
            });
        }

        let first = match &question.first {
            Some(first) => Some((self.field(&first.of)?, first)),
            None => None,
        };

        let mut fields = String::new();
        for (at, field) in self.cache.fields.iter().enumerate() {
            let Some(items) = self.items.get(&at) else {
                let is_value = of_values.contains(&at);
                let value = if is_value { r#" dataField="1""# } else { "" };
                let wide = if is_wide { WIDE } else { "" };
                let _ = write!(fields, r#"<pivotField{value}{wide} showAll="0"/>"#);
                continue;
            };
            let page = of_pages.contains(&at);
            // One that only buttons choose of stands nowhere.
            fields += match () {
                _ if page => r#"<pivotField axis="axisPage""#,
                _ if columns.contains(&at) => r#"<pivotField axis="axisCol""#,
                _ if rows.contains(&at) => r#"<pivotField axis="axisRow""#,
                _ => "<pivotField",
            };
            if of_values.contains(&at) {
                fields += r#" dataField="1""#;
            }
            let own = asked.iter().position(|own| *own == at);
            if let Some(own) = own {
                let named = &question.fields[own].name;
                let name = if is_wide && !is_crossed {
                    &names[own]
                } else {
                    named
                };
                if *name != field.name {
                    let _ = write!(fields, r#" name="{}""#, Escaped(name));
                }
            }
            if is_wide {
                fields += WIDE;
            }
            let kept = items.is_kept.iter().filter(|kept| **kept).count();
            let is_one = page && kept == 1;
            if page && !is_one {
                fields += r#" multipleItemSelectionAllowed="1""#;
            }
            fields += r#" showAll="0""#;
            if first.is_some_and(|(field, _)| field == at) {
                fields += r#" measureFilter="1""#;
            }
            if own.is_some() {
                let down = if items.order.is_down { "de" } else { "a" };
                let _ = write!(fields, r#" sortType="{down}scending""#);
            }
            let is_group = rows.iter().rev().skip(1).any(|row| *row == at);
            let has_subtotal = !is_wide || layout.has_groups && is_group;
            if !has_subtotal {
                fields += r#" defaultSubtotal="0""#;
            }
            let count = items.all.len() + usize::from(has_subtotal);
            let _ = write!(fields, r#"><items count="{count}">"#);
            for (value, is_kept) in items.all.iter().zip(&items.is_kept) {
                let hidden = if *is_kept || is_one { "" } else { r#" h="1""# };
                let _ = write!(fields, r#"<item{hidden} x="{value}"/>"#);
            }
            if has_subtotal {
                fields += r#"<item t="default"/>"#;
            }
            fields += "</items>";
            if let Some(value) = items.by_value {
                let _ = write!(
                    fields,
                    r#"<autoSortScope><pivotArea dataOnly="0" outline="0" fieldPosition="0"><references count="1"><reference field="4294967294" count="1" selected="0"><x v="{value}"/></reference></references></pivotArea></autoSortScope>"#
                );
            }
            if is_wide && own.is_some() {
                let _ = write!(
                    fields,
                    r#"<extLst><ext uri="{{2946ED86-A175-432a-8AC1-64E0C546D7DE}}" xmlns:x14="{NEW}"><x14:pivotField fillDownLabels="1"/></ext></extLst>"#
                );
            }
            fields += "</pivotField>";
        }

        let (down, across) = self.lines(&rows, &columns)?;
        let list = |name: &str, fields: &[usize]| {
            let all: String = fields
                .iter()
                .map(|x| format!(r#"<field x="{x}"/>"#))
                .collect();
            format!(r#"<{name} count="{}">{all}</{name}>"#, fields.len())
        };
        let mut body = list("rowFields", &rows);
        let _ = write!(
            body,
            r#"<rowItems count="{}">{}</rowItems>"#,
            down.len(),
            down.concat()
        );
        if is_crossed {
            body += &list("colFields", &columns);
        } else if question.values.len() > 1 {
            body += r#"<colFields count="1"><field x="-2"/></colFields>"#;
        }
        let _ = write!(
            body,
            r#"<colItems count="{}">{}</colItems>"#,
            across.len(),
            across.concat()
        );
        if !of_pages.is_empty() {
            let _ = write!(body, r#"<pageFields count="{}">"#, of_pages.len());
            for at in &of_pages {
                let items = &self.items[at];
                let mut kept = (0..).zip(&items.is_kept).filter(|(_, kept)| **kept);
                let one = kept.next().map_or(0, |(item, _)| item);
                let item = match kept.next() {
                    None => format!(r#" item="{one}""#),
                    Some(_) => String::new(),
                };
                let _ = write!(body, r#"<pageField fld="{at}"{item} hier="-1"/>"#);
            }
            body += "</pageFields>";
        }
        let _ = write!(body, r#"<dataFields count="{}">"#, question.values.len());
        let labels = if is_wide { rows.len() } else { 1 };
        for (index, value) in question.values.iter().enumerate() {
            let mut name = match is_crossed {
                true => names[0].clone(),
                false => names[labels + index].clone(),
            };
            // It cannot be called as a column of the source.
            let is_there = |field: &Field| field.name.to_lowercase() == name.to_lowercase();
            if self.cache.fields.iter().any(is_there) {
                name.push(' ');
            }
            let _ = write!(
                body,
                r#"<dataField name="{}" fld="{}""#,
                Escaped(&name),
                of_values[index]
            );
            if value.sum.subtotal() != "sum" {
                let _ = write!(body, r#" subtotal="{}""#, value.sum.subtotal());
            }
            let base = match value.show {
                Show::Running => {
                    body += r#" showDataAs="runTotal""#;
                    asked.last().copied()
                }
                Show::Share => {
                    body += r#" showDataAs="percentOfTotal""#;
                    None
                }
                Show::Plain => None,
            };
            let _ = write!(body, r#" baseField="{}" baseItem="0""#, base.unwrap_or(0));
            let column = filled.column + (labels + if is_crossed { 0 } else { index }) as u32;
            let format = format(filled.row, column);
            if format != 0 {
                let _ = write!(body, r#" numFmtId="{format}""#);
            }
            body += "/>";
        }
        body += "</dataFields>";

        let heads = self.table.heads();
        let top = filled.row - heads;
        let cell = |row: u32, column: u32| format!("{}{row}", column_name(column));
        let place = format!(
            "{}:{}",
            cell(top, filled.column),
            cell(filled.last_row, filled.last_column)
        );
        let first_head = if question.values.len() > 1 { 0 } else { 1 };
        let pages = match (of_pages.len(), self.table.is_across) {
            (0, _) => String::new(),
            (count, true) => format!(r#" rowPageCount="1" colPageCount="{count}""#),
            (count, false) => format!(r#" rowPageCount="{count}" colPageCount="1""#),
        };
        let mut options = String::new();
        if self.table.is_across {
            options += r#" pageOverThenDown="1""#;
        }
        if layout.total.is_none() {
            options += r#" rowGrandTotals="0""#;
        }
        if is_crossed && layout.side.is_none() {
            options += r#" colGrandTotals="0""#;
        }
        // The rows fold by themselves, so it does not get signs of its own to do it.
        if self.has_groups {
            options += r#" showDrill="0""#;
        }
        let total = layout.total.as_ref();
        if let Some(total) = total
            .or(layout.side.as_ref())
            .filter(|total| *total != "Grand Total")
        {
            let _ = write!(options, r#" grandTotalCaption="{}""#, Escaped(total));
        }
        let head = if is_crossed { &layout.head } else { &names[0] };
        if !is_wide && head != "Row Labels" {
            let _ = write!(options, r#" rowHeaderCaption="{}""#, Escaped(head));
        }
        if is_crossed && !is_wide && self.table.on == self.table.report {
            let across = question.fields.last().expect("one is across");
            let _ = write!(options, r#" colHeaderCaption="{}""#, Escaped(&across.name));
        }
        options += match is_wide {
            true => r#" compact="0" compactData="0""#,
            false => r#" outline="1" outlineData="1""#,
        };
        let by_value = first.zip(measure(question)).map(|((field, first), value)| {
            let top = if first.is_least { r#" top="0""# } else { "" };
            let count = first.count;
            format!(
                r#"<filters count="1"><filter fld="{field}" type="count" evalOrder="-1" id="1" iMeasureFld="{value}"><autoFilter ref="A1"><filterColumn colId="0"><top10{top} val="{count}" filterVal="{count}"/></filterColumn></autoFilter></filter></filters>"#
            )
        });
        let by_value = by_value.unwrap_or_default();
        // Excel would put a row above the names of several values, and move all of them down.
        let own_row = match is_wide {
            true => format!(
                r#"<extLst><ext uri="{{962EF5D1-5CA2-4c93-8EF4-DBF5C05439D2}}" xmlns:x14="{NEW}"><x14:pivotTableDefinition hideValuesRow="1"/></ext></extLst>"#
            ),
            false => String::new(),
        };
        Some(format!(
            r#"{XML}<pivotTableDefinition xmlns="{MAIN}" name="{}" cacheId="{cache}" applyNumberFormats="0" applyBorderFormats="0" applyFontFormats="0" applyPatternFormats="0" applyAlignmentFormats="0" applyWidthHeightFormats="1" dataCaption="Values" updatedVersion="6" minRefreshableVersion="3" itemPrintTitles="1" createdVersion="6" indent="0" multipleFieldFilters="0"{options}><location ref="{place}" firstHeaderRow="{first_head}" firstDataRow="{heads}" firstDataCol="{labels}"{pages}/><pivotFields count="{}">{fields}</pivotFields>{body}<pivotTableStyleInfo name="PivotStyleLight16" showRowHeaders="1" showColHeaders="1" showRowStripes="0" showColStripes="0" showLastColumn="1"/>{by_value}{own_row}</pivotTableDefinition>"#,
            Escaped(&self.name(number)),
            self.cache.fields.len(),
        ))
    }

    /// The name of its report, so that it is called so when the file comes back.
    fn name(&self, number: usize) -> String {
        let report = self.book.doc().section(self.table.report);
        match report.filter(|report| report.id != self.table.on) {
            Some(report) => report.name.clone(),
            None => format!("PivotTable{number}"),
        }
    }
}

/// What a filter shows beside its name.
pub fn shown(question: &Question) -> Vec<(String, String)> {
    let shown = pages(question).into_iter().map(|of| {
        let filter = question.filters.iter().find(|filter| filter.of == *of);
        let one = filter.filter(|filter| !filter.is_not && filter.items.len() == 1);
        let one = one.map(|filter| match (&filter.items[0], of.part) {
            (Item::Number(at), Part::Month) => MONTHS[(*at as usize).clamp(1, 12) - 1].into(),
            (Item::Number(at), Part::Quarter) => format!("Qtr{at}"),
            (Item::Number(number), _) => number.to_string(),
            (Item::Text(text), _) => text.clone(),
        });
        let name = match of.part {
            Part::Whole => of.column.clone(),
            Part::Year => format!("Years ({})", of.column),
            Part::Quarter => format!("Quarters ({})", of.column),
            Part::Month | Part::MonthOfYear => format!("Months ({})", of.column),
        };
        (name, one.unwrap_or_else(|| "(Multiple Items)".into()))
    });
    shown.collect()
}

pub fn write<'a>(
    book: &Book,
    plan: &Plan,
    workbook: &Workbook,
    sheet: &dyn Fn(Id) -> &'a Worksheet,
) -> Written {
    let mut written = Written::default();
    let mut caches: Vec<Cache> = Vec::new();
    // First what all of them need to know of their rows.
    let mut known = Vec::new();
    for table in &plan.tables {
        let is_same = |cache: &Cache| (cache.source, cache.rows) == (table.source, table.rows);
        let at = caches.iter().position(is_same).unwrap_or_else(|| {
            caches.push(Cache::new(book, table.source, table.rows));
            caches.len() - 1
        });
        let from = book.doc().named(&table.question.from);
        let columns = from.map(|from| super::plan::columns(book, from, table.rows));
        let columns = columns.unwrap_or_default();
        let fields = table.question.fields.iter().map(|field| &field.of);
        let filters = table.question.filters.iter().map(|filter| &filter.of);
        let buttons = table.buttons.iter().map(|filter| &filter.of);
        for of in fields.chain(filters).chain(buttons) {
            if let Some(column) = place(&columns, &of.column) {
                let _ = caches[at].need(book, column, of.part);
            }
        }
        known.push((at, columns));
    }
    let mut paths = Vec::new();
    for (index, cache) in caches.iter_mut().enumerate() {
        cache.put_in_order();
        let worksheet = sheet(cache.source);
        let mut tables = workbook.tables.values();
        let source = match tables.find(|table| table.sheet_name == worksheet.name) {
            Some(table) => format!(r#"name="{}""#, Escaped(&table.display_name)),
            None => format!(
                r#"ref="{}" sheet="{}""#,
                cache.rows,
                Escaped(&worksheet.name)
            ),
        };
        let path = format!("xl/pivotCache/pivotCacheDefinition{}.xml", index + 1);
        let count = cache.rows.last_row - cache.rows.row;
        written.files.push(File {
            path: path.clone(),
            content_type: Some(format!("{KIND}.pivotCacheDefinition+xml")),
            bytes: cache.xml(&source, count, index + 1).into_bytes(),
        });
        paths.push(path);
    }
    let mut number = 0;
    let mut wanted = Vec::new();
    for (table, (at, columns)) in plan.tables.iter().zip(&known) {
        let mut writer = Writer {
            book,
            table,
            cache: &caches[*at],
            columns,
            items: HashMap::new(),
            has_groups: !plan.group_lines(book, table.on).is_empty(),
        };
        let format = |row: u32, column: u32| {
            let cell = sheet(table.on).sheet_data.cell(row as i32, column as i32);
            let style = cell.map_or(0, |cell| cell.get_style());
            let style = workbook.styles.cell_xfs.get(style as usize);
            style.map_or(0, |style| style.num_fmt_id)
        };
        let xml = writer
            .known()
            .and_then(|()| writer.xml(number + 1, at + 1, &format));
        let Some(xml) = xml else {
            written.lost.push(table.report);
            continue;
        };
        number += 1;
        let path = format!("xl/pivotTables/pivotTable{number}.xml");
        written.files.push(File {
            path: format!("xl/pivotTables/_rels/pivotTable{number}.xml.rels"),
            content_type: None,
            bytes: format!(
                r#"{XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{OFFICE}/pivotCacheDefinition" Target="/{}"/></Relationships>"#,
                paths[*at]
            )
            .into_bytes(),
        });
        written.files.push(File {
            path: path.clone(),
            content_type: Some(format!("{KIND}.pivotTable+xml")),
            bytes: xml.into_bytes(),
        });
        written.tables.entry(table.on).or_default().push(path);
        for filter in &table.buttons {
            let field = writer.field(&filter.of).expect("it was found before");
            let items = &writer.items[&field];
            wanted.push(Wanted {
                report: table.report,
                on: table.on,
                of: filter.of.clone(),
                table: (sheet(table.on).sheet_id, writer.name(number)),
                cache: at + 1,
                source: caches[*at].fields[field].name.clone(),
                items: items
                    .all
                    .iter()
                    .copied()
                    .zip(items.is_kept.iter().copied())
                    .collect(),
            });
        }
    }
    written.caches = paths;
    written.slicers = slicers::write(book, &wanted);
    written
}
