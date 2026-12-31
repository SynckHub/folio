//! The chart that a window asks for, with the numbers that its cells have now.

use folio_format::{
    Chart, ChartKind, ChartLook, ChartSeries, ChartWriter, SeriesLook, Window, WindowSeries, Words,
};
use sheet_core::{Book, GENERAL, Id, in_brackets, quote, shows_a_date, today};
use sheet_format::{Area as SheetArea, Cells, Input};

use crate::links::{Seen, seen_in_chart};

/// A section, a row and a column.
pub type Cell = (Id, u32, u32);

/// The cells that a series comes from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Of {
    /// None if somebody wrote it.
    pub name: Vec<Cell>,
    pub values: Vec<Cell>,
    /// Where each stands from left to right, in a scatter.
    pub across: Vec<Cell>,
    /// The line of the window that says how it looks, by its place among them.
    pub said: Option<usize>,
    /// The window shows it even if no line names it.
    pub is_in_window: bool,
}

impl Of {
    /// Whether it goes down a column, and not along a row.
    pub fn is_column(&self) -> bool {
        self.values.first().map(|cell| cell.2) == self.values.last().map(|cell| cell.2)
    }

    /// How a new line of its window names it.
    pub fn from(&self, book: &Book, window: &Window) -> Option<String> {
        let (id, row, column) = *self.values.first()?;
        let (_, last_row, last_column) = *self.values.last()?;
        let section = book.section(id).ok()?;
        let name = quote(&section.name);
        if section.grid().is_none() && self.is_column() {
            let column = &section.columns().get(column as usize - 1)?.name;
            return Some(format!("{name}[{}]", in_brackets(column)));
        }
        // What is drawn whole goes on when its cells do.
        let is_whole = book.place_of(&window.from) == Ok((id, None));
        let area = match (is_whole, self.is_column()) {
            (true, true) => SheetArea::Columns {
                first: column,
                last: column,
            },
            (true, false) => SheetArea::Rows {
                first: row,
                last: row,
            },
            (false, _) => SheetArea::Cells(Cells {
                row,
                column,
                last_row,
                last_column,
            }),
        };
        Some(format!("{name}!{area}"))
    }
}

/// A chart, and the cells that each part of it comes from.
pub struct Made {
    pub chart: Chart,
    pub title: Vec<Cell>,
    pub series: Vec<Of>,
    pub labels: Vec<Vec<Cell>>,
}

/// The cells of a place that one can see, by its rows.
struct Area {
    id: Id,
    rows: Vec<u32>,
    columns: Vec<u32>,
}

/// Some of the numbers, before anything is said of them.
struct Line {
    cells: Vec<Cell>,
    name: Vec<Cell>,
}

impl Line {
    /// Whether these are its numbers, with the name before them or without it.
    fn is(&self, cells: &[Cell]) -> bool {
        self.cells == cells
            || cells
                .strip_prefix(&self.name[..])
                .is_some_and(|rest| self.cells == rest)
    }
}

fn word<'a>(words: &'a Words, name: &str) -> Option<&'a str> {
    let mut words = words.iter().rev();
    words.find(|(own, _)| own == name)?.1.as_deref()
}

impl Area {
    fn of(book: &Book, from: &str) -> Result<Self, String> {
        let mut seen = seen_in_chart(book, from)?;
        // The names of the columns of a table are not among its values.
        if from.ends_with(']') {
            seen.rows.retain(|row| *row > 1);
        }
        Self::without_totals(book, seen)
    }

    /// Totals are not among the values that they add up.
    fn without_totals(book: &Book, seen: Seen) -> Result<Self, String> {
        let Seen {
            id,
            mut rows,
            mut columns,
        } = seen;
        let section = book.section(id)?;
        rows.retain(|row| !section.is_total(*row));
        if columns.len() > 1 {
            columns.retain(|column| *column <= section.columns_of_records());
        }
        Ok(Self { id, rows, columns })
    }

    fn cells(&self) -> Vec<Cell> {
        let rows = self.rows.iter();
        rows.flat_map(|row| self.columns.iter().map(|column| (self.id, *row, *column)))
            .collect()
    }

