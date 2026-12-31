//! Looks that depend on a value, and links.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::RangeInclusive,
    sync::Arc,
};

use folio_format::{TextColor, is_dark};
use ironcalc_base::{
    Sparkline, Verdict, interpolate_color,
    types::{ArrayKind, Cell, Link, StoredFormula},
};
use sheet_format::{
    self as format, Area, Attribute, Cells, ColorScale, Icon, Input, Look, MAX_COLUMNS, MAX_ROWS,
    Scale, column_name, is_address, is_with_condition, rectangles, why_unknown_when,
};

use crate::{
    book::{Book, Result, stored_text},
    check::Trouble,
    doc::{ColumnRule, Doc, Id, Item, Kind, Rule, Section},
    formula::{Part, Piece, part, pieces, quote, unquote},
    words::{At, Words, area_of, column_in_formula},
};

/// What a look with a condition is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Of {
    /// Of a grid.
    Cells(Area),
    /// A column of a table or a report.
    Column(String),
    /// Every column of a table or a report.
    Record,
}

/// A look that depends on a value: with a condition, or colours from the lowest
/// value to the highest.
#[derive(Clone, Debug, PartialEq)]
pub struct Conditional {
    pub of: Of,
    pub look: Look,
    /// Written for the first cell, or for each record. A scale has none.
    pub when: Option<String>,
}

/// The looks that cells have because of their values now.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Marks {
    looks: Vec<Arc<Look>>,
    /// By the place in `looks`.
    cells: HashMap<(Id, u32, u32), u32>,
    /// The conditions that do not say yes or no: the first cell, what they
    /// give there, and in how many more.
    pub problems: HashMap<Item, (Cells, Verdict, usize)>,
    signs: HashMap<(Id, u32, u32), Sign>,
    /// The rows that a condition leaves out.
    hidden: HashMap<Id, BTreeSet<u32>>,
    /// And the records that it leaves in a table with bands, in their order.
    seen: HashMap<Id, Vec<u32>>,
}

/// What a cell shows beside its number, or behind it.
#[derive(Clone, Debug, PartialEq)]
pub enum Sign {
    /// From where to where it goes, of the width of the cell.
    Bar {
        color: Arc<str>,
        from: f32,
        to: f32,
    },
    Icon(Icon, &'static str),
}

/// Which place each cell of one section has in the looks.
type Places = BTreeMap<(u32, u32), u32>;

impl Marks {
    fn number(&mut self, known: &mut HashMap<Look, u32>, look: Look) -> u32 {
        *known.entry(look).or_insert_with_key(|look| {
            self.looks.push(Arc::new(look.clone()));
            self.looks.len() as u32 - 1
        })
    }

    pub fn look(&self, id: Id, row: u32, column: u32) -> Option<&Arc<Look>> {
        let place = self.cells.get(&(id, row, column))?;
        self.looks.get(*place as usize)
    }
}

/// Where the values of a scale have each of its colours.
fn thresholds(scale: &ColorScale, values: &[f64]) -> Option<Vec<f64>> {
    let (first, last) = (*values.first()?, *values.last()?);
    let count = scale.colors.len();
    let places = scale.colors.iter().enumerate();
    let places = places.map(|(index, (_, place))| match place {
        Some(place) => place.number(first, last),
        None if index == 0 => first,
        None if index + 1 == count => last,
        None => {
            let half = values.len() / 2;
            match values.len() % 2 {
                0 => (values[half - 1] + values[half]) / 2.,
                _ => values[half],
            }
        }
    });
    Some(places.collect())
}

/// The bars or the icons of some numbers, whose values are in order.
fn signs(
    scale: &Scale,
    values: &[f64],
    numbers: Vec<((u32, u32), f64)>,
) -> impl Iterator<Item = ((u32, u32), Sign)> {
    /// Numbers under zero, as Excel has them.
    const UNDER: &str = "#f8696b";
    let lowest = values.first().copied().unwrap_or(0.);
    let highest = values.last().copied().unwrap_or(0.);
    let mut icons = Vec::new();
    let mut places = Vec::new();
    let mut bar = None;
    match scale {
        Scale::Colors(_) => {}
        Scale::Icons(set) => {
            icons = set.icons().unwrap_or_default();
            let from = set.places().into_iter();
            places = from.map(|place| place.number(lowest, highest)).collect();
        }
        Scale::Bar(of) => {
            let [from, to] = of.ends;
            let from = from.map_or(lowest.min(0.), |place| place.number(lowest, highest));
            let to = to.map_or(highest.max(0.), |place| place.number(lowest, highest));
            let colors: [Arc<str>; 2] = [of.color.as_str().into(), UNDER.into()];
            bar = (from < to).then_some((from, to, colors));
        }
    }
    numbers.into_iter().filter_map(move |(cell, number)| {
        if let Some((from, to, [color, under])) = &bar {
            let at = |number: f64| ((number.clamp(*from, *to) - from) / (to - from)) as f32;
            let (zero, end) = (at(0.), at(number));
            let color = if number < 0. { under } else { color };
            let sign = Sign::Bar {
                color: Arc::clone(color),
                from: zero.min(end),
                to: zero.max(end),
            };
            return (zero != end).then_some((cell, sign));
        }
        let passed = places.iter().filter(|place| number >= **place).count();
        let (icon, color) = icons.get(passed)?;
        Some((cell, Sign::Icon(*icon, color)))
    })
}

/// How the names of the columns of a table look with this color behind them.
pub fn look_of_head(fill: &str) -> Look {
    let mut look = Look::default();
    look.set(Attribute::Fill, fill);
    if TextColor::read(fill).is_some_and(|fill| is_dark(fill.rgb())) {
        look.set(Attribute::Color, "#ffffff");
    }
    look
}

impl Book {
    // What cells look like -------------------------------------------------------

    /// Finds the looks that depend on the values as they are now.
    pub(crate) fn mark(&mut self) {
        let doc = Arc::clone(&self.doc);
        let mut marks = Marks::default();
        let mut known: HashMap<Look, u32> = HashMap::new();
        for section in doc.sections() {
            let places = self.places_of_looks(section, &mut marks, &mut known);
            let places = places.into_iter();
            marks
                .cells
                .extend(places.map(|((row, column), place)| ((section.id, row, column), place)));
        }
        for (id, hidden) in &marks.hidden {
            let table = doc.section(*id).and_then(Section::table);
            if let Some(table) = table.filter(|table| table.look.get(Attribute::Bands).is_some()) {
                let rows = (2..=table.records + 1).filter(|row| !hidden.contains(row));
                marks.seen.insert(*id, rows.collect());
            }
        }
        self.marks = Arc::new(marks);
    }

