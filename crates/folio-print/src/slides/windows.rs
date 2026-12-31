//! The windows of a slide: a table of the sheet is laid out as any table, and a chart is drawn in
//! the room that it gets.

use std::collections::HashMap;

use folio_format::{Chart, Seen, Shown, ShownBody, ShownLine};
use slide_format::{Id, Kind, Slide, Spot, Target, Thing};

use super::{Inherited, Layout, MUTED, TableGrid, WHITE, paint::HAIRLINE};
use crate::{
    Rect, Resources,
    chart::{Colors, Spot as Number},
    pagination::Content,
    sheets::{items, marks_of},
};

/// What a window shows, and what its sheet calls it.
pub(super) struct Window {
    pub name: String,
    pub seen: Seen,
}

/// A chart in its room, from the corner of the slide.
pub(super) struct Drawn {
    pub items: Vec<(Content, f32, f32)>,
    numbers: Vec<Number>,
}

#[derive(Clone, Copy)]
pub(super) struct ChartLook {
    pub colors: Colors,
    pub text: f32,
}

/// Gives each window that shows cells its rows, as if somebody had written them.
pub(super) fn open(slide: &mut Slide, resources: &dyn Resources) -> HashMap<Id, Window> {
    fn look(thing: &mut Thing, resources: &dyn Resources, all: &mut HashMap<Id, Window>) {
        if let Some(window) = thing.window()
            && let Some(seen) = resources.window(&window)
        {
            if let Ok(shown) = &seen
                && let ShownBody::Table(text) = &shown.body
            {
                thing.kind = Kind::Table;
                thing.lines = text.lines().map(str::to_owned).collect();
            }
            let first = window.series.first().map(|first| first.from.clone());
            let name = match window.from.is_empty() {
                true => first.unwrap_or_default(),
                false => window.from,
            };
            all.insert(thing.id, Window { name, seen });
        }
        // They say something of a chart and have no place of their own.
        thing
            .things
            .retain(|of| !matches!(of.kind, Kind::Series(_)));
        for kid in &mut thing.things {
            look(kid, resources, all);
        }
    }
    let mut all = HashMap::new();
    look(&mut slide.root, resources, &mut all);
    all
}

fn union(a: Rect, b: Rect) -> Rect {
    let (left, top) = (a.left.min(b.left), a.top.min(b.top));
    Rect {
        left,
        top,
        width: (a.left + a.width).max(b.left + b.width) - left,
        height: (a.top + a.height).max(b.top + b.height) - top,
    }
}

/// The only line with this name.
fn named(lines: &[ShownLine], name: &str) -> Option<usize> {
    let same = |line: &ShownLine| line.name.to_lowercase() == name.to_lowercase();
    let mut found = (0..lines.len()).filter(|at| same(&lines[*at]));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

impl<'a> Layout<'a> {
    pub(super) fn shown(&self, id: Id) -> Option<&Shown> {
        self.windows.get(&id)?.seen.as_deref().ok()
    }

    pub(super) fn chart(&self, id: Id) -> Option<&Chart> {
        match &self.shown(id)?.body {
            ShownBody::Chart(chart) => Some(chart),
            ShownBody::Table(_) => None,
        }
    }

    pub(super) fn prepare_chart(&mut self, thing: &Thing, from: Inherited) {
        let ink = from.color.unwrap_or(match from.on_dark {
            true => WHITE,
            false => self.style.ink,
        });
        let muted = from
            .color
            .unwrap_or(if from.on_dark { WHITE } else { MUTED });
        let colors = Colors {
            ink,
            muted,
            border: if from.on_dark { MUTED } else { HAIRLINE },
            paper: from.ground,
            is_dark: from.on_dark,
            // On a ground of the same colour nobody would see it.
            accent: (!from.on_dark && !self.is_over).then_some(self.style.accent),
        };
        let text = from.text.unwrap_or(self.style.text * 0.86);
        self.chart_looks
            .insert(thing.id, ChartLook { colors, text });
    }

    /// The title above a chart says what the one in it would.
    pub(super) fn chart_to_draw(&self, thing: &Thing) -> Option<Chart> {
        let mut chart = self.chart(thing.id)?.clone();
        if thing.attributes.has("title") {
            chart.title = None;
        }
        Some(chart)
    }

    pub(super) fn draw_chart(&mut self, thing: &Thing, room: Rect) {
        let Some(chart) = self.chart_to_draw(thing) else {
            return;
        };
        let ChartLook { colors, text } = self.chart_looks[&thing.id];
        let family = self.style.font.family();
        let marks = marks_of(
            &chart,
            family,
            (room.width, room.height),
            text / 11.,
            colors,
            self.shaper,
            &mut self.diagnostics,
        );
        let items = items(&marks.marks, family, self.shaper, &mut self.diagnostics);
        let items = items.into_iter();
        let drawn = Drawn {
            items: items
                .map(|(content, x, y)| (content, room.left + x, room.top + y))
                .collect(),
            numbers: marks
                .spots
                .into_iter()
                .map(|number| Number {
                    rect: Rect {
                        left: room.left + number.rect.left,
                        top: room.top + number.rect.top,
                        ..number.rect
                    },
                    ..number
                })
                .collect(),
        };
        self.charts.insert(thing.id, drawn);
    }

    /// Where something of a sheet is that a mark points at.
    pub(super) fn target_in(&self, id: Id, shown: &Shown, on: &str) -> Option<Rect> {
        if let Some(drawn) = self.charts.get(&id) {
            return self.over(shown, on, |row, column| {
                let numbers = drawn.numbers.iter().filter(|number| {
                    row.is_none_or(|row| number.at == row)
                        && column.is_none_or(|column| number.series == column)
                });
                numbers.map(|number| number.rect).reduce(union)
            });
        }
        let table = self.tables.get(&id)?;
        if shown.is_grid {
            return table.cells(on, |first, last, is_column| {
                let lines = if is_column {
                    &shown.columns
                } else {
                    &shown.rows
                };
                let is_in = |line: &&ShownLine| (first..=last).contains(&line.number);
                let from = lines.iter().position(|line| is_in(&line))?;
                let count = lines.iter().filter(is_in).count();
                Some(from..from + count)
            });
        }
        self.over(shown, on, |row, column| table.area(row, column))
    }

    /// From one place to the other, each with the numbers of its row and its column.
    fn over(
        &self,
        shown: &Shown,
        on: &str,
        place: impl Fn(Option<usize>, Option<usize>) -> Option<Rect>,
    ) -> Option<Rect> {
        let place = |spot: &Spot| {
            let row = spot.record.as_ref();
            let row = match row {
                Some(name) => Some(named(&shown.rows, name)?),
                None => None,
            };
            let column = match &spot.column {
                Some(name) => Some(named(&shown.columns, name)?),
                None => None,
            };
            place(row, column)
        };
        let target = Target::read(on)?;
        let from = place(&target.from)?;
        match &target.to {
            Some(to) => Some(union(from, place(to)?)),
            None => Some(from),
        }
    }
}

impl TableGrid {
    /// One cell, a whole row or a whole column.
    fn area(&self, row: Option<usize>, column: Option<usize>) -> Option<Rect> {
        let whole = |edges: &[f32], at: Option<usize>| match at {
            Some(at) => at..at + 1,
            None => 0..edges.len().saturating_sub(1),
        };
        self.between(whole(&self.columns, column), whole(&self.rows, row))
    }
}