    /// Its cells in as many parts as there are values, if they go on with them: a label can
    /// have several cells.
    fn along(&self, count: usize) -> Vec<Vec<Cell>> {
        let by_columns = self.rows.len() != count && self.columns.len() == count
            || self.rows.len() < self.columns.len() && self.rows.len() != count;
        let cell = |row: u32, column: u32| (self.id, row, column);
        match by_columns {
            true => {
                let each = self.columns.iter();
                each.map(|column| self.rows.iter().map(|row| cell(*row, *column)).collect())
                    .collect()
            }
            false => {
                let each = self.rows.iter();
                each.map(|row| {
                    self.columns
                        .iter()
                        .map(|column| cell(*row, *column))
                        .collect()
                })
                .collect()
            }
        }
    }
}

fn text(book: &Book, cells: &[Cell]) -> String {
    let words = cells.iter().map(|(id, row, column)| {
        let text = book.shown_text(*id, *row, *column);
        text.trim().to_owned()
    });
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join(" ")
}

/// The cells after the `=` of a name, or none if it is written.
pub(crate) fn name_cells(book: &Book, name: &str) -> Result<Vec<Cell>, String> {
    match name.strip_prefix('=') {
        Some(from) => Ok(Area::of(book, from)?.cells()),
        None => Ok(Vec::new()),
    }
}

/// A name that is written, or that the cell after `=` has.
pub fn name(book: &Book, name: &str) -> Result<String, String> {
    match name.starts_with('=') {
        true => Ok(text(book, &name_cells(book, name)?)),
        false => Ok(name.to_owned()),
    }
}

fn values(book: &Book, cells: &[Cell]) -> Vec<Input> {
    let cells = cells.iter();
    cells
        .map(|(id, row, column)| book.value(*id, *row, *column))
        .collect()
}

/// The numbers and the format of the first one, if most of them are numbers: a word among
/// them, such as `n/a`, is a gap.
fn own_numbers(values: Vec<Input>) -> Option<(Vec<Option<f64>>, String)> {
    let has_dates = values.iter().any(|value| match value {
        Input::Number(_, Some(format)) => shows_a_date(format),
        _ => false,
    });
    numbers_across(values).filter(|_| !has_dates)
}

/// The days of a timeline, if there are more of them than words.
fn own_dates(values: Vec<Input>) -> Option<(Vec<Option<f64>>, String)> {
    let is_date =
        |value: &Input| matches!(value, Input::Number(_, Some(format)) if shows_a_date(format));
    let is_word =
        |value: &Input| !matches!(value, Input::Number(..) | Input::Error(_) | Input::Empty);
    let dates = values.iter().filter(|value| is_date(value)).count();
    let words = values.iter().filter(|value| is_word(value)).count();
    (dates > words).then(|| any_numbers(values))
}

/// Numbers without words among them, for a big number: also days, and what a report found nothing
/// for, which nothing else may take the place of.
fn any_figures(values: Vec<Input>, is_report: bool) -> Option<(Vec<Option<f64>>, String)> {
    let is_number = |value: &Input| matches!(value, Input::Number(..) | Input::Error(_));
    let has_words = values
        .iter()
        .any(|value| !is_number(value) && *value != Input::Empty);
    let has_numbers = values.iter().any(is_number) || is_report && !values.is_empty();
    (has_numbers && !has_words).then(|| any_numbers(values))
}

/// The same for what goes along an axis, which can be dates.
fn numbers_across(values: Vec<Input>) -> Option<(Vec<Option<f64>>, String)> {
    let words = values.iter().filter(|value| match value {
        Input::Text(text) => !text.trim().is_empty(),
        Input::Boolean(_) => true,
        _ => false,
    });
    let words = words.count();
    // One that cannot be calculated would be a number.
    let numbers = values
        .iter()
        .filter(|value| matches!(value, Input::Number(..) | Input::Error(_)));
    let numbers = numbers.count();
    let (values, format) = any_numbers(values);
    (numbers > words).then_some((values, format))
}