    fn places_of_looks(
        &mut self,
        section: &Section,
        marks: &mut Marks,
        known: &mut HashMap<Look, u32>,
    ) -> Places {
        let id = section.id;
        let (rows, columns) = section.size();
        let mut places = Places::new();
        for (areas, scale) in self.scales(section) {
            let Some(scale) = Scale::parse(&scale) else {
                continue;
            };
            let cells = areas.iter().flat_map(|cells| cells.iter());
            let numbers = cells.filter_map(|(row, column)| match self.value(id, row, column) {
                Input::Number(number, _) => Some(((row, column), number)),
                _ => None,
            });
            let numbers: Vec<_> = numbers.collect();
            let mut values: Vec<f64> = numbers.iter().map(|(_, number)| *number).collect();
            values.sort_by(f64::total_cmp);
            let scale = match scale {
                Scale::Colors(scale) => scale,
                scale => {
                    let signs = signs(&scale, &values, numbers);
                    let signs = signs.map(|((row, column), sign)| ((id, row, column), sign));
                    marks.signs.extend(signs);
                    continue;
                }
            };
            let Some(at) = thresholds(&scale, &values) else {
                continue;
            };
            let colors: Vec<String> = scale.colors.into_iter().map(|(color, _)| color).collect();
            let mut same: HashMap<String, u32> = HashMap::new();
            for (cell, number) in numbers {
                let color = interpolate_color(number, &at, &colors);
                let place = same.entry(color).or_insert_with_key(|color| {
                    let mut look = Look::default();
                    look.set(Attribute::Fill, color);
                    marks.number(known, look)
                });
                places.insert(cell, *place);
            }
        }
        let sheet = self.sheet(id);
        for (cells, mut look, item, formula) in self.conditions(section) {
            // The formula of a record is about all of its columns, and so is one that hides a row.
            let hides = look.remove(Attribute::Hidden).as_deref() == Some("yes");
            let is_grid = section.grid().is_some() && !hides;
            let Some(there) = cells.within(rows, columns) else {
                continue;
            };
            let first = match cells {
                Area::Cells(cells) => (cells.row, cells.column),
                Area::Columns { first, .. } => (1, first),
                Area::Rows { first, .. } => (first, 1),
            };
            let asked = Cells {
                last_column: if is_grid {
                    there.last_column
                } else {
                    there.column
                },
                ..there
            };
            let of_engine = |(row, column): (u32, u32)| (row as i32, column as i32);
            let verdicts = self.model.evaluate_in_cells(
                sheet,
                &formula,
                of_engine(first),
                asked.iter().map(of_engine),
            );
            let verdicts = verdicts.expect("every section has a sheet");
            let mut both: HashMap<Option<u32>, u32> = HashMap::new();
            for ((row, column), verdict) in asked.iter().zip(verdicts) {
                match verdict {
                    Verdict::Is(false) => continue,
                    Verdict::Is(true) => {}
                    // Its cells show the error already.
                    Verdict::Error(_) if self.has_error(id, asked, row, column) => continue,
                    verdict => {
                        let there = Cells::cell(row, column);
                        let problem = marks.problems.entry(item);
                        problem
                            .and_modify(|(_, _, more)| *more += 1)
                            .or_insert((there, verdict, 0));
                        continue;
                    }
                }
                if hides {
                    marks.hidden.entry(id).or_default().insert(row);
                }
                if look.is_empty() {
                    continue;
                }
                let across = if is_grid {
                    column..=column
                } else {
                    there.column..=there.last_column
                };
                for column in across {
                    let before = places.get(&(row, column)).copied();
                    let place = both.entry(before).or_insert_with(|| {
                        let mut whole = before
                            .map(|before| Look::clone(&marks.looks[before as usize]))
                            .unwrap_or_default();
                        whole.extend(&look);
                        whole.take_unknown();
                        marks.number(known, whole)
                    });
                    places.insert((row, column), *place);
                }
            }
        }
        places
    }

    /// Whether a cell shows an error, or another one of its record.
    fn has_error(&self, id: Id, cells: Cells, row: u32, column: u32) -> bool {
        let is_error = |column| matches!(self.value(id, row, column), Input::Error(_));
        is_error(column) || (cells.column..=cells.last_column).any(is_error)
    }

    /// The scales of a section, with their cells. Those of the values that went
    /// across have one for all of the columns that they became.
    pub(crate) fn scales(&self, section: &Section) -> Vec<(Vec<Cells>, String)> {
        let (rows, columns) = section.size();
        if let Some(grid) = section.grid() {
            let scales = grid.scales.iter();
            let scales = scales.filter_map(|(item, scale)| {
                let area = area_of(&self.item(*item))?;
                Some((vec![area.within(rows, columns)?], scale.clone()))
            });
            return scales.collect();
        }
        if rows < 2 {
            return Vec::new();
        }
        let mut of_values = (Vec::new(), String::new());
        let mut scales = Vec::new();
        for (column, there) in (1u32..).zip(section.columns()) {
            let Some(scale) = there.look.get(Attribute::Scale) else {
                continue;
            };
            let cells = records(column..=column, rows);
            let report = section.report();
            match report.is_some_and(|report| report.shares_scale(column as usize - 1)) {
                true => {
                    of_values.0.push(cells);
                    of_values.1 = scale.into();
                }
                false => scales.push((vec![cells], scale.into())),
            }
        }
        scales.push(of_values);
        scales
    }

    /// The looks with a condition, with the formula as the engine has it for the
    /// first of the cells.
    pub(crate) fn conditions(&self, section: &Section) -> Vec<(Area, Look, Item, String)> {
        let (rows, columns) = section.size();
        if let Some(grid) = section.grid() {
            let rules = grid.rules.iter().filter_map(|rule| {
                let area = area_of(&self.item(rule.of))?;
                Some((area, rule.look.clone(), rule.when, self.item(rule.when)))
            });
            return rules.collect();
        }
        if rows < 2 || columns == 0 {
            return Vec::new();
        }
        let place = |key| {
            let mut all = section.columns().iter();
            Some(all.position(|column| column.key == key)? as u32 + 1)
        };
        let left = section.report().and_then(|report| report.turned.as_ref());
        let left = left.map(|(left, _)| *left as u32);
        let mut all = Vec::new();
        for rule in section.column_rules() {
            for across in columns_of(section, rule.of.as_deref()) {
                // What the values are called is the value of this column.
                let own = left.filter(|left| rule.of.is_some() && across.start() > left);
                let own = own.map(|_| *across.start());
                let place = |key| if key == 0 { own } else { place(key) };
                let formula = Words::for_first_record(&self.item(rule.when), section.id, place);
                let area = Area::Cells(records(across, rows));
                all.push((area, rule.look.clone(), rule.when, formula));
            }
        }
        all
    }

