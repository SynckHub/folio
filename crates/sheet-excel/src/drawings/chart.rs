//! A chart of a file as a window on its cells, which says only what is not as usual.

use std::collections::HashMap;

use folio_format::{ChartKind, ChartLook, SeriesLook, TextColor, Words};
use ironcalc_base::types::DefinedName;
use office_chart::{Found, Name, ReadSeries, Theme};
use roxmltree::{Document, Node};
use sheet_core::{Piece, pieces, quote, unquote};
use sheet_format::{Area, Cells};
use slide_format::{Kind, Thing};

use crate::files::{child, children};

/// What the words of a file mean here.
pub struct Names<'a> {
    /// How each sheet is called now, by its name there in small letters.
    pub sheets: &'a HashMap<String, String>,
    /// How far the cells of each go, by its name now.
    pub sizes: HashMap<String, (u32, u32)>,
    pub defined: &'a [DefinedName],
}

/// Some cells of a sheet.
#[derive(Clone, Debug, PartialEq)]
struct Place<'a> {
    sheet: &'a str,
    cells: Cells,
}

impl Names<'_> {
    /// The cells that a formula of the file names. `None` for those of another file, for what is
    /// not there and for what is calculated.
    fn place(&self, formula: &str) -> Option<Place<'_>> {
        self.place_of(formula, true)
    }

    fn place_of(&self, formula: &str, can_be_name: bool) -> Option<Place<'_>> {
        let formula = formula.trim().trim_start_matches('=');
        if let [
            Piece::Reference {
                sheet: Some(sheet),
                cells,
            },
        ] = pieces(formula)[..]
        {
            let sheet = self.sheets.get(&unquote(sheet).to_lowercase())?;
            let area = Area::parse(&cells.replace('$', ""))?;
            let (rows, columns) = self.sizes.get(sheet).copied().unwrap_or((1, 1));
            let cells = match area {
                Area::Cells(cells) => cells,
                area => area.within(rows, columns)?,
            };
            return Some(Place { sheet, cells });
        }
        let name = formula.rsplit('!').next().filter(|_| can_be_name)?;
        let mut defined = self.defined.iter();
        let defined = defined.find(|defined| defined.name.eq_ignore_ascii_case(name))?;
        self.place_of(&defined.formula, false)
    }
}

impl Place<'_> {
    /// As a window on the sheet `own` names it.
    fn write(&self, own: &str) -> String {
        match self.sheet == own {
            true => self.cells.to_string(),
            false => format!("{}!{}", quote(self.sheet), self.cells),
        }
    }

    fn is_column(&self) -> bool {
        self.cells.column == self.cells.last_column
    }

    fn is_row(&self) -> bool {
        self.cells.row == self.cells.last_row
    }
}

/// A series whose numbers are there.
struct Series<'a> {
    name: Option<String>,
    name_at: Option<Place<'a>>,
    labels: Option<Place<'a>>,
    values: Place<'a>,
    words: Words,
}

/// The cells of all the series together, with their labels and their names if those are beside
/// them.
struct Block {
    from: String,
    words: Words,
    /// Whether each says its name itself.
    has_names: bool,
}

fn turned(cells: Cells) -> Cells {
    Cells {
        row: cells.column,
        column: cells.row,
        last_row: cells.last_column,
        last_column: cells.last_row,
    }
}

fn word(name: &str, value: impl Into<String>) -> (String, Option<String>) {
    (name.into(), Some(value.into()))
}

/// The names of all of them, if they stand in one line in their order.
fn in_line<'a>(series: &[Series<'a>], is_wide: bool) -> Option<Place<'a>> {
    let first = series[0].name_at.clone()?;
    let cells = first.cells;
    let is_next = |(one, at): (&Series, u32)| {
        let next = match is_wide {
            true => Cells::cell(cells.row + at, cells.column),
            false => Cells::cell(cells.row, cells.column + at),
        };
        let name = one.name_at.as_ref();
        name.is_some_and(|name| name.sheet == first.sheet && name.cells == next)
    };
    let is_line = series.iter().zip(0..).all(is_next);
    is_line.then(|| Place {
        cells: Cells {
            last_row: cells.row + if is_wide { series.len() as u32 - 1 } else { 0 },
            last_column: cells.column + if is_wide { 0 } else { series.len() as u32 - 1 },
            ..cells
        },
        ..first
    })
}

