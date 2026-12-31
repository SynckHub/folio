//! What the windows of a presentation show of the sheets of the same folio.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use folio_format::marks::is_sign;
use folio_format::{
    CellLine, Chart, ChartKind, ChartWord, ChartWriter, Cover, Fields, Lists, NumberFormat,
    OwnPages, Records, Resources, Seen, Show, Shown, ShownBody, ShownLine, TextColor, Window,
    commands::cell_source,
};
use sheet_core::{Book, Id, ShownKind, number_text};
use sheet_format::{Attribute, Cells, Emphasis, Look};
use slide_format::{Deck, Thing};

use crate::{
    chart,
    links::{self, is_number, seen, seen_in_chart},
};

/// More rows than this do not fit on any slide.
const MOST: usize = 100;

/// How the charts of the `folio` command write.
pub const ENGLISH: ChartWriter = ChartWriter {
    number: number_text,
    numbers: NumberFormat::ENGLISH,
    word: |word| match word {
        ChartWord::Up => "Increase".into(),
        ChartWord::Down => "Decrease".into(),
        ChartWord::Total => "Total".into(),
        ChartWord::Others(count) => format!("{count} others"),
        ChartWord::NotDrawn(count) => format!("{count} more are not drawn"),
        ChartWord::Only(name) => format!("Only {name} is drawn"),
        ChartWord::Thousands => "In thousands".into(),
        ChartWord::Millions => "In millions".into(),
        ChartWord::Billions => "In billions".into(),
        ChartWord::Trillions => "In trillions".into(),
        ChartWord::Empty => "There are no numbers to draw yet.".into(),
        ChartWord::PieBelowZero => {
            "A pie cannot show numbers below zero. Columns and bars can.".into()
        }
        ChartWord::PieZero => "Every number is zero, so the pie has no parts.".into(),
        ChartWord::TooMany => {
            "There are too many rows to draw side by side. A line can show them.".into()
        }
        ChartWord::TooManyRecords => {
            "There are too many rows for its height. A higher one can show them.".into()
        }
        ChartWord::NoDates => "There are no dates to draw yet.".into(),
        ChartWord::Today => "Today".into(),
        ChartWord::Quarter(quarter) => format!("Q{quarter}"),
    },
};

/// Every window of some slides, as the sheets are now.
pub type Windows = HashMap<Window, Seen>;

/// What the parts of a folio are printed with, and what they show of its sheets.
pub struct WithSheets<'a> {
    pub from: &'a dyn Resources,
    pub windows: &'a Windows,
    /// For the text of the documents that repeats.
    pub lists: &'a Lists,
    /// The only part that is printed, if not those that the folio says.
    pub alone: Option<&'a str>,
}

impl Resources for WithSheets<'_> {
    fn asset(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.from.asset(path)
    }

    fn assets(&self) -> Vec<String> {
        self.from.assets()
    }

    fn records(&self, from: &str) -> Option<Records> {
        self.lists.get(from).cloned()
    }

    fn pages(&self, file: Option<&str>) -> OwnPages {
        self.from.pages(file)
    }

    fn cover(&self, file: Option<&str>) -> Option<Cover> {
        self.from.cover(file)
    }

    fn is_listed(&self, file: Option<&str>) -> bool {
        match self.alone {
            Some(alone) => file == Some(alone),
            None => self.from.is_listed(file),
        }
    }

    fn is_printed(&self, file: Option<&str>) -> bool {
        match self.alone {
            Some(alone) => file == Some(alone),
            None => self.from.is_printed(file),
        }
    }

    fn fields(&self) -> Option<&Fields> {
        self.from.fields()
    }

    fn window(&self, window: &Window) -> Option<Seen> {
        self.windows.get(window).cloned()
    }
}

pub fn windows(book: &Book, deck: &Deck, writer: ChartWriter) -> Windows {
    let all = deck.windows().into_iter();
    all.map(|window| {
        let seen = shown(book, &window, writer);
        (window, seen.map(Arc::new))
    })
    .collect()
}

/// The places that slides name, which a book can follow.
pub fn sources(book: &Book, deck: &Deck) -> BTreeSet<String> {
    deck.sources(&|from| {
        let section = book.place_of(from).and_then(|(id, _)| book.section(id));
        section.is_ok_and(|section| section.grid().is_some())
    })
}