    /// The rows that a condition leaves out now, as a filter does.
    pub fn rows_left_out(&self, id: Id) -> &BTreeSet<u32> {
        static NONE: BTreeSet<u32> = BTreeSet::new();
        self.marks.hidden.get(&id).unwrap_or(&NONE)
    }

    /// Tells the engine which rows are left out, which its subtotals leave out too. Says whether
    /// some of them can be others now.
    pub(crate) fn leave_rows_out(&mut self) -> bool {
        let marks = Arc::clone(&self.marks);
        let mut is_new = false;
        for index in 0..self.doc.sections().count() {
            let id = self.doc.sections().nth(index).expect("it is there").id;
            let hidden = marks.hidden.get(&id).into_iter().flatten();
            let hidden: BTreeSet<i32> = hidden.map(|row| *row as i32).collect();
            let sheet = self.sheet(id) as usize;
            if self.model.workbook.worksheets[sheet].filtered_rows != hidden {
                self.model.workbook.worksheets[sheet].filtered_rows = hidden;
                is_new = true;
            }
        }
        is_new && self.model.has_subtotals()
    }

    /// The bar or the icon that a cell has because of its number.
    pub fn sign(&self, id: Id, row: u32, column: u32) -> Option<&Sign> {
        self.marks.signs.get(&(id, row, column))
    }

    /// The chart that a cell shows in place of its text.
    pub fn sparkline(&self, id: Id, row: u32, column: u32) -> Option<&Sparkline> {
        self.model
            .sparkline(self.sheet(id), row as i32, column as i32)
    }

    /// The look that a cell has over its own: that of its table, and because of a value.
    pub fn look_over(&self, id: Id, row: u32, column: u32) -> Option<Arc<Look>> {
        let by_value = self.marks.look(id, row, column);
        let Some(fill) = self.table_fill(id, row, column) else {
            return by_value.map(Arc::clone);
        };
        let mut look = Look::default();
        match row {
            1 => look = look_of_head(fill),
            _ => look.set(Attribute::Fill, fill),
        }
        if let Some(by_value) = by_value {
            look.extend(by_value);
        }
        Some(Arc::new(look))
    }

    /// What a table has behind this cell, if the column says nothing else of its records.
    fn table_fill(&self, id: Id, row: u32, column: u32) -> Option<&str> {
        let table = self.section(id).ok()?.table()?;
        if row == 1 {
            return table.look.get(Attribute::Head);
        }
        let bands = table.look.get(Attribute::Bands)?;
        let own = table.columns.get(column as usize - 1)?;
        if row > table.records + 1 || own.look.get(Attribute::Fill).is_some() {
            return None;
        }
        // One sees every second one, also when a filter leaves some out.
        let before = match self.marks.hidden.get(&id) {
            Some(_) => self.marks.seen.get(&id)?.binary_search(&row).ok()?,
            None => row as usize - 2,
        };
        (before % 2 == 1).then_some(bands)
    }

    /// What is wrong with the conditions and the links of a section.
    pub(crate) fn rule_troubles(
        &self,
        section: &Section,
        words: &Words,
    ) -> Vec<(Trouble, Option<Cells>, String)> {
        let id = section.id;
        let (rows, columns) = section.size();
        let mut all = Vec::new();
        let mut of_rule = |when: Item, look: &Look, cells: Option<Cells>| {
            for word in look.unknown() {
                all.push((Trouble::Unknown, cells, why_unknown_when(word)));
            }
            let Some((first, verdict, more)) = self.marks.problems.get(&when) else {
                return;
            };
            let text = words.external(&self.item(when), At::Item(id));
            let more = match more {
                0 => String::new(),
                more => format!(", and in {more} more"),
            };
            let message = match verdict {
                Verdict::Error(error) => {
                    let error = error.to_string();
                    let why = self.why(&text, id, &error);
                    format!("{error} from the condition {text}{why}{more}")
                }
                _ => format!("the condition {text} gives neither yes nor no{more}"),
            };
            all.push((Trouble::Error, Some(*first), message));
        };
        if let Some(grid) = section.grid() {
            for rule in &grid.rules {
                let area = area_of(&self.item(rule.of));
                let cells = area.and_then(|area| area.within(rows, columns));
                of_rule(rule.when, &rule.look, cells);
            }
        }
        let mut missing = Vec::new();
        for rule in section.column_rules() {
            let of = columns_of(section, rule.of.as_deref());
            let cells = match (&rule.of, of.first()) {
                (Some(_), Some(first)) => Some(Cells::cell(1, *first.start())),
                (Some(name), None) if !section.report().is_some_and(|r| r.is_value(name)) => {
                    missing.push(name);
                    continue;
                }
                _ => None,
            };
            of_rule(rule.when, &rule.look, cells);
        }
        // A report without an answer has no columns at all.
        for name in missing.into_iter().filter(|_| columns > 0) {
            let message = format!("there is no column `{name}` for its look");
            all.push((Trouble::Unknown, None, message));
        }
        // The links to sections, each name once.
        let mut links: BTreeMap<String, Cells> = BTreeMap::new();
        for ((row, column), link) in &self.worksheet(id).links {
            let at = Cells::cell(*row as u32, *column as u32);
            let first = links.entry(link_text(link)).or_insert(at);
            if (at.row, at.column) < (first.row, first.column) {
                *first = at;
            }
        }
        for (index, column) in (1u32..).zip(section.columns()) {
            if let Some(link) = column.look.get(Attribute::Link) {
                links.entry(link.into()).or_insert(Cells::cell(1, index));
            }
        }
        for (link, at) in links {
            if let Some(name) = link.strip_prefix('#')
                && self.doc.named(name).is_none()
            {
                let message = format!("the link leads to `{name}`, and there is no such section");
                all.push((Trouble::Unknown, Some(at), message));
            }
        }
        all
    }

    // Changing them ---------------------------------------------------------------

    pub(crate) fn area_rule(&mut self, id: Id, area: Area, look: Look, when: &str) -> Rule<Item> {
        let name = self.section(id).map(|section| section.name.clone());
        let of = self.area_item(&name.unwrap_or_default(), area);
        let when = self.rule_item(id, when);
        Rule { of, look, when }
    }

    pub(crate) fn rule_item(&mut self, id: Id, when: &str) -> Item {
        let words = Words::new(&self.doc);
        let when = when.trim().trim_start_matches('=');
        let when = self.internal(&words, when, At::Item(id));
        self.add_item(&when, false)
    }