/// Series that stand side by side as one part of a sheet.
fn block(series: &[Series], own: &str) -> Option<Block> {
    let first = &series.first()?.values;
    let is_wide = match (first.is_column(), first.is_row()) {
        (true, false) => false,
        (false, true) => true,
        _ => return None,
    };
    // As if each were a column.
    let level = |place: &Place| match is_wide {
        true => turned(place.cells),
        false => place.cells,
    };
    let cells = level(first);
    let are_beside = series.iter().zip(cells.column..).all(|(one, column)| {
        let (there, now) = (one.values.sheet, level(&one.values));
        there == first.sheet
            && (now.column, now.last_column) == (column, column)
            && (now.row, now.last_row) == (cells.row, cells.last_row)
            && one.labels == series[0].labels
    });
    if !are_beside {
        return None;
    }
    let count = series.len() as u32;
    let mut whole = Cells {
        last_column: cells.column + count - 1,
        ..cells
    };
    let mut words = Words::new();
    let mut has_names = false;
    let head = |one: &Series, column: u32| {
        let name = one.name_at.as_ref().filter(|at| at.sheet == first.sheet)?;
        Some(level(name) == Cells::cell(cells.row.checked_sub(1)?, column))
    };
    let mut heads = series.iter().zip(cells.column..);
    if cells.row > 1 && heads.all(|(one, column)| head(one, column) == Some(true)) {
        whole.row -= 1;
    } else if let Some(names) = in_line(series, is_wide) {
        words.push(word("names", names.write(own)));
    } else {
        words.push(word("names", "none"));
        has_names = true;
    }
    let side = Cells {
        column: cells.column.saturating_sub(1),
        last_column: cells.column.saturating_sub(1),
        ..cells
    };
    match &series[0].labels {
        None => words.push(word("labels", "none")),
        Some(labels)
            if cells.column > 1 && labels.sheet == first.sheet && level(labels) == side =>
        {
            whole.column -= 1;
        }
        Some(labels) => words.push(word("labels", labels.write(own))),
    }
    // A grid that is wider than high has its series in the rows.
    let whole = if is_wide { turned(whole) } else { whole };
    let looks_wide = whole.last_column - whole.column > whole.last_row - whole.row;
    if looks_wide != is_wide {
        words.push(word("series", if is_wide { "rows" } else { "columns" }));
    }
    let from = Place {
        sheet: first.sheet,
        cells: whole,
    };
    Some(Block {
        from: from.write(own),
        words,
        has_names,
    })
}

pub struct Read {
    pub thing: Option<Thing>,
    /// Some of its numbers are not in the file, or only as they were.
    pub is_lost: bool,
    /// It looks another way there.
    pub is_other: bool,
}

pub fn thing(xml: &str, theme: &Theme, names: &Names, own: &str) -> Read {
    let found = office_chart::read(xml, theme).or_else(|| read_new(xml));
    let Some(found) = found else {
        return Read {
            thing: None,
            is_lost: true,
            is_other: false,
        };
    };
    let mut is_lost = false;
    let mut place = |from: &Option<String>| {
        let place = names.place(from.as_ref()?);
        is_lost |= place.is_none();
        place
    };
    let kind = found.kind;
    let series = found.series.iter().filter_map(|one| {
        let (name, name_at) = match &one.name {
            Some(Name::Text(text)) => (Some(text.clone()), None),
            Some(Name::From(from)) => match names.place(from) {
                Some(at) => (Some(format!("={}", at.write(own))), Some(at)),
                None => (None, None),
            },
            None => (None, None),
        };
        Some(Series {
            name,
            name_at,
            labels: place(&one.labels),
            values: place(&one.values)?,
            words: one.look.write(),
        })
    });
    let mut series: Vec<_> = series.collect();
    if kind.has_one_series() {
        series.truncate(1);
    }
    is_lost |= found.series.iter().any(|one| one.values.is_none());
    if series.is_empty() {
        return Read {
            thing: None,
            is_lost: true,
            is_other: false,
        };
    }
    Read {
        thing: Some(write(&found, series, names, own)),
        is_lost,
        is_other: found.is_other,
    }
}

