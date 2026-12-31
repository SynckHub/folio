//! Keeps the lines that say how the cells of a grid look, when an edit wrote
//! them in other lines that say the same or nearly the same.

use std::collections::{HashMap, HashSet};

use crate::{
    area::{Area, Cells, MAX_COLUMNS, MAX_ROWS},
    look::{Attribute, Look, is_of_cells},
};

/// A line, and which of the earlier ones it is if nothing in it changed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub earlier: Option<usize>,
    pub area: Area,
    pub look: Look,
}

/// The most lines that are put after the earlier ones, and that they can have
/// more than the new ones.
const MORE: usize = 2;
/// The most differences for which it is worth to look for a small change.
const DIFFERENCES: usize = 8;
/// The most places that are painted to try one change after another.
const EFFORT: usize = 3_000_000;

/// The earlier lines with the smallest change that makes them say what the
/// new ones say. `None` if the new ones are better. `with_format` are the cells
/// whose number is written with a format, as `10%`, which `format=none` hides.
pub(crate) fn keep(
    earlier: &[(Area, Look)],
    new: &[(Area, Look)],
    with_format: &[(u32, u32)],
) -> Option<Vec<Line>> {
    // What is about just these cells: joined ones, colours by their values, and
    // words without a meaning.
    let fixed = |lines: &[(Area, Look)]| {
        let mut fixed: Vec<(Area, Look)> = Vec::new();
        for (area, look) in lines {
            if look.has(Attribute::Merge) {
                let mut merge = Look::default();
                merge.set(Attribute::Merge, "yes");
                fixed.push((*area, merge));
            }
            if let Some(value) = look.get(Attribute::Scale) {
                let mut scale = Look::default();
                scale.set(Attribute::Scale, value);
                fixed.push((*area, scale));
            }
            for word in look.unknown() {
                let mut unknown = Look::default();
                unknown.add_unknown(std::slice::from_ref(word));
                fixed.push((*area, unknown));
            }
        }
        fixed.sort();
        fixed
    };
    let (old_fixed, new_fixed) = (fixed(earlier), fixed(new));
    if !old_fixed.iter().all(|line| new_fixed.contains(line)) {
        return None;
    }
    let mut lines: Vec<Line> = earlier
        .iter()
        .enumerate()
        .map(|(index, (area, look))| Line {
            earlier: Some(index),
            area: *area,
            look: look.clone(),
        })
        .collect();
    let mut added = 0;
    for (area, look) in new_fixed.iter().filter(|line| !old_fixed.contains(line)) {
        lines.push(line(*area, look.clone()));
        added += 1;
    }
    let mut canvas = Canvas::new(earlier, new, with_format);
    let new: Vec<Line> = new.iter().map(|(a, look)| line(*a, look.clone())).collect();
    let cost = canvas.cost(&lines) + canvas.cost(&new);
    if cost > EFFORT {
        return None;
    }
    let wanted = canvas.paint(&new);
    let mut differences = canvas.differences(&lines, &wanted);
    while !differences.is_empty() {
        if differences.len() > DIFFERENCES {
            return None;
        }
        let (area, more) = differences[0].clone();
        let tries = changes(&lines, area, more.as_ref());
        let better = if cost * tries.len() < EFFORT {
            let tries = tries.into_iter().map(|lines| {
                let left = canvas.differences(&lines, &wanted);
                (lines, left)
            });
            tries.min_by_key(|(_, left)| left.len())
        } else {
            None
        };
        if let Some((better, left)) = better.filter(|(_, left)| left.len() < differences.len()) {
            (lines, differences) = (better, left);
            continue;
        }
        added += 1;
        if added > MORE {
            return None;
        }
        lines.push(line(area, more?));
        differences = canvas.differences(&lines, &wanted);
    }
    // Part of a row up to the end of the sheet: a grid does not go so far, and what
    // is after its end is not read back.
    let is_too_long = |line: &Line| match line.area {
        Area::Cells(cells) => cells.last_row == MAX_ROWS || cells.last_column == MAX_COLUMNS,
        _ => false,
    };
    let is_new = |line: &&Line| line.earlier.is_none();
    if lines.iter().filter(is_new).any(is_too_long) {
        return None;
    }
    // The order of colours by value counts where they have cells in common.
    if scales_in_order(&lines) != scales_in_order(&new) {
        return None;
    }
    (lines.len() <= new.len() + MORE).then_some(lines)
}