    pub(crate) fn add_column_rules(&mut self, id: Id, rules: Vec<format::Rule<Option<String>>>) {
        let rules: Vec<ColumnRule> = rules
            .into_iter()
            .map(|rule| ColumnRule {
                of: rule.of,
                look: rule.look,
                when: self.rule_item(id, &rule.when),
            })
            .collect();
        if rules.is_empty() {
            return;
        }
        if let Some(there) = self.rules_of_columns(id) {
            there.extend(rules);
        }
    }

    pub(crate) fn write_column_rules(
        &self,
        section: &Section,
        words: &Words,
    ) -> Vec<format::Rule<Option<String>>> {
        let rules = section.column_rules().iter();
        rules
            .map(|rule| format::Rule {
                of: rule.of.clone(),
                look: rule.look.clone(),
                when: words.external(&self.item(rule.when), At::Item(section.id)),
            })
            .collect()
    }

    /// The looks of a section that depend on a value: the scales, and then those
    /// with a condition. A later one wins.
    pub fn conditionals(&self, id: Id) -> Vec<Conditional> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        let words = Words::new(&self.doc);
        let when = |item: Item| Some(words.external(&self.item(item), At::Item(id)));
        let scale = |of: Of, scale: &str| {
            let mut look = Look::default();
            look.set(Attribute::Scale, scale);
            let when = None;
            Conditional { of, look, when }
        };
        if let Some(grid) = section.grid() {
            let area = |item: Item| Some(Of::Cells(area_of(&self.item(item))?));
            let scales = grid.scales.iter();
            let scales = scales.filter_map(|(item, value)| Some(scale(area(*item)?, value)));
            let rules = grid.rules.iter().filter_map(|rule| {
                Some(Conditional {
                    of: area(rule.of)?,
                    look: rule.look.clone(),
                    when: when(rule.when),
                })
            });
            return scales.chain(rules).collect();
        }
        // Those of a report as they are written, also of a column that is not
        // there now, and of all that came from values together.
        let looks: Vec<(String, Look)> = match section.report() {
            Some(report) => report.looks_in_order(),
            None => {
                let columns = section.columns().iter();
                let named = columns.map(|column| (column.name.clone(), column.look.clone()));
                named.collect()
            }
        };
        let scales = looks.into_iter().filter_map(|(name, look)| {
            let value = look.get(Attribute::Scale)?;
            (value != Attribute::Scale.default()).then(|| scale(Of::Column(name), value))
        });
        let rules = section.column_rules().iter().map(|rule| Conditional {
            of: rule.of.clone().map_or(Of::Record, Of::Column),
            look: rule.look.clone(),
            when: when(rule.when),
        });
        scales.chain(rules).collect()
    }