fn write(found: &Found, mut series: Vec<Series>, names: &Names, own: &str) -> Thing {
    let mut words = vec![word("show", found.kind.name())];
    let block = block(&series, own);
    let (from, has_names) = match block {
        Some(block) => {
            words.extend(block.words);
            // They are those of the block.
            for one in &mut series {
                one.labels = None;
            }
            (block.from, block.has_names)
        }
        None => {
            let first = series[0].labels.clone();
            if let Some(labels) =
                first.filter(|_| series.iter().all(|s| s.labels == series[0].labels))
            {
                words.push(word("labels", labels.write(own)));
                for one in &mut series {
                    one.labels = None;
                }
            }
            (String::new(), true)
        }
    };
    words.extend(found.look.write());
    // What all of them say is said of the chart.
    for name in ["points", "numbers", "joined", "smooth"] {
        let said = |one: &Series| one.words.iter().find(|(own, _)| own == name).cloned();
        let first = said(&series[0]);
        if first.is_some() && series.iter().all(|one| said(one) == first) {
            words.extend(first);
            for one in &mut series {
                one.words.retain(|(own, _)| own != name);
            }
        }
    }
    let mut thing = Thing::new(Kind::Window(from.clone()));
    for (name, value) in &words {
        thing.attributes.set(name, value.as_deref());
    }
    let title = found.title.as_ref().and_then(|title| match title {
        Name::Text(text) => Some(text.clone()),
        Name::From(from) => Some(format!("={}", names.place(from)?.write(own))),
    });
    if let Some(title) = title {
        thing.attributes.set("title", Some(&title));
    }
    match found.fill {
        Some(Some(color)) => {
            let color = TextColor::from_rgb(color).to_string();
            thing.attributes.set("fill", Some(&color));
        }
        Some(None) => thing.attributes.set("fill", Some("none")),
        None => {}
    }
    if !found.has_border {
        thing.attributes.set("border", Some("none"));
    }
    for one in series {
        let name = one.name.filter(|_| has_names);
        if !from.is_empty() && name.is_none() && one.words.is_empty() {
            continue;
        }
        let mut line = Thing::new(Kind::Series(one.values.write(own)));
        let labels = one.labels.map(|labels| labels.write(own));
        for (name, value) in [("name", name), ("labels", labels)] {
            if let Some(value) = value {
                line.attributes.set(name, Some(&value));
            }
        }
        for (name, value) in &one.words {
            line.attributes.set(name, value.as_deref());
        }
        thing.things.push(line);
    }
    thing
}

/// The namespace of the kinds of charts that Excel has had since 2016, such as the waterfall.
const NEW: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";

pub fn is_new(node: Node) -> bool {
    node.has_tag_name((NEW, "chart"))
}

fn read_new(xml: &str) -> Option<Found> {
    let document = Document::parse(xml).ok()?;
    let space = document.root_element();
    let (chart, data) = (child(space, "chart")?, child(space, "chartData")?);
    let region = child(child(chart, "plotArea")?, "plotAreaRegion")?;
    let series = child(region, "series")?;
    let kind = match series.attribute("layoutId")? {
        "waterfall" => ChartKind::Waterfall,
        "funnel" => ChartKind::Bar,
        "treemap" | "sunburst" => ChartKind::Pie,
        _ => ChartKind::Column,
    };
    let of = child(series, "dataId").and_then(|id| id.attribute("val"));
    let data = children(data, "data").find(|data| data.attribute("id") == of)?;
    let from = |dim: Option<Node>| Some(child(dim?, "f")?.text()?.trim().to_owned());
    let words = |of: Node| {
        let words = child(child(of, "tx")?, "txData")?;
        match from(Some(words)) {
            Some(from) => Some(Name::From(from)),
            None => Some(Name::Text(child(words, "v")?.text()?.trim().into())),
        }
    };
    Some(Found {
        fill: None,
        has_border: true,
        kind,
        title: child(chart, "title").and_then(words),
        look: ChartLook::default(),
        series: vec![ReadSeries {
            name: words(series),
            labels: from(child(data, "strDim")),
            values: from(child(data, "numDim")),
            kept: Vec::new(),
            look: SeriesLook::default(),
        }],
        is_other: !matches!(kind, ChartKind::Waterfall | ChartKind::Bar),
    })
}