/// The same of cells that somebody said are the numbers, whatever they are.
fn any_numbers(values: Vec<Input>) -> (Vec<Option<f64>>, String) {
    let mut format = None;
    let values = values.into_iter().map(|value| match value {
        Input::Number(number, own) => {
            format.get_or_insert(own.unwrap_or_else(|| GENERAL.into()));
            Some(number)
        }
        _ => None,
    });
    let values = values.collect();
    (values, format.unwrap_or_else(|| GENERAL.into()))
}

/// The parts of a chart that stand on cells: the lines with numbers, and what is below them.
pub struct Parts {
    lines: Vec<Line>,
    labels: Vec<Vec<Cell>>,
}

/// The first lines of a place are its names, if nothing else is said of them. What there is more
/// of goes along the chart, as months do.
fn block(book: &Book, window: &Window, area: Area, kind: ChartKind) -> Result<Parts, String> {
    let is_grid = book.section(area.id)?.grid().is_some();
    let is_whole = !window.from.ends_with(']');
    let say = |name| word(&window.words, name);
    let is_wide = match say("series") {
        Some(by) => by == "rows",
        None => is_grid && area.columns.len() > area.rows.len(),
    };
    let (mut along, mut all) = match is_wide {
        true => (&area.columns[..], area.rows.clone()),
        false => (&area.rows[..], area.columns.clone()),
    };
    let cell = |along: u32, one: u32| match is_wide {
        true => (area.id, one, along),
        false => (area.id, along, one),
    };
    let is_number = |cell: Cell| match book.value(cell.0, cell.1, cell.2) {
        Input::Number(_, format) => !format.is_some_and(|format| shows_a_date(&format)),
        Input::Error(_) => true,
        _ => false,
    };
    let is_word = |cell: Cell| {
        let value = book.value(cell.0, cell.1, cell.2);
        matches!(value, Input::Text(_) | Input::Marked(_))
    };
    // The numbers of a big number can stand alone in a grid, without names above them.
    let has_names = |at: u32| {
        let is_figure = kind == ChartKind::Number && is_grid;
        !is_figure || !all.iter().any(|one| is_number(cell(at, *one)))
    };
    // Only what is seen of a table has its names.
    let is_head = is_wide || is_grid || is_whole && area.rows.first() == Some(&1);
    let mut head = along.first().copied();
    head = head.filter(|at| say("names").is_none() && is_head && has_names(*at));
    if head.is_some() {
        along = &along[1..];
    }
    let of_one = |one: u32| along.iter().map(move |at| cell(*at, one));
    let side = match kind {
        _ if say("labels").is_some() => None,
        // The first words, which can stand after a date.
        ChartKind::Timeline => all
            .iter()
            .position(|one| of_one(*one).any(is_word) && !of_one(*one).any(is_number)),
        // What a report groups by names its numbers, and in one record each column does.
        ChartKind::Number => {
            let pivot = book.pivot(area.id).map(|pivot| pivot.question.fields);
            let is_grouped = pivot.map_or(along.len() > 1, |fields| !fields.is_empty());
            let is_there = |cell: Cell| book.value(cell.0, cell.1, cell.2) != Input::Empty;
            let is_label = |one: &u32| match of_one(*one).any(is_number) {
                true => !is_grid && is_grouped && all.len() > 1,
                false => of_one(*one).any(is_there),
            };
            all.first().is_some_and(is_label).then_some(0)
        }
        _ => (!all.is_empty()).then_some(0),
    };
    let side = side.map(|at| all.remove(at));
    let of_window = |name| word(&window.words, name).filter(|from| *from != "none");
    let of_place = |name: &'static str, count: usize| match of_window(name) {
        Some(from) => Ok(Some(Area::of(book, from)?.along(count))),
        None => Ok::<_, String>(None),
    };
    let names = of_place("names", all.len())?;
    let labels = match of_place("labels", along.len())? {
        Some(labels) => labels,
        None => match side {
            Some(side) => along.iter().map(|at| vec![cell(*at, side)]).collect(),
            None => Vec::new(),
        },
    };
    let lines = all.iter().enumerate().map(|(index, one)| {
        let own = names.as_ref().and_then(|names| names.get(index).cloned());
        let own = own.or_else(|| Some(vec![cell(head?, *one)]));
        Line {
            cells: along.iter().map(|at| cell(*at, *one)).collect(),
            name: own.unwrap_or_default(),
        }
    });
    Ok(Parts {
        lines: lines.collect(),
        labels,
    })
}