    /// The same with the cells that each is about now. One for the values that
    /// went across is there for each column that they became, and its condition
    /// calls the values by the name of the column.
    pub fn placed_conditionals(&self, id: Id) -> Vec<(Vec<Cells>, Conditional)> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        let rows = section.size().0.max(2);
        let report = section.report();
        let mut all = Vec::new();
        for conditional in self.conditionals(id) {
            let name = match &conditional.of {
                Of::Cells(area) => {
                    let cells = area.within(MAX_ROWS, MAX_COLUMNS);
                    all.extend(cells.map(|cells| (vec![cells], conditional)));
                    continue;
                }
                Of::Column(name) => Some(name.as_str()),
                Of::Record => None,
            };
            let places = columns_of(section, name).into_iter();
            let mut places = places.filter(|across| !across.is_empty());
            let value = report.and_then(|report| report.turned.as_ref());
            let Some(when) = &conditional.when else {
                let is_value = report.zip(name).is_some_and(|(r, name)| r.is_value(name));
                let shares = |column: u32| {
                    !is_value || report.is_some_and(|r| r.shares_scale(column as usize - 1))
                };
                let cells = places.filter(|across| shares(*across.start()));
                let cells: Vec<Cells> = cells.map(|across| records(across, rows)).collect();
                if !cells.is_empty() {
                    all.push((cells, conditional));
                }
                continue;
            };
            for across in &mut places {
                let mut there = conditional.clone();
                if let Some((left, value)) = value
                    && name.is_some()
                    && *across.start() > *left as u32
                {
                    let own = &section.columns()[*across.start() as usize - 1].name;
                    there.when = Some(renamed(when, value, own));
                }
                all.push((vec![records(across, rows)], there));
            }
        }
        all
    }

    /// Puts these in the place of all the looks that depend on a value.
    pub fn set_conditionals(&mut self, id: Id, all: &[Conditional]) -> Result<()> {
        let section = self.section(id)?.clone();
        let name = section.name.clone();
        let is_grid = section.grid().is_some();
        let mut scales = Vec::new();
        let mut rules = Vec::new();
        for conditional in all {
            let Conditional { of, look, when } = conditional;
            match (of, when) {
                (Of::Cells(_), _) if !is_grid => {
                    return Err("say which column, and not which cells".into());
                }
                (Of::Column(_) | Of::Record, _) if is_grid => {
                    return Err("say which cells, and not which column".into());
                }
                (_, Some(when)) if when.trim().trim_start_matches('=').is_empty() => {
                    return Err("a formula is missing".into());
                }
                (_, Some(_)) if look.is_empty() => return Err("the look is missing".into()),
                (_, Some(_)) if !look.iter().all(|(word, _)| is_with_condition(word)) => {
                    return Err(
                        "a condition can change colours, borders, the format and how \
                                letters are, but not the size or the place of a text"
                            .into(),
                    );
                }
                (of, Some(when)) => rules.push((of.clone(), look.clone(), when.clone())),
                (Of::Record, None) => return Err("say which column has the colours".into()),
                (of, None) => {
                    let scale = look
                        .get(Attribute::Scale)
                        .ok_or("the colours are missing")?;
                    scales.push((of.clone(), scale.to_string()));
                }
            }
        }
        if let Some(grid) = section.grid() {
            for item in grid.scales.iter().map(|(item, _)| *item) {
                self.remove_item(item);
            }
            for rule in &grid.rules {
                self.remove_item(rule.of);
                self.remove_item(rule.when);
            }
            let area = |of: Of| match of {
                Of::Cells(area) => area,
                _ => unreachable!("the others were refused"),
            };
            let scales: Vec<_> = scales
                .into_iter()
                .map(|(of, scale)| (self.area_item(&name, area(of)), scale))
                .collect();
            let rules: Vec<_> = rules
                .into_iter()
                .map(|(of, look, when)| self.area_rule(id, area(of), look, &when))
                .collect();
            let grid = self.grid_mut(id)?;
            (grid.scales, grid.rules) = (scales, rules);
            return Ok(());
        }
        let scales = scales.into_iter().filter_map(|(of, scale)| match of {
            Of::Column(name) => Some((name, scale)),
            _ => None,
        });
        let scales: Vec<(String, String)> = scales.collect();
        if section.report().is_some()
            && let Some(section) = self.doc_mut().section_mut(id)
            && let Kind::Report(report) = &mut section.kind
        {
            report.set_scales(&scales);
        }
        let columns = section.table().map_or(&[][..], |table| &table.columns);
        for (index, column) in (1u32..).zip(columns) {
            let new = scales
                .iter()
                .rfind(|(name, _)| name.to_lowercase() == column.name.to_lowercase());
            let mut look = column.look.clone();
            match new {
                Some((_, scale)) => look.set(Attribute::Scale, scale),
                None => _ = look.remove(Attribute::Scale),
            }
            if look != column.look {
                self.change_column(id, index, |column| column.look = look)?;
            }
        }
        for rule in section.column_rules() {
            self.remove_item(rule.when);
        }
        if let Some(there) = self.rules_of_columns(id) {
            there.clear();
        }
        let rules = rules.into_iter().map(|(of, look, when)| format::Rule {
            of: match of {
                Of::Column(name) => Some(name),
                _ => None,
            },
            look,
            when,
        });
        self.add_column_rules(id, rules.collect());
        Ok(())
    }

    /// Puts looks that depend on a value, which were for cells around the source, on others, of
    /// which there can be several times as many. Those that are there stay.
    pub(crate) fn paste_rules(
        &mut self,
        rules: &[(Cells, Conditional)],
        source: Cells,
        (to, target): (Id, Cells),
    ) -> Result<()> {
        let size = |cells: Cells| {
            (
                cells.last_row - cells.row + 1,
                cells.last_column - cells.column + 1,
            )
        };
        let (height, width) = size(source);
        // Where a part of the source goes. One that is as long or as wide as all
        // of it goes on in the next copy.
        let copies = |part: Cells| {
            let copies = |first: u32, last: u32, length: u32, start: u32, end: u32| {
                if last - first + 1 == length {
                    return vec![(start, end)];
                }
                let starts = (start..=end).step_by(length as usize);
                let ends = starts.map(|start| (start + first, start + last));
                ends.filter(|(_, last)| *last <= end).collect()
            };
            let down = copies(
                part.row - source.row,
                part.last_row - source.row,
                height,
                target.row,
                target.last_row,
            );
            let across = copies(
                part.column - source.column,
                part.last_column - source.column,
                width,
                target.column,
                target.last_column,
            );
            let mut all = Vec::new();
            for (row, last_row) in &down {
                all.extend(across.iter().map(|(column, last_column)| Cells {
                    row: *row,
                    column: *column,
                    last_row: *last_row,
                    last_column: *last_column,
                }));
            }
            all
        };
        let mut new = self.conditionals(to);
        let (grid_rows, grid_columns) = self.section(to)?.size();
        for (there, conditional) in rules {
            let there = *there;
            let part = source.common(&there).filter(|part| {
                // The colours depend on all of the cells.
                conditional.when.is_some() || *part == there
            });
            let Some(part) = part else { continue };
            for cells in copies(part) {
                let when = conditional.when.as_ref();
                let when = when.map(|when| formula_at(when, there, cells));
                let mut is_there = false;
                for other in &mut new {
                    let Of::Cells(area) = other.of else { continue };
                    let Some(others) = area.within(grid_rows, grid_columns) else {
                        continue;
                    };
                    let is_same = other.look == conditional.look
                        && match (&other.when, &when) {
                            (Some(other), Some(when)) => formula_at(other, others, cells) == *when,
                            (None, None) => others == cells,
                            _ => false,
                        };
                    if !is_same {
                        continue;
                    }
                    is_there = others.common(&cells) == Some(cells);
                    if !is_there
                        && matches!(area, Area::Cells(_))
                        && let Some(both) = joined(others, cells)
                    {
                        other.when = other
                            .when
                            .as_ref()
                            .map(|when| formula_at(when, others, both));
                        other.of = Of::Cells(Area::Cells(both));
                        is_there = true;
                    }
                    if is_there {
                        break;
                    }
                }
                if !is_there {
                    new.push(Conditional {
                        of: Of::Cells(Area::Cells(cells)),
                        look: conditional.look.clone(),
                        when,
                    });
                }
            }
        }
        if new != self.conditionals(to) {
            self.set_conditionals(to, &new)?;
        }
        Ok(())
    }

    /// The looks that depend on a value of some cells of a grid, each with all of its cells.
    pub(crate) fn rules_on(&self, id: Id, cells: Cells) -> Vec<(Cells, Conditional)> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        let (rows, columns) = section.size();
        let all = self.conditionals(id).into_iter();
        all.filter_map(|conditional| {
            let Of::Cells(area) = conditional.of else {
                return None;
            };
            let there = area.within(rows, columns)?;
            there.intersects(&cells).then_some((there, conditional))
        })
        .collect()
    }

    /// The rules of the cells that a series goes on from are for the new ones too.
    pub(crate) fn fill_rules(&mut self, id: Id, from: Cells, to: Cells) -> Result<()> {
        let rules = self.rules_on(id, from);
        if rules.is_empty() {
            return Ok(());
        }
        let mut parts = Vec::new();
        if to.row < from.row {
            parts.push(Cells {
                last_row: from.row - 1,
                ..to
            });
        }
        if to.last_row > from.last_row {
            parts.push(Cells {
                row: from.last_row + 1,
                ..to
            });
        }
        if to.column < from.column {
            parts.push(Cells {
                last_column: from.column - 1,
                ..to
            });
        }
        if to.last_column > from.last_column {
            parts.push(Cells {
                column: from.last_column + 1,
                ..to
            });
        }
        for part in parts {
            self.paste_rules(&rules, from, (id, part))?;
        }
        Ok(())
    }

    pub(crate) fn rules_of_columns(&mut self, id: Id) -> Option<&mut Vec<ColumnRule>> {
        self.doc_mut().section_mut(id)?.column_rules_mut()
    }

    /// Takes the conditions away from cells. What is left of an area keeps them.
    pub(crate) fn clear_rules(&mut self, id: Id, cells: Cells) -> Result<()> {
        let (rows, columns) = self.section(id)?.size();
        let old = self.conditionals(id);
        let mut left = Vec::new();
        for conditional in &old {
            let there = match conditional.of {
                Of::Cells(area) => area.within(rows, columns),
                _ => None,
            };
            let Some(there) = there.filter(|there| there.intersects(&cells)) else {
                left.push(conditional.clone());
                continue;
            };
            if there.common(&cells) == Some(there) {
                continue;
            }
            let Some(when) = &conditional.when else {
                // The colours of the others would change.
                left.push(conditional.clone());
                continue;
            };
            let outside = there
                .iter()
                .filter(|(row, column)| !cells.contains(*row, *column));
            let outside: BTreeMap<_, ()> = outside.map(|cell| (cell, ())).collect();
            for (part, ()) in rectangles(outside) {
                left.push(Conditional {
                    of: Of::Cells(Area::Cells(part)),
                    look: conditional.look.clone(),
                    when: Some(formula_at(when, there, part)),
                });
            }
        }
        if left != old {
            self.set_conditionals(id, &left)?;
        }
        Ok(())
    }

    // Following the cells -----------------------------------------------------------

    /// The references of the conditions of a grid that go along with their cells
    /// are set apart, before rows or columns move: the engine would take
    /// them for those of the first cell alone.
    pub(crate) fn hold_rules(&mut self, id: Id, moves_rows: bool) -> Vec<Held> {
        let Some(grid) = self.section(id).ok().and_then(Section::grid).cloned() else {
            return Vec::new();
        };
        let name = self.section(id).map_or(String::new(), |s| s.name.clone());
        let mut held = Vec::new();
        for rule in &grid.rules {
            let Some(area) = area_of(&self.item(rule.of)) else {
                continue;
            };
            let Some(cells) = area.within(MAX_ROWS, MAX_COLUMNS) else {
                continue;
            };
            let mut text = String::new();
            let mut references = Vec::new();
            for piece in pieces(&self.item(rule.when)) {
                let near = match piece {
                    Piece::Reference {
                        sheet: Some(sheet),
                        cells: there,
                    } if unquote(sheet).eq_ignore_ascii_case(&name) => {
                        near(there, cells, moves_rows)
                    }
                    _ => None,
                };
                match near {
                    Some(near) => {
                        text += &format!("_h{}", references.len());
                        references.push(near);
                    }
                    None => text += &piece.to_string(),
                }
            }
            if references.is_empty() {
                continue;
            }
            self.set_item(rule.when, &text, false);
            held.push(Held {
                of: rule.of,
                when: rule.when,
                first: (cells.row, cells.column),
                references,
            });
        }
        held
    }

    /// Puts them back where the cells are now. `moved` says where a row and a
    /// column that do not go along are, as those with a `$`.
    pub(crate) fn release_rules(
        &mut self,
        held: Vec<Held>,
        moved: impl Fn(bool, u32, End) -> Option<u32>,
    ) {
        for held in held {
            let item = self.item(held.of);
            let [
                Piece::Reference {
                    sheet: Some(sheet), ..
                },
            ] = pieces(&item)[..]
            else {
                // Its cells are not there any more, and it goes with them.
                continue;
            };
            let Some(cells) = area_of(&item).and_then(|area| area.within(MAX_ROWS, MAX_COLUMNS))
            else {
                continue;
            };
            let now = (cells.row, cells.column);
            let mut text = String::new();
            for piece in pieces(&self.item(held.when)) {
                let which = match piece {
                    Piece::Name(name) => name
                        .strip_prefix("_h")
                        .and_then(|number| held.references.get(number.parse::<usize>().ok()?)),
                    _ => None,
                };
                match which {
                    Some(corners) => {
                        let (down, right) = between(held.first, now);
                        let there =
                            with_lines(corners, |is_row, (line, is_fixed), end| match is_fixed {
                                true => moved(is_row, line, end),
                                false => further(line, if is_row { down } else { right }, is_row),
                            });
                        text += &format!("{}!", quote(&unquote(sheet)));
                        text += there.as_deref().unwrap_or("#REF!");
                    }
                    None => text += &piece.to_string(),
                }
            }
            self.set_item(held.when, &text, false);
        }
    }

    /// The engine keeps a formula that it cannot read as it is, such as one about a column that
    /// a report does not have now. It follows its cells all the same, like the others.
    pub(crate) fn unread_follow(&mut self, id: Id, moved: impl Fn(bool, u32, End) -> Option<u32>) {
        let sheets = &self.model.workbook.worksheets;
        let is_unread = |formula: &StoredFormula| matches!(formula, StoredFormula::Invalid(_));
        if !sheets
            .iter()
            .any(|sheet| sheet.shared_formulas.iter().any(is_unread))
        {
            return;
        }
        let Some(name) = self.doc.section(id).map(|section| section.name.clone()) else {
            return;
        };
        let mut again = Vec::new();
        for (sheet, worksheet) in sheets.iter().enumerate() {
            let is_own = worksheet.sheet_id == id;
            let new: Vec<Option<String>> = worksheet
                .shared_formulas
                .iter()
                .map(|formula| {
                    let text = is_unread(formula).then(|| stored_text(formula))?;
                    let mut new = String::with_capacity(text.len());
                    for piece in pieces(text) {
                        let there = match piece {
                            Piece::Reference {
                                sheet: Some(sheet),
                                cells,
                            } if unquote(sheet).eq_ignore_ascii_case(&name) => corners(cells),
                            Piece::Reference { sheet: None, cells } if is_own => corners(cells),
                            _ => None,
                        };
                        let (Piece::Reference { sheet, .. }, Some(there)) = (&piece, there) else {
                            new += &piece.to_string();
                            continue;
                        };
                        match followed(&there, &moved, |_, _, _| None) {
                            Some(cells) => {
                                if let Some(sheet) = sheet {
                                    new += &format!("{sheet}!");
                                }
                                new += &cells;
                            }
                            None => new += "#REF!",
                        }
                    }
                    (new != text).then_some(new)
                })
                .collect();
            if new.iter().all(Option::is_none) {
                continue;
            }
            for (row, column, cell) in worksheet.sheet_data.cells() {
                let formula = cell
                    .get_formula()
                    .and_then(|formula| new[formula as usize].clone());
                if let Some(formula) = formula {
                    let size = match *cell {
                        Cell::ArrayFormula {
                            r,
                            kind: ArrayKind::Cse,
                            ..
                        } => Some(r),
                        _ => None,
                    };
                    again.push((sheet as u32, (row, column), formula, cell.get_style(), size));
                }
            }
        }
        for (sheet, (row, column), formula, style, size) in again {
            let put = match size {
                Some((width, height)) => self
                    .model
                    .put_array_formula(sheet, row, column, &formula, style, width, height),
                None => self
                    .model
                    .put_formula(sheet, row, column, &formula, style)
                    .map(|_| ()),
            };
            put.expect("there was a formula in the cell");
        }
    }

    // Links -----------------------------------------------------------------------

    /// Gives a cell of a grid an address to lead to, or takes it away.
    pub(crate) fn put_link(&mut self, id: Id, row: u32, column: u32, link: Option<&str>) {
        let links = &mut self.worksheet_mut(id).links;
        let at = (row as i32, column as i32);
        match link.filter(|link| *link != Attribute::Link.default()) {
            Some(link) => {
                let target = link.into();
                let tooltip = None;
                links.insert(at, Link::External { target, tooltip });
            }
            None => _ = links.remove(&at),
        }
    }

    /// The link that a cell of a grid has as a part of its look.
    pub(crate) fn own_link(&self, id: Id, row: u32, column: u32) -> Option<String> {
        let links = &self.worksheet(id).links;
        links.get(&(row as i32, column as i32)).map(link_text)
    }

    /// Where a cell leads to: an address, or `#` and the name of a section.
    pub fn link(&self, id: Id, row: u32, column: u32) -> Option<String> {
        let section = self.section(id).ok()?;
        if section.grid().is_none() {
            if row < 2 {
                return None;
            }
            let there = section.columns().get(column as usize - 1)?;
            if let Some(link) = there
                .look
                .get(Attribute::Link)
                .filter(|link| *link != "none")
            {
                return Some(link.into());
            }
        } else if let Some(link) = self.own_link(id, row, column) {
            return Some(link);
        }
        // One that `HYPERLINK` gives.
        let at = (row as i32, column as i32);
        if let Some(link) = self.model.formula_link(self.sheet(id), at.0, at.1) {
            let link = link_text(link);
            let is_link = is_address(&link) || link.starts_with('#');
            return is_link.then_some(link);
        }
        match self.value(id, row, column) {
            Input::Text(text) if is_address(&text) => Some(text),
            _ => None,
        }
    }

    /// The links to a section follow its name, and so do the columns that name its records.
    pub(crate) fn rename_links(&mut self, old: &str, new: &str) {
        self.rename_related(old, new);
        let is_old = |link: &str| {
            link.strip_prefix('#')
                .is_some_and(|name| name.to_lowercase() == old.to_lowercase())
        };
        let new = format!("#{new}");
        for sheet in &mut self.model.workbook.worksheets {
            for link in sheet.links.values_mut() {
                if let Link::External { target, .. } = link
                    && is_old(target)
                {
                    target.clone_from(&new);
                }
            }
        }
        let changes = |doc: &Doc| {
            let mut looks = doc.sections().flat_map(Section::looks_with_link);
            looks.any(|look| look.get(Attribute::Link).is_some_and(is_old))
        };
        if !changes(&self.doc) {
            return;
        }
        for section in self.doc_mut().sections_mut() {
            for look in section.looks_mut() {
                if look.get(Attribute::Link).is_some_and(is_old) {
                    look.set(Attribute::Link, &new);
                }
            }
        }
    }
}

