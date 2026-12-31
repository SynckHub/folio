//! Reads the pivot tables of a file.

use std::collections::HashMap;

use office_chart::Theme;
use roxmltree::{Document, Node};
use sheet_format::{Area, Cells};

use super::{
    Shape,
    question::{BLANK, Field, Filter, First, Item, Of, Order, Part, Question, Show, Sum, Value},
    slicers::Slicer,
};
use crate::files::{Files, attribute, child, children, number, sheets};

pub struct Pivot {
    /// The name of its sheet there, in small letters.
    pub sheet: String,
    pub location: Cells,
    /// How many rows of names are above its values.
    pub first_row: u32,
    pub name: String,
    pub has_total: bool,
    pub has_side: bool,
    /// The sheet in small letters and the cells that it reads, or the name of a table.
    pub source: Option<Source>,
    /// The colours of its names and totals, and of the line beside them, in the look that Excel
    /// gives by itself.
    pub colors: Option<[String; 2]>,
    /// `None` for one that asks more than a report can.
    pub ask: Option<Ask>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Cells(String, Area),
    Name(String),
}

/// What it asks. The question has no name of its source yet.
pub struct Ask {
    pub question: Question,
    pub shape: Shape,
    /// Whether each value of the first fields has a row with what it adds up to.
    pub has_groups: bool,
    /// How many rows above it say what it leaves out.
    pub pages: u32,
    /// The format of each value, by its number there.
    pub formats: Vec<Option<i32>>,
}

fn is(node: Node, name: &str) -> Option<bool> {
    Some(matches!(node.attribute(name)?, "1" | "true"))
}

/// A field of the source.
struct Known {
    name: String,
    items: Vec<Item>,
    /// The field with its days, and how they are counted.
    group: Option<(usize, Part)>,
    is_calculated: bool,
}

struct Cache {
    source: Option<Source>,
    fields: Vec<Known>,
}

fn items(of: Node) -> Vec<Item> {
    let items = of.children().filter(Node::is_element).map(|item| {
        let value = item.attribute("v").unwrap_or_default();
        match item.tag_name().name() {
            "n" => value.parse().map_or(Item::Text(value.into()), Item::Number),
            "b" => Item::Number(f64::from(u8::from(value == "1"))),
            // The day, if it has no hour.
            "d" => Item::Text(value.trim_end_matches("T00:00:00").replace('T', " ")),
            "m" => Item::Text(BLANK.into()),
            _ => Item::Text(value.into()),
        }
    });
    items.collect()
}

fn cache(xml: &str) -> Option<Cache> {
    let document = Document::parse(xml).ok()?;
    let root = document.root_element();
    let source = child(root, "cacheSource").and_then(|source| child(source, "worksheetSource"));
    // Those of another file have a relationship.
    let source = source.filter(|source| attribute(*source, "id").is_none());
    let source = source.and_then(|source| {
        let sheet = source.attribute("sheet").map(str::to_lowercase);
        Some(match source.attribute("ref") {
            Some(cells) => Source::Cells(sheet?, Area::parse(cells)?),
            None => Source::Name(source.attribute("name")?.into()),
        })
    });
    let fields = children(child(root, "cacheFields")?, "cacheField").map(|field| {
        let group = child(field, "fieldGroup");
        let part = group.and_then(|group| {
            let part = match child(group, "rangePr")?.attribute("groupBy")? {
                "years" => Part::Year,
                "quarters" => Part::Quarter,
                "months" => Part::Month,
                _ => return None,
            };
            Some((number(group, "base")?, part))
        });
        let is_group = group.is_some_and(|group| child(group, "groupItems").is_some());
        let own = group.and_then(|group| child(group, "groupItems"));
        let own = own.or_else(|| child(field, "sharedItems"));
        Known {
            name: field.attribute("name").unwrap_or_default().trim().into(),
            items: own.map(items).unwrap_or_default(),
            group: part,
            is_calculated: field.attribute("formula").is_some() || is_group && part.is_none(),
        }
    });
    Some(Cache {
        source,
        fields: fields.collect(),
    })
}