struct View<'a> {
    book: &'a Book,
    id: Id,
    is_grid: bool,
    rows: Vec<u32>,
    columns: Vec<u32>,
}

/// The one chart of a section of them, if that is what a window shows.
fn of_charts(book: &Book, window: &Window) -> Result<Option<Thing>, String> {
    let Ok((id, None)) = book.place_of(&window.from) else {
        return Ok(None);
    };
    if !book.section(id)?.is_charts() {
        return Ok(None);
    }
    match <[_; 1]>::try_from(book.things(id)) {
        Ok([on]) => Ok(Some(on.thing)),
        Err(all) => Err(format!(
            "`{}` has {} charts: name the cells that one of them draws.",
            window.from,
            all.len()
        )),
    }
}

/// The title of a chart, which can be what a cell says.
fn title_of(book: &Book, thing: &Thing) -> Option<String> {
    let own = thing.attributes.get("title")?;
    let title = chart::name(book, own).unwrap_or_else(|_| own.to_owned());
    Some(title).filter(|title| !title.is_empty())
}

pub fn shown(book: &Book, window: &Window, writer: ChartWriter) -> Result<Shown, String> {
    if let Some(chart) = of_charts(book, window)?
        && let Some(own) = chart.window()
    {
        let mut shown = seen_of(book, &own, writer)?;
        if let ShownBody::Chart(body) = &mut shown.body
            && chart.attributes.has("title")
        {
            body.title = title_of(book, &chart);
        }
        return Ok(shown);
    }
    seen_of(book, window, writer)
}

fn seen_of(book: &Book, window: &Window, writer: ChartWriter) -> Result<Shown, String> {
    let kind = match window.show {
        Some(Show::Chart(kind)) => Some(kind),
        // Without a place there are only series.
        None if window.from.is_empty() => Some(ChartKind::Column),
        _ => None,
    };
    let area = match window.from.is_empty() {
        true => None,
        false => Some(view(book, window, kind.is_some())?),
    };
    match (kind, area) {
        (Some(kind), area) => {
            let seen = area.map(|view| view.seen());
            Ok(drawn(chart::chart(book, window, seen, kind, writer)?.chart))
        }
        (None, Some(view)) => view.table(&window.from),
        (None, None) => Err("It does not say what it shows.".into()),
    }
}

/// What lies on the cells of a grid as a chart, with the cells that it comes from. Nothing if it
/// shows a table.
pub fn made(book: &Book, thing: &Thing, writer: ChartWriter) -> Result<Option<Made>, String> {
    let Some(mut window) = thing.window() else {
        return Ok(None);
    };
    let of_charts = of_charts(book, &window)?;
    let mut thing = thing;
    if let Some(chart) = &of_charts
        && let Some(own) = chart.window()
    {
        (thing, window) = (chart, own);
    }
    let kind = match window.show {
        Some(Show::Chart(kind)) => kind,
        None if window.from.is_empty() => ChartKind::Column,
        _ => return Ok(None),
    };
    let area = match window.from.is_empty() {
        true => None,
        false => Some(view(book, &window, true)?.seen()),
    };
    let mut made = chart::chart(book, &window, area, kind, writer)?;
    if let Some(own) = thing.attributes.get("title") {
        made.title = chart::name_cells(book, own).unwrap_or_default();
        made.chart.title = title_of(book, thing);
    }
    Ok(Some(made))
}

/// What a window sees of its section, or what its chart draws of it.
fn view<'a>(book: &'a Book, window: &Window, is_chart: bool) -> Result<View<'a>, String> {
    let links::Seen { id, rows, columns } = match is_chart {
        true => seen_in_chart(book, &window.from)?,
        false => seen(book, &window.from)?,
    };
    let section = book.section(id)?;
    let mut view = View {
        book,
        id,
        is_grid: section.grid().is_some(),
        rows,
        columns,
    };
    if !window.columns.is_empty() {
        let named: Vec<_> = view.columns.iter().map(|at| view.name(*at)).collect();
        let found = window.columns.iter().map(|wanted| {
            let same = |name: &String| name.to_lowercase() == wanted.to_lowercase();
            let at = named.iter().position(same);
            at.map(|at| view.columns[at])
                .ok_or_else(|| format!("There is no column `{wanted}` in `{}`.", window.from))
        });
        let found = found.collect::<Result<Vec<_>, _>>()?;
        view.columns = found;
    }
    Ok(view)
}