/// The columns that a look is about: one by its name, all those that came from
/// values by the name of these, each apart, or without a name the whole record.
fn columns_of(section: &Section, name: Option<&str>) -> Vec<RangeInclusive<u32>> {
    let columns = section.columns();
    let count = columns.len() as u32;
    let Some(name) = name else {
        return std::iter::once(1..=count).collect();
    };
    if let Some(report) = section.report()
        && let Some((left, _)) = report.turned
        && report.is_value(name)
    {
        return (left as u32 + 1..=count)
            .map(|column| column..=column)
            .collect();
    }
    let name = name.to_lowercase();
    let named = (1u32..).zip(columns);
    let named = named.filter(|(_, column)| column.name.to_lowercase() == name);
    named.map(|(column, _)| column..=column).take(1).collect()
}

/// The condition of a record with another name for a column.
pub(crate) fn renamed(when: &str, column: &str, new: &str) -> String {
    let is_it = |name: &str| name.to_lowercase() == column.to_lowercase();
    let pieces = pieces(when).into_iter().map(|piece| match piece {
        Piece::Name(name) if is_it(name) => column_in_formula(new),
        Piece::Column {
            table: None,
            inside,
        } => match part(inside) {
            Some(Part::Column(name) | Part::ThisRecord(name)) if is_it(&name) => {
                column_in_formula(new)
            }
            _ => piece.to_string(),
        },
        piece => piece.to_string(),
    });
    pieces.collect()
}