fn scales_in_order(lines: &[Line]) -> Vec<(Area, &str)> {
    let scales = lines.iter();
    let scales: Vec<(Area, &str)> = scales
        .filter_map(|line| Some((line.area, line.look.get(Attribute::Scale)?)))
        .collect();
    let has_common = |(index, (area, _)): &(usize, &(Area, &str))| {
        let mut others = scales.iter().enumerate();
        others.any(|(other, (there, _))| other != *index && cells(*area).intersects(&cells(*there)))
    };
    let scales = scales.iter().enumerate().filter(has_common);
    scales.map(|(_, scale)| *scale).collect()
}

fn line(area: Area, look: Look) -> Line {
    Line {
        earlier: None,
        area,
        look,
    }
}

/// The lines with one of them away, larger, smaller or with more in it, for an
/// area that looks otherwise than it should.
fn changes(lines: &[Line], area: Area, more: Option<&Look>) -> Vec<Vec<Line>> {
    let mut all = Vec::new();
    for (index, there) in lines.iter().enumerate() {
        if there.look.has(Attribute::Merge)
            || there.look.get(Attribute::Scale).is_some()
            || !there.look.unknown().is_empty()
        {
            continue;
        }
        let mut with = |new: Option<Line>| {
            let mut lines = lines.to_vec();
            match new {
                Some(new) => lines[index] = new,
                None => _ = lines.remove(index),
            }
            all.push(lines);
        };
        let (a, b) = (cells(there.area), cells(area));
        if a == b {
            with(None);
            if let Some(more) = more {
                let mut look = there.look.clone();
                look.extend(more);
                with(Some(line(there.area, look)));
            }
        } else if let Some(other) = joined(a, b).or_else(|| without(a, b)) {
            let other = area_of(other);
            // Whole rows stay whole rows.
            if std::mem::discriminant(&other) == std::mem::discriminant(&there.area) {
                with(Some(line(other, there.look.clone())));
            }
        }
    }
    all
}

/// Two rectangles that make one.
fn joined(a: Cells, b: Cells) -> Option<Cells> {
    let same_rows = (a.row, a.last_row) == (b.row, b.last_row);
    let same_columns = (a.column, a.last_column) == (b.column, b.last_column);
    let touch = same_rows && (a.last_column + 1 == b.column || b.last_column + 1 == a.column)
        || same_columns && (a.last_row + 1 == b.row || b.last_row + 1 == a.row);
    touch.then(|| Cells {
        row: a.row.min(b.row),
        column: a.column.min(b.column),
        last_row: a.last_row.max(b.last_row),
        last_column: a.last_column.max(b.last_column),
    })
}

/// A rectangle without a part at one of its sides.
fn without(a: Cells, b: Cells) -> Option<Cells> {
    let mut left = a;
    if (a.row, a.last_row) == (b.row, b.last_row) {
        if a.column == b.column && b.last_column < a.last_column {
            left.column = b.last_column + 1;
        } else if a.last_column == b.last_column && b.column > a.column {
            left.last_column = b.column - 1;
        }
    } else if (a.column, a.last_column) == (b.column, b.last_column) {
        if a.row == b.row && b.last_row < a.last_row {
            left.row = b.last_row + 1;
        } else if a.last_row == b.last_row && b.row > a.row {
            left.last_row = b.row - 1;
        }
    }
    (left != a).then_some(left)
}

fn cells(area: Area) -> Cells {
    area.within(MAX_ROWS, MAX_COLUMNS)
        .expect("an area is on the sheet")
}

fn area_of(cells: Cells) -> Area {
    if cells.row == 1 && cells.last_row == MAX_ROWS {
        Area::Columns {
            first: cells.column,
            last: cells.last_column,
        }
    } else if cells.column == 1 && cells.last_column == MAX_COLUMNS {
        Area::Rows {
            first: cells.row,
            last: cells.last_row,
        }
    } else {
        Area::Cells(cells)
    }
}

/// What a place has: the number of the value of each attribute, or 0.
type Place = Vec<u16>;

/// Places from one to another, where they differ, and what they need there.
type Run = (usize, usize, Place, Place);