/// A name that is written, or that the cell after `=` has.
pub use crate::chart::{Cell, Made, Of, name};

/// What a window shows that lies on the cells of a grid, whose title stands in its chart.
pub fn on_cells(book: &Book, thing: &Thing, writer: ChartWriter) -> Option<Seen> {
    let seen = shown(book, &thing.window()?, writer).map(|mut shown| {
        if let ShownBody::Chart(chart) = &mut shown.body
            && thing.attributes.has("title")
        {
            chart.title = title_of(book, thing);
        }
        Arc::new(shown)
    });
    Some(seen)
}

fn drawn(chart: Chart) -> Shown {
    let line = |name: &String| ShownLine {
        number: 0,
        name: name.clone(),
    };
    Shown {
        rows: chart.labels.iter().map(line).collect(),
        columns: chart
            .series
            .iter()
            .map(|series| line(&series.name))
            .collect(),
        body: ShownBody::Chart(chart),
        is_grid: false,
        left_out: 0,
    }
}

impl View<'_> {
    fn seen(&self) -> links::Seen {
        links::Seen {
            id: self.id,
            rows: self.rows.clone(),
            columns: self.columns.clone(),
        }
    }

    fn text(&self, row: u32, column: u32) -> String {
        self.book.shown_text(self.id, row, column).trim().to_owned()
    }

    /// What a column is called.
    fn name(&self, column: u32) -> String {
        let row = if self.is_grid {
            self.rows.first()
        } else {
            Some(&1)
        };
        row.map_or(String::new(), |row| self.text(*row, column))
    }

    fn table(&self, from: &str) -> Result<Shown, String> {
        let (all, rows) = (self.rows.len(), &self.rows[..self.rows.len().min(MOST)]);
        let cells: Vec<Vec<_>> = rows
            .iter()
            .map(|row| {
                let columns = self.columns.iter();
                columns
                    .map(|column| self.book.shown(self.id, *row, *column))
                    .collect()
            })
            .collect();
        if cells
            .iter()
            .flatten()
            .all(|cell| cell.text.trim().is_empty())
        {
            return Err(format!("`{from}` is empty."));
        }
        let has_header = match self.is_grid {
            true => cells.len() > 1 && !cells[0].iter().any(|cell| is_number(cell.text.trim())),
            false => rows.first() == Some(&1),
        };
        let merges = self.merges(rows);
        let mut text = String::new();
        for (row, line) in cells.iter().enumerate() {
            if row > 0 {
                text.push('\n');
            }
            let is_header = has_header && row == 0;
            for (column, cell) in line.iter().enumerate() {
                let place = (rows[row], self.columns[column]);
                if let Some(merge) = merges.iter().find(|merge| merge.contains(place.0, place.1))
                    && place != (merge.row, merge.column)
                {
                    let is_first = place.1 == merge.column;
                    text += if is_first { "|^ " } else { "|< " };
                    continue;
                }
                text += if is_header { "|= " } else { "| " };
                // The names of a table have no look of their own.
                let look = match is_header && !self.is_grid {
                    true => Look::default(),
                    false => self.look(place, cell),
                };
                let mut around = look.emphasis();
                if is_header {
                    around = around - Emphasis::BOLD;
                }
                let words = match around.has(Emphasis::CODE) && cell.runs().is_empty() {
                    true => cell.text.trim().replace('\n', " "),
                    false => cell_words(cell),
                };
                text += &match words.is_empty() {
                    true => words,
                    false => around.around(&words),
                };
                let mut tokens = tokens(&look);
                if row == 0
                    && let Some(align) = self.align(&cells, column, has_header)
                {
                    tokens.push(format!("align={align}"));
                }
                if !tokens.is_empty() {
                    text += &format!(" {{{}}}", tokens.join(" "));
                }
                text.push(' ');
            }
            text.push('|');
        }
        let line = |number: u32, name: String| ShownLine { number, name };
        Ok(Shown {
            body: ShownBody::Table(text),
            rows: rows
                .iter()
                .map(|row| match !self.is_grid && *row == 1 {
                    true => line(1, String::new()),
                    false => line(*row, self.text(*row, self.columns[0])),
                })
                .collect(),
            columns: self
                .columns
                .iter()
                .map(|column| line(*column, self.name(*column)))
                .collect(),
            is_grid: self.is_grid,
            left_out: all - rows.len(),
        })
    }

    /// The joined cells that are all there, side by side.
    fn merges(&self, rows: &[u32]) -> Vec<Cells> {
        let is_there = |lines: &[u32], first: u32, last: u32| {
            let at = lines.iter().position(|line| *line == first);
            at.is_some_and(|at| {
                lines[at..]
                    .iter()
                    .copied()
                    .take_while(|line| *line <= last)
                    .eq(first..=last)
            })
        };
        let mut merges = self.book.merges(self.id);
        merges.retain(|merge| {
            is_there(rows, merge.row, merge.last_row)
                && is_there(&self.columns, merge.column, merge.last_column)
        });
        merges
    }

    /// The look of a cell with what its value adds to it.
    fn look(&self, (row, column): (u32, u32), cell: &sheet_core::Shown) -> Look {
        let mut look = self.book.look(self.id, row, column);
        for (attribute, value) in cell.by_value.iter().flat_map(|look| look.iter()) {
            look.set(attribute, value);
        }
        if let Some(color) = &cell.color {
            let _ = look.try_set(Attribute::Color, color);
        }
        look
    }

    /// The side of a column: what the sheet says of its cells, or the right for numbers.
    fn align(
        &self,
        cells: &[Vec<sheet_core::Shown>],
        column: usize,
        has_header: bool,
    ) -> Option<&'static str> {
        let body = cells.iter().enumerate().skip(usize::from(has_header));
        let body = body.map(|(row, line)| (self.rows[row], &line[column]));
        let mut body = body
            .filter(|(_, cell)| !cell.text.trim().is_empty())
            .peekable();
        let (row, _) = *body.peek()?;
        let look = self.book.look(self.id, row, self.columns[column]);
        match look.get(Attribute::Align) {
            Some("right") => Some("right"),
            Some("center" | "across") => Some("center"),
            Some("left" | "justify" | "fill") => None,
            _ => body
                .all(|(_, cell)| matches!(cell.kind, ShownKind::Number | ShownKind::Error))
                .then_some("right"),
        }
    }
}