impl Cache {
    fn of(&self, at: usize) -> Option<Of> {
        let known = self.fields.get(at)?;
        (!known.is_calculated).then_some(())?;
        let (column, part) = match known.group {
            Some((base, part)) => (&self.fields.get(base)?.name, part),
            None => (&known.name, Part::Whole),
        };
        let blank = Item::Text(BLANK.into());
        Some(Of {
            column: column.clone(),
            part,
            has_blanks: part == Part::Whole && known.items.contains(&blank),
        })
    }
}

/// All of the file, also those that ask more than we can, and the buttons that filter them.
pub fn read(bytes: &[u8]) -> (Vec<Pivot>, Vec<Slicer>) {
    let Some(mut files) = Files::new(bytes) else {
        return Default::default();
    };
    let Some(book) = sheets(&mut files) else {
        return Default::default();
    };
    let theme = book.theme.as_ref().and_then(|path| files.text(path));
    let theme = theme.as_deref().map(Theme::read).unwrap_or_default();
    let mut caches: HashMap<String, Option<Cache>> = HashMap::new();
    let mut pivots = Vec::new();
    // The rows that each of them reads.
    let mut read = Vec::new();
    for (sheet, path) in &book.sheets {
        let relations = files.relations(path).into_values();
        let mut paths: Vec<_> = relations
            .filter(|relation| relation.kind == "pivotTable")
            .map(|relation| relation.path)
            .collect();
        paths.sort_by_key(|path| (path.len(), path.clone()));
        for path in paths {
            let mut own = files.relations(&path).into_values();
            let own = own.find(|relation| relation.kind == "pivotCacheDefinition");
            let Some(cache_path) = own.map(|own| own.path) else {
                continue;
            };
            let known = caches
                .entry(cache_path.clone())
                .or_insert_with(|| cache(&files.text(&cache_path)?));
            let xml = files.text(&path);
            if let Some(pivot) = xml.and_then(|xml| pivot(&xml, known.as_ref(), sheet, &theme)) {
                pivots.push(pivot);
                read.push(cache_path);
            }
        }
    }
    let field = |pivot: usize, name: &str| {
        let cache = caches.get(&read[pivot])?.as_ref()?;
        let at = cache.fields.iter().position(|field| field.name == name)?;
        cache.of(at)
    };
    let slicers = super::slicers::read(&mut files, &book, &pivots, &field);
    (pivots, slicers)
}

fn pivot(xml: &str, cache: Option<&Cache>, sheet: &str, theme: &Theme) -> Option<Pivot> {
    let document = Document::parse(xml).ok()?;
    let root = document.root_element();
    let location = child(root, "location")?;
    let first_row = number(location, "firstDataRow")?;
    let style = child(root, "pivotTableStyleInfo").and_then(|style| style.attribute("name"));
    let colors = [0.8, 0.4].map(|white| {
        let color = theme.accent(0).map(|part| {
            let part = f64::from(part);
            (part + (255. - part) * white).round() as u8
        });
        format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
    });
    Some(Pivot {
        sheet: sheet.into(),
        location: Cells::parse(location.attribute("ref")?)?,
        first_row,
        name: root.attribute("name").unwrap_or_default().into(),
        // That of the rows is the row at the end, not the one at the end of each row.
        has_total: is(root, "rowGrandTotals").unwrap_or(true),
        has_side: is(root, "colGrandTotals").unwrap_or(true),
        source: cache.and_then(|cache| cache.source.clone()),
        colors: (style == Some("PivotStyleLight16")).then_some(colors),
        ask: cache.and_then(|cache| ask(root, cache, first_row)),
    })
}