fn say(window: &Window, words: &Words) -> SeriesLook {
    SeriesLook::read(words, &window.words)
}

/// The chart of a kind with everything that a window says of it. `area` is what is seen of its
/// place, if it has one.
pub(crate) fn chart(
    book: &Book,
    window: &Window,
    area: Option<Seen>,
    kind: ChartKind,
    writer: ChartWriter,
) -> Result<Made, String> {
    let mut parts = match area {
        Some(seen) => block(book, window, Area::without_totals(book, seen)?, kind)?,
        None => {
            let first = window.series.first();
            let count = first.map_or(Ok(0), |first| {
                Ok::<_, String>(Area::of(book, &first.from)?.cells().len())
            })?;
            let labels = word(&window.words, "labels").filter(|from| *from != "none");
            Parts {
                lines: Vec::new(),
                labels: match labels {
                    Some(from) => Area::of(book, from)?.along(count),
                    None => Vec::new(),
                },
            }
        }
    };
    // The numbers of each line that says something, with the labels that only it has.
    struct Said<'a> {
        at: usize,
        by: &'a WindowSeries,
        labels: Option<Vec<Vec<Cell>>>,
    }
    let in_window = parts.lines.len();
    let mut said: Vec<Option<Said>> = parts.lines.iter().map(|_| None).collect();
    for (at, by) in window.series.iter().enumerate() {
        let mut cells = Area::of(book, &by.from)?.cells();
        let own_line = parts.lines.iter().position(|line| line.is(&cells));
        // The name can stand above the numbers of another one as well.
        let mut name = Vec::new();
        if own_line.is_none()
            && cells.len() == parts.labels.len() + 1
            && matches!(
                values(book, &cells[..1])[..],
                [Input::Text(_) | Input::Marked(_)]
            )
        {
            name.push(cells.remove(0));
        }
        let labels = match word(&by.words, "labels") {
            Some(from) => Some(Area::of(book, from)?.along(cells.len())),
            None => None,
        };
        let own = Said { at, by, labels };
        match own_line {
            Some(at) => said[at] = Some(own),
            None => {
                parts.lines.push(Line { cells, name });
                said.push(Some(own));
            }
        }
    }
    if parts.labels.is_empty() && kind != ChartKind::Scatter {
        let mut own = said.iter().flatten().filter_map(|said| said.labels.clone());
        parts.labels = own.next().unwrap_or_default();
    }
    let is_scatter = kind == ChartKind::Scatter;
    let (mut series, mut of) = (Vec::new(), Vec::new());
    for (index, (line, said)) in parts.lines.into_iter().zip(said).enumerate() {
        let numbers = values(book, &line.cells);
        let numbers = match (&said, kind) {
            (Some(_), _) => Some(any_numbers(numbers)),
            (_, ChartKind::Timeline) => own_dates(numbers),
            (_, ChartKind::Number) => {
                let of = line.cells.first().map(|cell| book.section(cell.0));
                let is_report = of.is_some_and(|of| of.is_ok_and(|of| of.report().is_some()));
                any_figures(numbers, is_report)
            }
            _ => own_numbers(numbers),
        };
        let Some((numbers, format)) = numbers else {
            continue;
        };
        let own = said.as_ref().and_then(|said| word(&said.by.words, "name"));
        let labels = said.as_ref().and_then(|said| said.labels.as_ref());
        let across = labels.unwrap_or(&parts.labels);
        let across = across.iter().filter_map(|cells| cells.last().copied());
        let across: Vec<_> = across.filter(|_| is_scatter).collect();
        let numbers_across = numbers_across(values(book, &across));
        let has_across = numbers_across.is_some();
        let (numbers_across, across_format) = numbers_across.unwrap_or_default();
        let name_cells = match own {
            Some(own) => name_cells(book, own)?,
            None => line.name,
        };
        series.push(ChartSeries {
            name: match own {
                Some(own) => name(book, own)?,
                None => text(book, &name_cells),
            },
            values: numbers,
            across: numbers_across,
            format,
            across_format,
            look: match &said {
                Some(said) => say(window, &said.by.words),
                None => say(window, &Words::new()),
            },
        });
        of.push(Of {
            name: name_cells,
            values: line.cells,
            across: if has_across { across } else { Vec::new() },
            said: said.map(|said| said.at),
            is_in_window: index < in_window,
        });
    }
    if kind == ChartKind::Timeline {
        series.truncate(2);
        of.truncate(2);
    }
    let labels = parts.labels.iter();
    let mut made = Made {
        chart: Chart {
            kind,
            title: None,
            labels: labels.map(|cells| text(book, cells)).collect(),
            today: (kind == ChartKind::Timeline).then(today),
            series,
            look: ChartLook::read(&window.words),
            writer: ChartWriter {
                numbers: book.numbers(),
                ..writer
            },
        },
        title: Vec::new(),
        series: of,
        labels: parts.labels,
    };
    // A number alone would say nothing.
    if kind == ChartKind::Number
        && let [Some(first), _] = made.chart.figures()
    {
        let name = made.chart.figure_name(first).to_owned();
        let of_label = made.labels.get(first.1).filter(|_| {
            let label = made.chart.labels.get(first.1);
            made.chart.series[first.0].values.len() > 1 && label.is_some_and(|own| *own == name)
        });
        made.title = of_label.unwrap_or(&made.series[first.0].name).clone();
        made.chart.title = Some(name).filter(|name| !name.is_empty());
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use sheet_format::TabFile;
    use slide_format::Deck;

    use super::*;
    use crate::windows::{ENGLISH, made};

    fn chart_of(source: &str, window: &str) -> Chart {
        let book = Book::open(&[TabFile {
            file: "Sheet 1.fsheet".into(),
            name: "Sheet 1".into(),
            text: source.into(),
            ..TabFile::default()
        }]);
        let deck = Deck::parse(&format!("::: slide\n{window}\n:::\n"));
        let thing = &deck.slides().next().unwrap().root.things[0];
        let made = made(&book, thing, ENGLISH);
        made.unwrap_or_else(|why| panic!("{window}: {why}"))
            .unwrap()
            .chart
    }

    #[test]
    fn a_big_number_is_the_first_one_with_what_it_is_compared_with() {
        let source = "::: grid Plan {rows=4 columns=3}\n| Fees | 184 | 164\n| 7\n| This year | Last year\n| 5 | 4\n:::\n\n::: table Fees\nClient\nYear {number}\nAmount {number}\n\n| Alder | 2025 | 70\n| Birch | 2026 | 66\n:::\n\n::: report Two\nselect sum(Amount) as Now, sum(Year) as Was from Fees\n:::\n\n::: report Years\nselect Year, sum(Amount) as Amount from Fees group by Year order by Year desc\n:::\n\n::: report One year\nselect Year, sum(Amount) as Amount from Fees where Year = 2026 group by Year\n:::\n\n::: report Nothing\nselect sum(Amount) as Now, 5 as Was from Fees where Year = 1\n:::\n";
        let figures = |from: &str| {
            let chart = chart_of(source, &format!("[window {from}] {{show=number}}"));
            let figures = chart.figures().into_iter().flatten();
            let figures = figures.map(|(series, at)| {
                let name = chart.figure_name((series, at)).to_owned();
                (name, chart.series[series].values[at])
            });
            (chart.title.clone(), figures.collect::<Vec<_>>())
        };
        let is = |title: &str, all: &[(&str, Option<f64>)]| {
            let all = all.iter().map(|(name, value)| ((*name).to_owned(), *value));
            (
                Some(title.to_owned()).filter(|title| !title.is_empty()),
                all.collect::<Vec<_>>(),
            )
        };
        assert_eq!(figures("Plan!A2"), is("", &[("", Some(7.))]));
        assert_eq!(figures("Plan!A1:B1"), is("Fees", &[("Fees", Some(184.))]));
        // With cells beside them that are still empty.
        assert_eq!(figures("Plan!A3:C4"), figures("Plan!A3:B4"));
        assert_eq!(
            figures("Plan!A1:C1"),
            is("Fees", &[("Fees", Some(184.)), ("", Some(164.))])
        );
        assert_eq!(
            figures("Plan!A3:B4"),
            is(
                "This year",
                &[("This year", Some(5.)), ("Last year", Some(4.))]
            )
        );
        assert_eq!(
            figures("Two"),
            is("Now", &[("Now", Some(136.)), ("Was", Some(4051.))])
        );
        // What a report groups by names them, also when it finds only one.
        assert_eq!(
            figures("Years"),
            is("2026", &[("2026", Some(66.)), ("2025", Some(70.))])
        );
        assert_eq!(figures("One year").1[0].1, Some(66.));
        // The second one never takes the place of the first.
        assert_eq!(
            figures("Nothing"),
            is("Now", &[("Now", None), ("Was", Some(5.))])
        );
        let apart = chart_of(
            source,
            "[window] {show=number title=\"\"}\n  [series Plan!B1] {name=Now}\n  [series Plan!A4] {name=Was}",
        );
        assert_eq!(apart.title, None);
        assert_eq!(apart.figure_name((1, 0)), "Was");
    }

    #[test]
    fn a_timeline_finds_its_words_and_its_days() {
        let source = "::: table Steps\nNo {number}\nDue {date}\nStep\nUntil {date}\nPaid {date}\n\n| 1 | 2027-01-11 | Draft | 2027-02-05 | 2027-03-01\n| 2 | 2027-02-19 | Signing | |\n:::\n";
        let chart = chart_of(source, "[window Steps] {show=timeline}");
        assert_eq!(chart.labels, ["Draft", "Signing"]);
        let names: Vec<_> = chart.series.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["Due", "Until"]);
        assert_eq!(chart.series[1].values, [Some(46_423.), None]);
        assert!(chart.today.is_some());
        let chosen = "[window Steps] {show=timeline columns=\"Step, Paid\"}";
        assert_eq!(chart_of(source, chosen).series.len(), 1);
    }

    #[test]
    fn a_series_is_the_same_with_its_name_and_without_it() {
        let grid = "::: grid Sales {rows=3 columns=4}\n\n| Month | 2025 | 2026 | Plan\n| May | 1 | 2 | 3\n| June | 4 | 5 | 6\n:::\n";
        let book = Book::open(&[TabFile {
            file: "Sheet 1.fsheet".into(),
            name: "Sheet 1".into(),
            text: grid.into(),
            ..TabFile::default()
        }]);
        let drawn = |window: &str, series: &str| {
            let deck = format!(
                "::: slide\n[window Sales!{window}] {{show=column}}\n  [series Sales!{series}] {{color=red}}\n:::\n"
            );
            let deck = Deck::parse(&deck);
            let thing = &deck.slides().next().unwrap().root.things[0];
            let chart = made(&book, thing, ENGLISH).unwrap().unwrap().chart;
            let series = chart.series.into_iter();
            series
                .map(|one| (one.name, one.values, one.look.color.is_some()))
                .collect::<Vec<_>>()
        };
        let two = drawn("A1:C3", "B2:B3");
        assert_eq!(two.len(), 2, "{two:?}");
        assert_eq!(two[0], ("2025".into(), vec![Some(1.), Some(4.)], true));
        assert_eq!(drawn("A1:C3", "B1:B3"), two);
        // One that the window does not show.
        let more = drawn("A1:C3", "D1:D3");
        assert_eq!(more[2], ("Plan".into(), vec![Some(3.), Some(6.)], true));
    }
}