/// The words of a cell as a document has them.
fn cell_words(cell: &sheet_core::Shown) -> String {
    let marked = cell.marked.as_ref().filter(|_| !cell.runs().is_empty());
    let Some(marked) = marked else {
        return cell_source(cell.text.trim());
    };
    // The marks are the same there, but it has other signs too.
    let written = marked.write();
    let written = match marked.text().starts_with('\'') {
        true => &written,
        false => written.strip_prefix('\'').unwrap_or(&written),
    };
    let mut source = String::new();
    let mut chars = written.trim().chars().peekable();
    let mut is_code = false;
    while let Some(c) = chars.next() {
        // Code is what it is, up to its end.
        if c == '`' {
            is_code = !is_code && chars.clone().any(|c| c == '`');
        }
        if is_code || c == '`' {
            source.push(c);
            continue;
        }
        let is_escape = c == '\\'
            && chars
                .peek()
                .is_some_and(|c| c.is_whitespace() || is_sign(*c));
        match c {
            '\n' => source.push_str(" \\ "),
            '\r' => {}
            '\\' | '[' | ']' | '{' | '}' | '<' | '|' if !is_escape => {
                source.extend(['\\', c]);
            }
            c => source.push(c),
        }
        if is_escape {
            source.extend(chars.next());
        }
    }
    source
}

/// What a cell of a table can say of a look.
fn tokens(look: &Look) -> Vec<String> {
    let color = |attribute| {
        let color = look.get(attribute).and_then(TextColor::read);
        color.map(|color| color.to_string())
    };
    let mut tokens = Vec::new();
    tokens.extend(color(Attribute::Fill).map(|color| format!("fill={color}")));
    tokens.extend(color(Attribute::Color).map(|color| format!("color={color}")));
    let sides = [
        ("top", Attribute::Top),
        ("right", Attribute::Right),
        ("bottom", Attribute::Bottom),
        ("left", Attribute::Left),
    ];
    for (name, side) in sides {
        let Some(Some(line)) = look.get(side).and_then(CellLine::read) else {
            continue;
        };
        let line = CellLine::write(Some(line));
        tokens.push(match line.contains(' ') {
            true => format!("{name}=\"{line}\""),
            false => format!("{name}={line}"),
        });
    }
    tokens
}