fn ask(root: Node, cache: &Cache, first_row: u32) -> Option<Ask> {
    let fields: Vec<_> = children(child(root, "pivotFields")?, "pivotField").collect();
    let of = |at: usize| cache.of(at);
    let on = |name: &'static str| -> Vec<i64> {
        let all = child(root, name).into_iter();
        let all = all.flat_map(|all| children(all, "field"));
        all.filter_map(|field| number(field, "x")).collect()
    };
    let (rows, mut columns) = (on("rowFields"), on("colFields"));
    let mut values = Vec::new();
    let mut formats = Vec::new();
    // The fields that the running totals go along.
    let mut along = Vec::new();
    for value in children(child(root, "dataFields")?, "dataField") {
        let show = match value.attribute("showDataAs") {
            None | Some("normal") => Show::Plain,
            Some("percentOfTotal") => Show::Share,
            Some("percentOfCol") if columns.iter().all(|field| *field == -2) => Show::Share,
            Some("runTotal") => {
                along.push(number(value, "baseField")?);
                Show::Running
            }
            _ => return None,
        };
        let subtotal = value.attribute("subtotal").unwrap_or("sum");
        let of = of(number(value, "fld")?)?;
        let sum = Sum::of_subtotal(subtotal)?;
        let is_sum = matches!(sum, Sum::Sum | Sum::Count);
        (of.part == Part::Whole && (is_sum || show == Show::Plain)).then_some(())?;
        values.push(Value {
            column: Some(of.column),
            sum,
            show,
            name: value.attribute("name")?.trim().into(),
        });
        formats.push(number(value, "numFmtId").filter(|format| *format != 0));
    }
    // Where the values stand if they are several.
    columns.retain(|field| *field != -2);
    let has_nested_rows = |first: usize| {
        let field = fields.get(first);
        let is_on = |name| field.is_none_or(|field| is(*field, name).unwrap_or(true));
        is_on("compact") && is_on("outline") && is_on("subtotalTop") && is_on("defaultSubtotal")
    };
    let of_rows = rows
        .iter()
        .map(|field| usize::try_from(*field).ok())
        .collect::<Option<Vec<_>>>()?;
    let of_columns = columns
        .iter()
        .map(|field| usize::try_from(*field).ok())
        .collect::<Option<Vec<_>>>()?;
    // Each field in a column of its own.
    let is_wide = {
        let place = child(root, "location");
        let labels = place.and_then(|place| number::<usize>(place, "firstDataCol"));
        rows.len() > 1 && labels == Some(rows.len())
    };
    let adds_up = |at: &usize| {
        let field = fields.get(*at);
        field.is_none_or(|field| is(*field, "defaultSubtotal").unwrap_or(true))
    };
    let has_groups = is_wide && of_rows[..rows.len() - 1].iter().all(adds_up);
    let is_whole = |at: usize| of(at).is_some_and(|of| of.part == Part::Whole);
    let (shape, asked) = match (&of_rows[..], &of_columns[..]) {
        ([_], []) if first_row == 1 => (Shape::Flat, of_rows.clone()),
        ([first, _], []) if first_row == 1 && has_nested_rows(*first) => {
            (Shape::Nested, of_rows.clone())
        }
        ([_, _, ..], []) if first_row == 1 => (Shape::Flat, of_rows.clone()),
        ([row], [column]) if first_row == 2 && values.len() == 1 => {
            // The first one of the question can have any order, and the other is put in order by
            // the formula.
            let is_first = !is_whole(*column);
            (!is_first || is_whole(*row)).then_some(())?;
            let asked = match is_first {
                true => vec![*column, *row],
                false => vec![*row, *column],
            };
            (Shape::Crossed { is_first }, asked)
        }
        ([_, _, ..], [column]) if first_row == 2 && values.len() == 1 && is_wide => {
            let asked = of_rows.iter().chain([column]).copied().collect();
            (Shape::Crossed { is_first: false }, asked)
        }
        _ => return None,
    };
    let last = asked.last().copied();
    along
        .iter()
        .all(|field| Some(*field) == last)
        .then_some(())?;
    // Only those with the most of a value, among all of them.
    let is_whole_line = |field: usize| of_rows.first() == Some(&field) || of_columns == [field];
    let first = match child(root, "filters") {
        Some(filters) => {
            let mut filters = children(filters, "filter");
            let filter = filters.next().filter(|_| filters.next().is_none())?;
            (filter.attribute("type") == Some("count")).then_some(())?;
            let most = filter
                .descendants()
                .find(|node| node.tag_name().name() == "top10")?;
            (is(most, "percent") != Some(true)).then_some(())?;
            let field = number(filter, "fld").filter(|field| is_whole_line(*field))?;
            let value: &Value = values.get(number::<usize>(filter, "iMeasureFld")?)?;
            Some(First {
                of: of(field)?,
                count: number::<f64>(most, "val")? as u32,
                by: (value.sum, value.column.clone()),
                is_least: is(most, "top") == Some(false),
            })
        }
        None => None,
    };
    let mut question = Question {
        from: String::new(),
        fields: Vec::new(),
        values,
        filters: Vec::new(),
        first,
        order: Vec::new(),
    };
    for at in &asked {
        let known = &cache.fields[*at];
        let own = fields.get(*at).and_then(|field| field.attribute("name"));
        // `Months (Day)`
        let name = match (own, known.group) {
            (Some(own), _) => own.trim(),
            (None, Some(_)) => known.name.split(" (").next()?,
            (None, None) => &known.name,
        };
        question.fields.push(Field {
            of: of(*at)?,
            name: name.into(),
        });
        question.order.push(order(fields.get(*at).copied(), known)?);
    }
    let of_pages = child(root, "pageFields").into_iter();
    let of_pages: Vec<_> = of_pages
        .flat_map(|pages| children(pages, "pageField"))
        .collect();
    let pages: HashMap<usize, usize> = of_pages
        .iter()
        .filter_map(|page| Some((number(*page, "fld")?, number(*page, "item")?)))
        .collect();
    for (at, field) in fields.iter().enumerate() {
        let known = cache.fields.get(at)?;
        let there = child(*field, "items").into_iter();
        let there = there.flat_map(|items| children(items, "item"));
        let (mut kept, mut left) = (Vec::new(), Vec::new());
        for (index, item) in there.enumerate() {
            let Some(own) = number::<usize>(item, "x") else {
                continue;
            };
            let is_kept = match pages.get(&at) {
                Some(page) => *page == index,
                None => is(item, "h") != Some(true),
            };
            // It is gone from the source.
            if is(item, "m") == Some(true) {
                continue;
            }
            // The days before the first one and after the last one.
            let is_outside = known.group.is_some() && (own == 0 || own + 1 == known.items.len());
            if is_outside {
                continue;
            }
            let value = match known.group {
                Some((_, Part::Year)) => match known.items.get(own)? {
                    Item::Text(year) => Item::Number(year.parse().ok()?),
                    number => number.clone(),
                },
                // They follow each other from the first one.
                Some(_) => Item::Number(own as f64),
                None => known.items.get(own)?.clone(),
            };
            if is_kept { &mut kept } else { &mut left }.push(value);
        }
        if left.is_empty() {
            continue;
        }
        let of = of(at)?;
        question.filters.push(Filter {
            of,
            is_not: false,
            items: kept,
        });
    }
    let count = of_pages.len() as u32;
    Some(Ask {
        question,
        shape,
        has_groups,
        pages: if count > 0 { count + 1 } else { 0 },
        formats,
    })
}

fn order(field: Option<Node>, known: &Known) -> Option<Order> {
    let Some(field) = field else {
        return Some(Order::default());
    };
    let is_down = field.attribute("sortType") == Some("descending");
    let scope = child(field, "autoSortScope");
    let by_value = match scope {
        Some(scope) => {
            let values = scope.descendants().find(|node| {
                node.tag_name().name() == "reference"
                    && node.attribute("field") == Some("4294967294")
            })?;
            Some(number(child(values, "x")?, "v")?)
        }
        None => None,
    };
    // Whether small letters come with the capitals.
    let texts: Vec<_> = known
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text(text) if text != BLANK => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let (mut a, mut b) = (texts.clone(), texts);
    a.sort_unstable();
    b.sort_by_key(|text| text.to_lowercase());
    Some(Order {
        is_down,
        by_value,
        no_case: known.group.is_none() && a != b,
    })
}