/// The sheet in as few places as the lines need.
struct Canvas {
    /// Where rows and columns start that are not as those before.
    rows: Vec<u32>,
    columns: Vec<u32>,
    attributes: Vec<Attribute>,
    values: Vec<(Attribute, String)>,
    numbers: HashMap<(Attribute, String), u16>,
    /// Where the cells are whose number is written with a format.
    with_format: HashSet<(usize, usize)>,
}

#[derive(PartialEq)]
struct Painted {
    cells: Vec<Place>,
    /// What only columns have, such as a width, and what only rows have.
    columns: Vec<Place>,
    rows: Vec<Place>,
}

impl Canvas {
    fn new(a: &[(Area, Look)], b: &[(Area, Look)], with_format: &[(u32, u32)]) -> Self {
        let (mut rows, mut columns) = (vec![1, MAX_ROWS + 1], vec![1, MAX_COLUMNS + 1]);
        let mut attributes = Vec::new();
        for (area, look) in a.iter().chain(b) {
            let cells = cells(*area);
            rows.extend([cells.row, cells.last_row + 1]);
            columns.extend([cells.column, cells.last_column + 1]);
            attributes.extend(look.iter().map(|(attribute, _)| attribute));
        }
        for (row, column) in with_format {
            rows.extend([*row, row + 1]);
            columns.extend([*column, column + 1]);
        }
        for starts in [&mut rows, &mut columns] {
            starts.sort_unstable();
            starts.dedup();
        }
        attributes.sort_unstable();
        attributes.dedup();
        attributes.retain(|a| !matches!(a, Attribute::Merge | Attribute::Scale));
        let place = |starts: &[u32], at: u32| starts.partition_point(|start| *start < at);
        let with_format = with_format.iter();
        let with_format = with_format
            .map(|(row, column)| (place(&rows, *row), place(&columns, *column)))
            .collect();
        Self {
            with_format,
            rows,
            columns,
            attributes,
            values: Vec::new(),
            numbers: HashMap::new(),
        }
    }

    fn cost(&self, lines: &[Line]) -> usize {
        let places = self.rows.len() * self.columns.len() * self.attributes.len().max(1);
        let painted = lines.iter().map(|line| {
            let (rows, columns) = self.places(line.area);
            rows.len() * columns.len()
        });
        places + painted.sum::<usize>()
    }