fn records(across: RangeInclusive<u32>, rows: u32) -> Cells {
    Cells {
        row: 2,
        column: *across.start(),
        last_row: rows,
        last_column: *across.end(),
    }
}

/// Two rectangles that make one.
fn joined(a: Cells, b: Cells) -> Option<Cells> {
    let both = Cells {
        row: a.row.min(b.row),
        column: a.column.min(b.column),
        last_row: a.last_row.max(b.last_row),
        last_column: a.last_column.max(b.last_column),
    };
    let common = a.common(&b).map_or(0, Cells::count);
    (both.count() == a.count() + b.count() - common).then_some(both)
}

pub(crate) fn link_text(link: &Link) -> String {
    match link {
        Link::External { target, .. } => target.clone(),
        Link::Internal { location, .. } => {
            let sheet = location
                .rsplit_once('!')
                .map_or(&**location, |(sheet, _)| sheet);
            format!("#{}", unquote(sheet))
        }
    }
}

/// The condition of some cells while these move, without the references that go
/// along with the cells.
pub(crate) struct Held {
    of: Item,
    when: Item,
    /// Of its cells, before.
    first: (u32, u32),
    /// Their corners.
    references: Vec<Vec<(Line, Line)>>,
}

/// A side of a reference with several cells, where it matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    First,
    Last,
}

impl End {
    pub fn at(is_last: bool) -> Self {
        if is_last { Self::Last } else { Self::First }
    }
}

/// A row or a column of a reference: its number, and whether it has a `$`.
pub(crate) type Line = Option<(u32, bool)>;

/// The corners of `B2`, `$A1:$A2`, `C:C` or `2:$3`.
pub(crate) fn corners(reference: &str) -> Option<Vec<(Line, Line)>> {
    let corner = |text: &str| -> Option<(Line, Line)> {
        let (is_fixed, rest) = match text.strip_prefix('$') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let (letters, digits) = rest.split_at(letters);
        let (is_fixed_row, digits) = match digits.strip_prefix('$') {
            Some(digits) => (true, digits),
            None => (is_fixed && letters.is_empty(), digits),
        };
        let column = match letters {
            "" => None,
            letters => Some((format::column_number(letters)?, is_fixed)),
        };
        let row = match digits {
            "" => None,
            digits => Some((digits.parse().ok()?, is_fixed_row)),
        };
        Some((row, column))
    };
    reference.split(':').map(corner).collect()
}