    fn places(&self, area: Area) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let cells = cells(area);
        let find = |starts: &[u32], first, last| {
            let place = |at: u32| starts.partition_point(|start| *start < at);
            place(first)..place(last + 1)
        };
        (
            find(&self.rows, cells.row, cells.last_row),
            find(&self.columns, cells.column, cells.last_column),
        )
    }

    /// The number of a value. What a cell has anyway is nothing, but a format
    /// that is `none` also hides the one of a number written as `10%`.
    fn number(&mut self, attribute: Attribute, value: &str) -> u16 {
        if value == attribute.default() && attribute != Attribute::Format {
            return 0;
        }
        let key = (attribute, value.to_string());
        let next = self.values.len() as u16 + 1;
        *self.numbers.entry(key.clone()).or_insert_with(|| {
            self.values.push(key);
            next
        })
    }

    fn paint(&mut self, lines: &[Line]) -> Painted {
        let place = vec![0; self.attributes.len()];
        let (rows, columns) = (self.rows.len() - 1, self.columns.len() - 1);
        let mut painted = Painted {
            cells: vec![place.clone(); rows * columns],
            columns: vec![place.clone(); columns],
            rows: vec![place; rows],
        };
        for line in lines {
            let (in_rows, in_columns) = self.places(line.area);
            for (attribute, value) in line.look.iter() {
                let Ok(which) = self.attributes.binary_search(&attribute) else {
                    continue;
                };
                let number = self.number(attribute, value);
                if is_of_cells(attribute) {
                    for row in in_rows.clone() {
                        for column in in_columns.clone() {
                            painted.cells[row * columns + column][which] = number;
                        }
                    }
                    continue;
                }
                match line.area {
                    Area::Columns { .. } => {
                        for column in in_columns.clone() {
                            painted.columns[column][which] = number;
                        }
                    }
                    Area::Rows { .. } => {
                        for row in in_rows.clone() {
                            painted.rows[row][which] = number;
                        }
                    }
                    Area::Cells(_) => {}
                }
            }
        }
        painted
    }

    /// `format=none` says nothing of a cell that has no format to hide.
    fn forget_idle_none(&self, painted: &mut Painted, wanted: &Painted) {
        let none = (Attribute::Format, Attribute::Format.default().to_string());
        let (Some(none), Ok(which)) = (
            self.numbers.get(&none),
            self.attributes.binary_search(&Attribute::Format),
        ) else {
            return;
        };
        let columns = self.columns.len() - 1;
        for (index, (have, wanted)) in painted.cells.iter_mut().zip(&wanted.cells).enumerate() {
            let place = (index / columns, index % columns);
            if have[which] == *none && wanted[which] == 0 && !self.with_format.contains(&place) {
                have[which] = 0;
            }
        }
    }

    /// The areas that do not look as they should, and what they need. `None` if
    /// no line can say it.
    fn differences(&mut self, lines: &[Line], wanted: &Painted) -> Vec<(Area, Option<Look>)> {
        let mut painted = self.paint(lines);
        self.forget_idle_none(&mut painted, wanted);
        if painted == *wanted {
            return Vec::new();
        }
        let mut found = Vec::new();
        let whole = |starts: &[u32], from: usize, to: usize| (starts[from], starts[to] - 1);
        // Neighbours that need the same go together.
        let runs = |have: &[Place], wanted: &[Place]| {
            let mut runs: Vec<Run> = Vec::new();
            for (at, (have, wanted)) in have.iter().zip(wanted).enumerate() {
                if have == wanted {
                    continue;
                }
                let (mut old, mut new) = (have.clone(), wanted.clone());
                for (old, new) in old.iter_mut().zip(&mut new) {
                    if old == new {
                        (*old, *new) = (0, 0);
                    } else {
                        *old = 1;
                    }
                }
                match runs.last_mut() {
                    Some((_, to, a, b)) if *to == at && *a == old && *b == new => *to += 1,
                    _ => runs.push((at, at + 1, old, new)),
                }
            }
            runs
        };
        for (from, to, differs, needs) in runs(&painted.columns, &wanted.columns) {
            let (first, last) = whole(&self.columns, from, to);
            found.push((Area::Columns { first, last }, self.look(&differs, &needs)));
        }
        for (from, to, differs, needs) in runs(&painted.rows, &wanted.rows) {
            let (first, last) = whole(&self.rows, from, to);
            found.push((Area::Rows { first, last }, self.look(&differs, &needs)));
        }
        let width = self.columns.len() - 1;
        let mut open: Vec<(usize, usize, Run)> = Vec::new();
        for (row, (have, wanted)) in painted
            .cells
            .chunks(width)
            .zip(wanted.cells.chunks(width))
            .enumerate()
        {
            for run in runs(have, wanted) {
                match open.iter_mut().find(|(_, to, r)| *to == row && *r == run) {
                    Some((_, to, _)) => *to += 1,
                    None => open.push((row, row + 1, run)),
                }
            }
        }
        for (top, bottom, (from, to, differs, needs)) in open {
            let (row, last_row) = whole(&self.rows, top, bottom);
            let (column, last_column) = whole(&self.columns, from, to);
            let area = area_of(Cells {
                row,
                column,
                last_row,
                last_column,
            });
            // Cells up to the end of the sheet are no way to say it.
            let is_open = matches!(area, Area::Cells(c) if c.last_row == MAX_ROWS || c.last_column == MAX_COLUMNS);
            let look = self.look(&differs, &needs).filter(|_| !is_open);
            found.push((area, look));
        }
        found
    }

    fn look(&self, differs: &Place, needs: &Place) -> Option<Look> {
        let mut look = Look::default();
        for (index, attribute) in self.attributes.iter().enumerate() {
            if differs[index] == 0 {
                continue;
            }
            match needs[index] {
                0 if *attribute == Attribute::Format => return None,
                0 => look.set(*attribute, attribute.default()),
                number => look.set(*attribute, &self.values[number as usize - 1].1),
            }
        }
        Some(look)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<(Area, Look)> {
        text.lines()
            .map(|line| {
                let (area, look) = line.split_once(' ').unwrap();
                (
                    Area::parse(area).unwrap(),
                    Look::parse(look, |_| true).unwrap(),
                )
            })
            .collect()
    }

    fn kept(earlier: &str, new: &str) -> Option<String> {
        let kept = keep(&lines(earlier), &lines(new), &[])?;
        let kept = kept
            .iter()
            .map(|line| format!("{} {}", line.area, line.look.write()));
        Some(kept.collect::<Vec<_>>().join("\n"))
    }

    #[test]
    fn lines_that_say_the_same_stay() {
        let earlier =
            "A {width=120}\nB:D {format=\"0.0\" width=120}\nB2:B6 {color=#0000ff}\nE {width=120}";
        let new = "A:E {width=120}\nB:D {format=\"0.0\"}\nB2:B6 {color=#0000ff}";
        assert_eq!(kept(earlier, new).as_deref(), Some(earlier));
    }

    #[test]
    fn no_format_says_nothing_where_there_is_none_to_hide() {
        let earlier = "B:G {format=\"0.0\"}\n1:1 {bold format=\"none\"}";
        let new = "B:G {format=\"0.0\"}\n1:1 {bold}\nB1:G1 {format=none}";
        assert_eq!(kept(earlier, new).as_deref(), Some(earlier));
        // Now 10% is in A1, and shows as such.
        let (old, new) = (lines(earlier), lines(new));
        let kept = keep(&old, &new, &[(1, 1)]);
        assert!(kept.is_none_or(|kept| kept.iter().all(|line| line.earlier != Some(1))));
    }

    #[test]
    fn a_small_change_is_a_small_change() {
        let earlier = "A {width=80}\nA1:C1 {bold}\nA2:C9 {fill=#ffffff italic}";
        for (new, expected) in [
            // More in one of the cells.
            (
                "A {width=80}\nA1:C1 {bold}\nA2:C9 {fill=#ffffff italic}\nB2 {bold}",
                "A {width=80}\nA1:C1 {bold}\nA2:C9 {italic fill=#ffffff}\nB2 {bold}",
            ),
            // A line that grows, one that shrinks, one with more in it, one less.
            (
                "A {width=80}\nA1:D1 {bold}\nA2:C9 {fill=#ffffff italic}",
                "A {width=80}\nA1:D1 {bold}\nA2:C9 {italic fill=#ffffff}",
            ),
            (
                "A {width=80}\nA1:B1 {bold}\nA2:C9 {fill=#ffffff italic}",
                "A {width=80}\nA1:B1 {bold}\nA2:C9 {italic fill=#ffffff}",
            ),
            (
                "A {width=80}\nA1:C1 {bold size=14}\nA2:C9 {fill=#ffffff italic}",
                "A {width=80}\nA1:C1 {bold size=14}\nA2:C9 {italic fill=#ffffff}",
            ),
            (
                "A {width=80}\nA2:C9 {fill=#ffffff italic}",
                "A {width=80}\nA2:C9 {italic fill=#ffffff}",
            ),
            (
                "A {width=90}\nA1:C1 {bold}\nA2:C9 {fill=#ffffff italic}",
                "A {width=90}\nA1:C1 {bold}\nA2:C9 {italic fill=#ffffff}",
            ),
            // A hole.
            (
                "A {width=80}\nA1:C1 {bold}\nA2:C9 {fill=#ffffff italic}\nB4 {italic=no}",
                "A {width=80}\nA1:C1 {bold}\nA2:C9 {italic fill=#ffffff}\nB4 {italic=no}",
            ),
            (
                "A {width=80}\nA1:C1 {bold}\nA2:C9 {fill=#ffffff italic}\nB4:C4 {merge}",
                "A {width=80}\nA1:C1 {bold}\nA2:C9 {italic fill=#ffffff}\nB4:C4 {merge}",
            ),
        ] {
            assert_eq!(kept(earlier, new).as_deref(), Some(expected));
        }
    }

    #[test]
    fn many_changes_are_written_anew() {
        let new = "A1 {bold}\nB2 {italic}\nC3 {strike}\nD4 {wrap}";
        assert_eq!(kept("F9 {bold}", new), None);
        // A part of a row is not a row.
        assert_eq!(kept("1:1 {bold}", "B1:D1 {bold}"), None);
        assert_eq!(kept("A1:B1 {merge}", "A1:C1 {merge}"), None);
        // No line can say that the format of `10%` counts again.
        let (old, new) = (lines("A1:B2 {format=none bold}"), lines("A1:B2 {bold}"));
        for cell in [(1, 1), (2, 2)] {
            assert_eq!(keep(&old, &new, &[cell]), None);
        }
        assert!(keep(&old, &new, &[(3, 1)]).is_some());
    }
}