/// A reference with other lines, or none if there is no such line.
pub(crate) fn with_lines(
    corners: &[(Line, Line)],
    change: impl Fn(bool, (u32, bool), End) -> Option<u32>,
) -> Option<String> {
    let mut written = Vec::new();
    for (index, (row, column)) in corners.iter().enumerate() {
        let end = if index == 0 { End::First } else { End::Last };
        let mut text = String::new();
        for (is_row, line) in [(false, column), (true, row)] {
            let Some((at, is_fixed)) = *line else {
                continue;
            };
            let new = change(is_row, (at, is_fixed), end)?;
            // One cell that was deleted is not another one.
            if corners.len() == 1 && change(is_row, (at, is_fixed), End::Last) != Some(new) {
                return None;
            }
            if is_fixed {
                text.push('$');
            }
            text += &match is_row {
                true => new.to_string(),
                false => column_name(new),
            };
        }
        written.push(text);
    }
    Some(written.join(":"))
}

/// A reference whose lines went elsewhere, or none if they are all gone. `left` says where the
/// first and the last one are of some that are not in the same order.
pub(crate) fn followed(
    corners: &[(Line, Line)],
    moved: impl Fn(bool, u32, End) -> Option<u32>,
    left: impl Fn(bool, u32, u32) -> Option<(u32, u32)>,
) -> Option<String> {
    if let [first, last] = corners {
        // Where the ends of a range changed places it is still the same one, if it did not go.
        let mut sides = [*first, *last];
        for is_row in [true, false] {
            let line = |of: &(Line, Line)| if is_row { of.0 } else { of.1 };
            let (Some(from), Some(to)) = (line(first), line(last)) else {
                continue;
            };
            let (low, high) = (from.0.min(to.0), from.0.max(to.0));
            let start = moved(is_row, low, End::First);
            let is_there = moved(is_row, low, End::Last) == start;
            let now = match start.zip(moved(is_row, high, End::Last)) {
                Some((start, end)) if start <= end => (start, end),
                Some((start, end)) if is_there => (end, start),
                _ => left(is_row, low, high)?,
            };
            let now = if from.0 <= to.0 { now } else { (now.1, now.0) };
            for (side, line) in sides.iter_mut().zip([now.0, now.1]) {
                let there = if is_row { &mut side.0 } else { &mut side.1 };
                *there = there.map(|(_, is_fixed)| (line, is_fixed));
            }
        }
        return with_lines(&sides, |_, (line, _), _| Some(line));
    }
    with_lines(corners, |is_row, (line, _), end| moved(is_row, line, end))
}

/// A line so many lines further.
fn further(line: u32, by: i64, is_row: bool) -> Option<u32> {
    let most = if is_row { MAX_ROWS } else { MAX_COLUMNS };
    let line = u32::try_from(i64::from(line) + by).ok()?;
    (1..=most).contains(&line).then_some(line)
}

/// How far one place is from another, in rows and in columns.
fn between(from: (u32, u32), to: (u32, u32)) -> (i64, i64) {
    (
        i64::from(to.0) - i64::from(from.0),
        i64::from(to.1) - i64::from(from.1),
    )
}

/// The formula of the first of some cells for the first of others, as if it was
/// copied there.
pub fn formula_at(formula: &str, from: Cells, to: Cells) -> String {
    let (down, right) = between((from.row, from.column), (to.row, to.column));
    let mut text = String::with_capacity(formula.len());
    for piece in pieces(formula) {
        let there = match piece {
            Piece::Reference { cells, .. } => corners(cells),
            _ => None,
        };
        let (Piece::Reference { sheet, .. }, Some(corners)) = (&piece, there) else {
            text += &piece.to_string();
            continue;
        };
        if let Some(sheet) = sheet {
            text += sheet;
            text.push('!');
        }
        let moved = with_lines(&corners, |is_row, (line, is_fixed), _| match is_fixed {
            true => Some(line),
            false => further(line, if is_row { down } else { right }, is_row),
        });
        text += moved.as_deref().unwrap_or("#REF!");
    }
    text
}

/// The corners of a reference that goes along with the cells of a condition: it
/// is no farther from the first than the last is.
fn near(reference: &str, cells: Cells, moves_rows: bool) -> Option<Vec<(Line, Line)>> {
    let corners = corners(reference)?;
    let mut goes_along = false;
    for (row, column) in &corners {
        for (line, first, last, counts) in [
            (row, cells.row, cells.last_row, moves_rows),
            (column, cells.column, cells.last_column, !moves_rows),
        ] {
            if let (Some((at, false)), true) = (line, counts) {
                goes_along = true;
                if at.abs_diff(first) > last - first {
                    return None;
                }
            }
        }
    }
    goes_along.then_some(corners)
}

/// Where lines are after some were put in before `at`.
pub(crate) fn inserted(line: u32, at: u32, count: u32) -> Option<u32> {
    Some(if line >= at { line + count } else { line })
}

/// Where lines are after some went away: the end of a range is what is left.
pub(crate) fn deleted(line: u32, at: u32, count: u32, end: End) -> Option<u32> {
    if line < at {
        return Some(line);
    }
    if line >= at + count {
        return Some(line - count);
    }
    match end {
        End::First => Some(at),
        End::Last => (at > 1).then(|| at - 1),
    }
}

impl Section {
    fn looks_with_link(&self) -> Vec<&Look> {
        match &self.kind {
            Kind::Text(_) | Kind::Grid(_) | Kind::Charts(_) | Kind::Buttons(_) => Vec::new(),
            Kind::Table(table) => table.columns.iter().map(|column| &column.look).collect(),
            Kind::Report(report) => {
                // The columns have theirs from these.
                report.looks.iter().map(|(_, look)| look).collect()
            }
        }
    }

    fn looks_mut(&mut self) -> Vec<&mut Look> {
        match &mut self.kind {
            Kind::Text(_) | Kind::Grid(_) | Kind::Charts(_) | Kind::Buttons(_) => Vec::new(),
            Kind::Table(table) => {
                let columns = table.columns.iter_mut();
                columns.map(|column| &mut column.look).collect()
            }
            Kind::Report(report) => {
                let looks = report.looks.iter_mut().map(|(_, look)| look);
                let columns = report.columns.iter_mut().map(|column| &mut column.look);
                looks.chain(columns).collect()
            }
        }
    }
}
