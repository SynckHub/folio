//! What is not the same in two versions of the sheets, for a person who reviews
//! it: first what somebody changed, and apart from that the results that
//! followed.
//!
//! A row that was put in moves all that is below it, and with it what the
//! formulas say. So the earlier version gets the rows, the columns and the names
//! of the later one first, as a person would do it, and the formulas follow. Only
//! what is still different then was changed.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use sheet_format::{Cells, Input, Look, Package, Section as Written};
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

use crate::{
    book::Book,
    change::{LineOp, Lines, steps},
    doc::{Block, Id, Kind, Section, Tab},
    saved::is_nearly,
    spot::{BESIDE, Spot},
    words::Words,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Sheet,
    Section,
    /// The sheet that a section is in.
    Place,
    /// How many of them were put in or taken away together.
    Rows(u32),
    Columns(u32),
    /// The name of a column.
    Column,
    /// What somebody wrote in a cell.
    Cell,
    /// The formula of a column or of a report.
    Formula,
    Question,
    Name,
    Check,
    Text,
    /// Only how it looks, or what else its options say.
    Look,
    /// What a cell shows because of another change.
    Result,
    /// How many records an answer has.
    Records,
    /// So many more like those before.
    More(usize),
}

/// Without `before` it is new, and without `after` it is gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub part: Part,
    /// Where it is now. What is gone has the place where it was missed.
    pub spot: Spot,
    /// The words that say what the cell is about: `Profit`.
    pub about: String,
    pub before: String,
    pub after: String,
    /// The formulas, if the cell had or has one and it is another.
    pub formulas: Option<(String, String)>,
    /// It follows from other changes.
    pub follows: bool,
}

impl Change {
    /// The same change from the other version, to go from this one to it.
    pub fn turned(self) -> Self {
        Self {
            before: self.after,
            after: self.before,
            formulas: self.formulas.map(|(before, after)| (after, before)),
            ..self
        }
    }
}

/// So many of a section are told, and the rest is only counted.
const TYPED: usize = 500;
const RESULTS: usize = 50;

/// So many rows that came or went together are shown.
const LINES: usize = 3;

/// Two lines that are both more or less the same are the same line up to here.
const LIKE: usize = 350;

/// Longer stretches without anything the same are not compared line with line.
const MOST: usize = 250_000;

type Pairs = Vec<(Option<usize>, Option<usize>)>;

/// How much of two lines is the same, in thousandths, wherever it stands.
fn likeness(a: &[u32], b: &[u32]) -> usize {
    if a.is_empty() && b.is_empty() {
        return LIKE;
    }
    let (mut i, mut j, mut same) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => (i, j, same) = (i + 1, j + 1, same + 1),
        }
    }
    2000 * same / (a.len() + b.len())
}

/// The words of each line as numbers, in order. A formula is only looked at
/// where a line has nothing else.
fn words_of<'a>(lines: &'a [Vec<String>], known: &mut HashMap<&'a str, u32>) -> Vec<Vec<u32>> {
    let lines = lines.iter().map(|line| {
        let filled = line.iter().filter(|text| !text.is_empty());
        let has_words = filled.clone().any(|text| text != "=");
        let mut words: Vec<u32> = filled
            .filter(|text| !has_words || *text != "=")
            .map(|text| {
                let next = known.len() as u32;
                *known.entry(text.as_str()).or_insert(next)
            })
            .collect();
        words.sort_unstable();
        words
    });
    lines.collect()
}

/// Finds which line is which in a stretch where no two are the same: the most
/// that is alike, in order.
fn pair_like(old: &[Vec<String>], new: &[Vec<String>], at: (usize, usize), pairs: &mut Pairs) {
    let (n, m) = (old.len(), new.len());
    let mut matched = Vec::new();
    if n * m <= MOST {
        let mut known = HashMap::new();
        let was = words_of(old, &mut known);
        let is = words_of(new, &mut known);
        let like = |i: usize, j: usize| match likeness(&was[i], &is[j]) {
            like if like >= LIKE => like,
            _ => 0,
        };
        // The most from each place to the end.
        let mut best = vec![0; (n + 1) * (m + 1)];
        let place = |i: usize, j: usize| i * (m + 1) + j;
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                let together = match like(i, j) {
                    0 => 0,
                    like => like + best[place(i + 1, j + 1)],
                };
                best[place(i, j)] = together
                    .max(best[place(i + 1, j)])
                    .max(best[place(i, j + 1)]);
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            let like = like(i, j);
            if like > 0 && best[place(i, j)] == like + best[place(i + 1, j + 1)] {
                matched.push((i, j));
                (i, j) = (i + 1, j + 1);
            } else if best[place(i, j)] == best[place(i + 1, j)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    // Between those, as many lines as before are the same ones with other
    // words. That is also so where nothing at all is alike.
    let nothing = matched.is_empty();
    matched.push((n, m));
    let (mut i, mut j) = (0, 0);
    for (to_i, to_j) in matched {
        let together = match (to_i - i, to_j - j) {
            (a, b) if a == b || nothing => a.min(b),
            _ => 0,
        };
        pairs.extend((0..together).map(|by| (Some(at.0 + i + by), Some(at.1 + j + by))));
        pairs.extend((i + together..to_i).map(|i| (Some(at.0 + i), None)));
        pairs.extend((j + together..to_j).map(|j| (None, Some(at.1 + j))));
        if to_i < n && to_j < m {
            pairs.push((Some(at.0 + to_i), Some(at.1 + to_j)));
        }
        (i, j) = (to_i + 1, to_j + 1);
    }
}

/// Which line of the earlier version each line is now, from 0 and in order.
fn pair(old: &[Vec<String>], new: &[Vec<String>]) -> Pairs {
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut pairs = Vec::new();
    for op in capture_diff_slices_deadline(Algorithm::Myers, old, new, Some(deadline)) {
        let (was, is) = (op.old_range(), op.new_range());
        match op {
            DiffOp::Equal { .. } => pairs.extend(was.zip(is).map(|(i, j)| (Some(i), Some(j)))),
            _ => {
                let at = (was.start, is.start);
                pair_like(&old[was], &new[is], at, &mut pairs);
            }
        }
    }
    write_in_place(&mut pairs, old);
    pairs
}

/// Of lines that say the same, such as empty rows, any can seem to be the one that is gone where
/// somebody wrote in one of them. It is that one, and none of them went.
fn write_in_place(pairs: &mut Pairs, old: &[Vec<String>]) {
    for start in (0..pairs.len()).rev() {
        let is_gone = match pairs[start] {
            (Some(_), None) => true,
            (None, Some(_)) => false,
            _ => continue,
        };
        let after = &pairs[start + 1..];
        let same = after
            .iter()
            .take_while(|(was, now)| was.is_some() && now.is_some());
        let end = start + 1 + same.count();
        let is_other = match pairs.get(end) {
            Some((None, Some(_))) => is_gone,
            Some((Some(_), None)) => !is_gone,
            _ => false,
        };
        if !is_other {
            continue;
        }
        let olds: Vec<usize> = pairs[start..=end]
            .iter()
            .filter_map(|pair| pair.0)
            .collect();
        if olds.windows(2).all(|two| old[two[0]] == old[two[1]]) {
            let news: Vec<usize> = pairs[start..=end]
                .iter()
                .filter_map(|pair| pair.1)
                .collect();
            let both = olds.into_iter().zip(news);
            pairs.splice(start..=end, both.map(|(was, now)| (Some(was), Some(now))));
        }
    }
}

/// Which lines each run of `lines` has.
fn runs(lines: impl IntoIterator<Item = usize>) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for line in lines {
        match runs.last_mut().filter(|run| run.end == line) {
            Some(run) => run.end += 1,
            None => runs.push(line..line + 1),
        }
    }
    runs
}

fn gone(pairs: &Pairs) -> Vec<Range<usize>> {
    runs(pairs.iter().filter_map(|pair| match pair {
        (Some(line), None) => Some(*line),
        _ => None,
    }))
}

fn come(pairs: &Pairs) -> Vec<Range<usize>> {
    runs(pairs.iter().filter_map(|pair| match pair {
        (None, Some(line)) => Some(*line),
        _ => None,
    }))
}

/// The line of now that is where one that is gone was.
fn missed_at(pairs: &Pairs, line: usize) -> usize {
    let at = pairs.iter().position(|(was, _)| *was == Some(line));
    let after = pairs.iter().skip(at.unwrap_or_default());
    let mut now = after.filter_map(|(_, is)| *is);
    let last = pairs.iter().filter_map(|(_, is)| *is).max();
    now.next().or(last).unwrap_or_default()
}

/// A section that is in both versions, with what is where. The places of a table
/// begin with those of its records.
struct Same {
    was: Id,
    now: Id,
    rows: Pairs,
    columns: Pairs,
}

fn same_kind(a: &Section, b: &Section) -> bool {
    std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
}

impl Book {
    /// What somebody typed in the cells, row by row. A formula is only said to be
    /// one.
    fn typed_rows(&self, section: &Section) -> Vec<Vec<String>> {
        let (rows, columns) = section.size();
        let cells = &self.worksheet(section.id).sheet_data;
        let is_report = section.report().is_some();
        let mut lines = vec![vec![String::new(); columns as usize]; rows as usize];
        for (row, column, cell) in cells.cells() {
            let line = lines.get_mut(row as usize - 1);
            let Some(place) = line.and_then(|line| line.get_mut(column as usize - 1)) else {
                continue;
            };
            *place = match cell.has_formula() {
                true if !is_report => "=".into(),
                _ => self.value_of(&cell).write(),
            };
        }
        lines
    }

    /// What a row or a column shows, on one line.
    pub(crate) fn line_text(&self, id: Id, is_row: bool, line: u32) -> String {
        let (rows, columns) = self.doc.section(id).map_or((0, 0), Section::size);
        match is_row {
            true => self.row_text(id, line as usize, columns as usize),
            false => self.column_text(id, line as usize, rows as usize),
        }
    }

    /// What a row shows, on one line.
    fn row_text(&self, id: Id, row: usize, columns: usize) -> String {
        let shown = (1..=columns as u32).map(|column| self.shown_text(id, row as u32, column));
        let shown: Vec<_> = shown.filter(|text| !text.is_empty()).collect();
        shown.join(BESIDE)
    }

    fn column_text(&self, id: Id, column: usize, rows: usize) -> String {
        let shown = (1..=rows as u32).map(|row| self.shown_text(id, row, column as u32));
        let mut shown = shown.filter(|text| !text.is_empty());
        let first: Vec<_> = shown.by_ref().take(LINES).collect();
        let more = if shown.next().is_some() { "…" } else { "" };
        first.join(BESIDE) + more
    }

    /// The words beside a cell that say what it is about.
    fn about(&self, section: &Section, row: u32, column: u32) -> String {
        let id = section.id;
        let is_word = |column: &u32| matches!(self.value(id, row, *column), Input::Text(_));
        if section.grid().is_some() {
            let word = (1..column).rev().find(is_word);
            return word.map_or_else(String::new, |word| self.shown_text(id, row, word));
        }
        // The column, and the first thing that the record says.
        let mut about = self.shown_text(id, 1, column);
        if row > 1 && column > 1 {
            let first = self.shown_text(id, row, 1);
            if !first.is_empty() {
                about = format!("{first}{BESIDE}{about}");
            }
        }
        about
    }
}

/// Columns of a table by their names. One that has another name now is the same
/// if it is about the same.
fn pair_columns(was: (&Book, &Section), now: (&Book, &Section)) -> Pairs {
    let names = |section: &Section| -> Vec<String> {
        let columns = section.columns().iter();
        columns.map(|column| column.name.to_lowercase()).collect()
    };
    let (old, new) = (names(was.1), names(now.1));
    let mut places: Vec<Option<usize>> = new
        .iter()
        .map(|name| old.iter().position(|other| other == name))
        .collect();
    let lost: Vec<usize> = (0..old.len())
        .filter(|place| !places.contains(&Some(*place)))
        .collect();
    let untold: Vec<usize> = (0..new.len()).filter(|i| places[*i].is_none()).collect();
    if !lost.is_empty() && !untold.is_empty() && now.1.table().is_some() {
        let values = |(book, section): (&Book, &Section), column: usize| {
            let formula = book.column_formula(section.id, column as u32 + 1);
            let rows = section.size().0.min(1000);
            match formula {
                Some(formula) => vec![formula],
                None => (2..=rows)
                    .map(|row| book.value(section.id, row, column as u32 + 1).write())
                    .collect(),
            }
        };
        let old: Vec<_> = lost.iter().map(|column| values(was, *column)).collect();
        let new: Vec<_> = untold.iter().map(|column| values(now, *column)).collect();
        let mut known = HashMap::new();
        let (old, new) = (words_of(&old, &mut known), words_of(&new, &mut known));
        let mut left: HashSet<usize> = (0..lost.len()).collect();
        for (words, place) in new.iter().zip(&untold) {
            let like = left.iter().map(|i| (likeness(&old[*i], words), *i)).max();
            if let Some((like, i)) = like.filter(|(like, _)| *like > 500) {
                _ = like;
                left.remove(&i);
                places[*place] = Some(lost[i]);
            }
        }
    }
    let gone = (0..old.len()).filter(|place| !places.contains(&Some(*place)));
    let gone: Vec<_> = gone.map(|place| (Some(place), None)).collect();
    let mut pairs: Pairs = places
        .iter()
        .enumerate()
        .map(|(now, was)| (*was, Some(now)))
        .collect();
    pairs.extend(gone);
    pairs
}

fn pair_section(was: (&Book, &Section), now: (&Book, &Section)) -> Same {
    let (old, new) = (was.0.typed_rows(was.1), now.0.typed_rows(now.1));
    let (rows, columns);
    if now.1.grid().is_some() {
        rows = pair(&old, &new);
        // The columns are the same if their cells in the same rows are.
        let both: Vec<_> = (rows.iter())
            .filter_map(|(was, now)| Some(((*was)?, (*now)?)))
            .collect();
        let turn = |lines: &[Vec<String>], count: u32, rows: &dyn Fn(usize) -> usize| {
            let columns = (0..count as usize).map(|column| {
                let cells = (0..both.len()).map(|at| lines[rows(at)][column].clone());
                cells.collect::<Vec<_>>()
            });
            columns.collect::<Vec<_>>()
        };
        let old = turn(&old, was.1.size().1, &|at| both[at].0);
        let new = turn(&new, now.1.size().1, &|at| both[at].1);
        columns = pair(&old, &new);
    } else {
        columns = pair_columns(was, now);
        if now.1.report().is_some() {
            let count = old.len().min(new.len());
            rows = (0..count).map(|row| (Some(row), Some(row))).collect();
        } else {
            // Only what the records have in both versions is compared. The first
            // row has the names.
            let shared: Vec<_> = (columns.iter())
                .filter_map(|(was, now)| Some(((*was)?, (*now)?)))
                .collect();
            let of = |lines: &[Vec<String>], column: &dyn Fn(&(usize, usize)) -> usize| {
                let records = lines.iter().skip(1).map(|line| {
                    let values = shared.iter().map(|pair| line[column(pair)].clone());
                    values.collect::<Vec<_>>()
                });
                records.collect::<Vec<_>>()
            };
            let records = pair(&of(&old, &|pair| pair.0), &of(&new, &|pair| pair.1));
            let after = |line: Option<usize>| line.map(|line| line + 1);
            let records = records.iter().map(|(was, now)| (after(*was), after(*now)));
            rows = [(Some(0), Some(0))].into_iter().chain(records).collect();
        }
    }
    Same {
        was: was.1.id,
        now: now.1.id,
        rows,
        columns,
    }
}

/// Gives a grid the rows or the columns of the later version, empty.
fn follow_lines(book: &mut Book, id: Id, pairs: &Pairs, is_rows: bool) -> crate::Result<()> {
    if !pairs.iter().any(|pair| matches!(pair, (Some(_), Some(_)))) {
        return Ok(());
    }
    for run in gone(pairs).into_iter().rev() {
        let (first, count) = (run.start as u32 + 1, run.len() as u32);
        match is_rows {
            true => book.take_rows(id, first, count)?,
            false => book.take_columns(id, first, count)?,
        }
    }
    for run in come(pairs) {
        let (first, count) = (run.start as u32 + 1, run.len() as u32);
        match is_rows {
            true => book.insert_rows(id, first, count)?,
            false => book.insert_columns(id, first, count)?,
        }
    }
    Ok(())
}

/// Which row each one of now was, if some that say the same stand in another order, such as after
/// somebody sorted them.
fn moved_rows(was: &Book, now: &Book, same: &Same) -> Option<Vec<Option<usize>>> {
    let (old, new) = (was.doc.section(same.was)?, now.doc.section(same.now)?);
    if new.report().is_some() {
        return None;
    }
    let columns = same.columns.iter();
    let columns: Vec<_> = columns
        .filter_map(|(was, now)| Some(((*was)?, (*now)?)))
        .collect();
    let of = |book: &Book, section: &Section, column: &dyn Fn(&(usize, usize)) -> usize| {
        let rows = book.typed_rows(section).into_iter();
        let rows = rows.map(|row| -> Vec<String> {
            let cells = columns.iter().map(|pair| row[column(pair)].clone());
            cells.collect()
        });
        rows.collect::<Vec<_>>()
    };
    let old = of(was, old, &|pair| pair.0);
    let new = of(now, new, &|pair| pair.1);
    let mut from: Vec<Option<usize>> = vec![None; new.len()];
    let mut is_used = vec![false; old.len()];
    for (row, (was, now)) in same.rows.iter().enumerate() {
        if let (Some(was), Some(now)) = (*was, *now)
            && (row == 0 || old[was] == new[now])
        {
            (from[now], is_used[was]) = (Some(was), true);
        }
    }
    let mut left: HashMap<&[String], Vec<usize>> = HashMap::new();
    for (row, cells) in old.iter().enumerate().rev() {
        let mut words = cells.iter().filter(|text| *text != "=");
        if !is_used[row] && words.any(|text| text.contains(char::is_alphanumeric)) {
            left.entry(cells).or_default().push(row);
        }
    }
    let mut is_moved = false;
    for (from, cells) in from.iter_mut().zip(&new).filter(|(from, _)| from.is_none()) {
        if let Some(was) = left.get_mut(cells.as_slice()).and_then(Vec::pop) {
            (*from, is_used[was], is_moved) = (Some(was), true, true);
        }
    }
    for (was, now) in &same.rows {
        if let (Some(was), Some(now)) = (*was, *now)
            && from[now].is_none()
            && !is_used[was]
        {
            (from[now], is_used[was]) = (Some(was), true);
        }
    }
    is_moved.then_some(from)
}

/// Gives a section these rows, by where each one was, and says whether it could.
fn move_lines(book: &mut Book, id: Id, rows: &[Option<usize>]) -> bool {
    let Some(section) = book.doc.section(id) else {
        return false;
    };
    let (is_table, count) = (section.table().is_some(), section.size().0);
    let was = section.kept.of(true).clone();
    let keys = rows.iter().map(|from| match from {
        Some(from) => was.keys(*from as u32 + 1, 1)[0].0,
        None => book.doc.counters.new_lines(1)[0].0,
    });
    let mut now = Lines::from_keys(keys);
    if was.count() > count {
        // The empty rows below a grid.
        let below = was.keys(count + 1, was.count() - count);
        now.insert(rows.len() as u32 + 1, &below);
    }
    let steps = steps(&was, &now, true);
    // Only the records of a table can be put in any order at once.
    if !is_table && steps.iter().any(|op| matches!(op, LineOp::Order(_))) {
        return false;
    }
    let done = book.change("", |book| {
        steps.iter().try_for_each(|op| book.apply_line_op(id, op))
    });
    done.is_ok()
}

/// Only what a section says of how it looks and works, and not what is told by
/// itself.
fn only_look(written: Written, shared: &HashSet<String>) -> Written {
    let is_shared = |name: &str| shared.contains(&name.to_lowercase());
    match written {
        Written::Grid(grid) => Written::Grid(sheet_format::Grid {
            freeze: grid.freeze,
            plain: grid.plain,
            paper: grid.paper,
            looks: grid.looks,
            rules: grid.rules,
            things: grid.things,
            loops: grid.loops,
            varies: grid.varies,
            ..Default::default()
        }),
        Written::Text(_) => Written::Text(Default::default()),
        Written::Buttons(buttons) => Written::Buttons(sheet_format::Buttons {
            columns: buttons.columns,
            ..Default::default()
        }),
        Written::Charts(charts) => Written::Charts(sheet_format::Charts {
            charts: charts.charts,
            ..Default::default()
        }),
        Written::Table(table) => {
            let columns = table.columns.into_iter().filter(|c| is_shared(&c.name));
            Written::Table(sheet_format::Table {
                look: table.look,
                columns: columns
                    .map(|column| sheet_format::Column {
                        formula: None,
                        question: None,
                        ..column
                    })
                    .collect(),
                rules: table.rules,
                ..Default::default()
            })
        }
        Written::Report(report) => {
            let is_plain = |look: &Look| *look == Look::default();
            let columns = report.columns.into_iter();
            Written::Report(sheet_format::Report {
                columns: columns.filter(|(_, look)| !is_plain(look)).collect(),
                rules: report.rules,
                across: report.across,
                totals: report.totals,
                ..Default::default()
            })
        }
    }
}

/// The lines of a sheet that cannot be read, with their blocks and where they begin.
fn lines_of(tab: &Tab) -> Vec<(&str, usize, usize)> {
    let texts = tab.blocks.iter().enumerate();
    let texts = texts.filter_map(|(index, block)| match block {
        Block::Broken(text, _) => Some((index, &**text)),
        _ => None,
    });
    lines_in(texts)
}

fn lines_in<'a>(texts: impl Iterator<Item = (usize, &'a str)>) -> Vec<(&'a str, usize, usize)> {
    let lines = texts.flat_map(|(index, text)| {
        let start = move |line: &str| line.as_ptr() as usize - text.as_ptr() as usize;
        let lines = text.lines().filter(|line| !line.trim().is_empty());
        lines.map(move |line| (line, index, start(line)))
    });
    lines.collect()
}

struct Comparison<'a> {
    was: &'a Book,
    /// The earlier version with the rows, the columns and the names of the later
    /// one. Its results are not those that it had.
    shaped: &'a Book,
    now: &'a Book,
    changes: Vec<Change>,
}

/// Which section of two versions is which, and what is where in each.
fn pair_sections(was: &Book, now: &Book) -> Vec<Same> {
    // Which section is which.
    let mut same: Vec<(&Section, &Section)> = Vec::new();
    for section in now.doc.sections() {
        let old = was.doc.named(&section.name);
        if let Some(old) = old.filter(|old| same_kind(old, section)) {
            same.push((old, section));
        }
    }
    let known: HashSet<Id> = same.iter().map(|(_, now)| now.id).collect();
    let mut taken: HashSet<Id> = same.iter().map(|(was, _)| was.id).collect();
    let mut found: Vec<Same> = same
        .iter()
        .map(|(old, new)| pair_section((was, old), (now, new)))
        .collect();
    // One that has another name now, and is the only one like that in its sheet.
    let sheet_of = |book: &Book, id: Id| {
        let (tab, _) = book.doc.place(id)?;
        Some(book.doc.tabs[tab].id.clone())
    };
    for section in now.doc.sections().filter(|s| !known.contains(&s.id)) {
        let sheet = sheet_of(now, section.id);
        let mut like = was.doc.sections().filter(|old| {
            !taken.contains(&old.id)
                && same_kind(old, section)
                && now.doc.named(&old.name).is_none()
                && sheet_of(was, old.id) == sheet
        });
        let (Some(old), None) = (like.next(), like.next()) else {
            continue;
        };
        let pairs = pair_section((was, old), (now, section));
        let (a, b) = (was.typed_rows(old), now.typed_rows(section));
        let alike = pairs.rows.iter().filter(|pair| match pair {
            (Some(i), Some(j)) => a[*i] == b[*j] && a[*i].iter().any(|text| !text.is_empty()),
            _ => false,
        });
        if alike.count() * 2 >= a.len().max(b.len()) || section.report().is_some() {
            taken.insert(old.id);
            found.push(pairs);
        }
    }
    found
}

fn name_in(book: &Book, id: Id) -> Option<String> {
    book.doc.section(id).map(|section| section.name.clone())
}

/// Gives a book that says what the earlier version says the shape of the later one: its rows, its
/// columns and its names. What cannot be done is told as what it is then.
fn shape(book: &mut Book, was: &Book, now: &Book, found: &[Same], with_records: bool) {
    let shape = |book: &mut Book| {
        for same in found {
            let id = name_in(was, same.was).and_then(|name| Some(book.doc.named(&name)?.id));
            let (Some(id), Some(new)) = (id, name_in(now, same.now)) else {
                continue;
            };
            _ = book.rename_section(id, &new);
            for (column, _, new) in renamed(was, now, same) {
                _ = book.rename_column(id, column as u32 + 1, &new);
            }
            let section = now.doc.section(same.now);
            let moved = with_records.then(|| moved_rows(was, now, same)).flatten();
            let is_moved = moved.is_some_and(|rows| move_lines(book, id, &rows));
            if section.is_some_and(|section| section.grid().is_some()) {
                _ = book.change("", |book| {
                    if !is_moved {
                        follow_lines(book, id, &same.rows, true)?;
                    }
                    follow_lines(book, id, &same.columns, false)
                });
            } else if with_records
                && !is_moved
                && section.is_some_and(|section| section.table().is_some())
            {
                _ = book.change("", |book| follow_lines(book, id, &same.rows, true));
            }
        }
        Ok(())
    };
    _ = book.change("", shape);
}

impl Book {
    /// Makes it say what these files say, as somebody would who did it by hand: a row that came
    /// into a sheet is a new row, and what is below it is only moved.
    pub fn follow_files(&mut self, files: Vec<sheet_format::TabFile>) -> crate::Result<()> {
        if self.files()? == files {
            return Ok(());
        }
        let was = Self::open(&self.files()?);
        let now = Self::open(&files);
        self.change("", |book| {
            shape(book, &was, &now, &pair_sections(&was, &now), true);
            book.write_files(files);
            Ok(())
        })
    }
}

/// What a person changed between two versions of the sheets, and what followed
/// from that, in the order of the later version. The places are those in it.
/// `path` is where the folio is, from which both read files beside it.
pub fn compare(earlier: &Package, later: &Package, path: Option<&Path>) -> Vec<Change> {
    let open = |package: &Package| {
        let mut book = Book::open(&package.tabs);
        book.set_home_of(path, package);
        book
    };
    let was = open(earlier);
    let now = open(later);

    let found = pair_sections(&was, &now);

    // The earlier version in the shape of the later one.
    let is_whole = |pairs: &Pairs| {
        let mut pairs = pairs.iter();
        pairs.all(|pair| matches!(pair, (Some(_), Some(_))))
    };
    let is_changed = |same: &Same| {
        let section = now.doc.section(same.now).expect("a section of now");
        name_in(&was, same.was) != name_in(&now, same.now)
            || section.grid().is_some() && !(is_whole(&same.rows) && is_whole(&same.columns))
            || section.table().is_some() && !renamed(&was, &now, same).is_empty()
    };
    let shaped = found.iter().any(is_changed).then(|| {
        let mut book = open(earlier);
        shape(&mut book, &was, &now, &found, false);
        book
    });

    let mut comparison = Comparison {
        was: &was,
        shaped: shaped.as_ref().unwrap_or(&was),
        now: &now,
        changes: Vec::new(),
    };
    comparison.compare_sheets(&found);
    comparison.changes
}

/// The columns of a table that have another name now: where they were, and both
/// names.
fn renamed(was: &Book, now: &Book, same: &Same) -> Vec<(usize, String, String)> {
    let columns = |book: &Book, id: Id| {
        let section = book.doc.section(id);
        section.map_or(Vec::new(), |section| section.columns().to_vec())
    };
    let (old, new) = (columns(was, same.was), columns(now, same.now));
    let pairs = same.columns.iter();
    let pairs = pairs.filter_map(|(i, j)| {
        let (was, is) = (old.get((*i)?)?, new.get((*j)?)?);
        (was.name != is.name).then(|| ((*i).unwrap_or_default(), was.name.clone(), is.name.clone()))
    });
    pairs.collect()
}

impl Comparison<'_> {
    fn add(&mut self, part: Part, spot: Spot, before: impl Into<String>, after: impl Into<String>) {
        self.changes.push(Change {
            part,
            spot,
            about: String::new(),
            before: before.into(),
            after: after.into(),
            formulas: None,
            follows: matches!(part, Part::Result | Part::Records),
        });
    }

    fn compare_sheets(&mut self, found: &[Same]) {
        let (was, now) = (self.was, self.now);
        let mut left: Vec<&Tab> = was.doc.tabs.iter().collect();
        let mut first = None;
        let mut sheets = Vec::new();
        for tab in &now.doc.tabs {
            let old = (left.iter().position(|old| old.id == tab.id))
                .or_else(|| left.iter().position(|old| old.name == tab.name));
            sheets.push((tab, old.map(|old| left.remove(old))));
        }
        for (tab, old) in sheets {
            let file: Arc<str> = tab.file.as_str().into();
            let spot = Spot::Sheet(Arc::clone(&file));
            first.get_or_insert_with(|| spot.clone());
            match old {
                None => self.add(Part::Sheet, spot.clone(), "", &tab.name),
                Some(old) if old.name != tab.name => {
                    self.add(Part::Sheet, spot.clone(), &old.name, &tab.name);
                }
                Some(_) => {}
            }
            for section in tab.sections() {
                let here = Spot::Cells(section.name.as_str().into(), Cells::cell(1, 1));
                match found.iter().find(|same| same.now == section.id) {
                    Some(same) => self.compare_section(same, section),
                    // Everything in a new sheet is new.
                    None if old.is_some() => {
                        self.add(Part::Section, here, "", &section.name);
                    }
                    None => {}
                }
            }
            let Some(old) = old else {
                continue;
            };
            for section in old.sections() {
                if !found.iter().any(|same| same.was == section.id) {
                    self.add(Part::Section, spot.clone(), &section.name, "");
                }
            }
            self.compare_lines(&lines_of(old), &lines_of(tab), &file);
        }
        let spot = first.unwrap_or_else(|| Spot::Sheet("".into()));
        for tab in left {
            self.add(Part::Sheet, spot.clone(), &tab.name, "");
        }
    }

    fn compare_lines(
        &mut self,
        old: &[(&str, usize, usize)],
        new: &[(&str, usize, usize)],
        file: &Arc<str>,
    ) {
        let text = |lines: &[(&str, usize, usize)]| -> Vec<String> {
            lines.iter().map(|line| line.0.to_owned()).collect()
        };
        let (was, is) = (text(old), text(new));
        let deadline = Instant::now() + Duration::from_millis(500);
        for op in capture_diff_slices_deadline(Algorithm::Myers, &was, &is, Some(deadline)) {
            if matches!(op, DiffOp::Equal { .. }) {
                continue;
            }
            let (gone, come) = (op.old_range(), op.new_range());
            let at = new.get(come.start).or(new.last());
            let spot = match at {
                Some((line, block, start)) => {
                    let end = match come.is_empty() {
                        true => *start,
                        false => start + line.len(),
                    };
                    Spot::Text(Arc::clone(file), *block, *start..end)
                }
                None => Spot::Sheet(Arc::clone(file)),
            };
            self.add(Part::Text, spot, was[gone].join("\n"), is[come].join("\n"));
        }
    }

    fn compare_section(&mut self, same: &Same, section: &Section) {
        let (was, now) = (self.was, self.now);
        let old = was.doc.section(same.was).expect("a section of the earlier");
        let name: Arc<str> = section.name.as_str().into();
        let (rows, columns) = section.size();
        let all = Cells {
            row: 1,
            column: 1,
            last_row: rows.max(1),
            last_column: columns.max(1),
        };
        let here = Spot::Cells(Arc::clone(&name), Cells::cell(1, 1));
        let begun = self.changes.len();
        if old.name != section.name {
            self.add(Part::Section, here.clone(), &old.name, &section.name);
        }
        let sheet = |book: &Book, id| {
            let (tab, _) = book.doc.place(id).unwrap_or_default();
            (
                book.doc.tabs[tab].id.clone(),
                book.doc.tabs[tab].name.clone(),
            )
        };
        let (from, to) = (sheet(was, same.was), sheet(now, same.now));
        if from.0 != to.0 && from.1 != to.1 {
            self.add(Part::Place, here.clone(), from.1, to.1);
        }

        // Lines that came or went.
        let is_report = section.report().is_some();
        let lines = |text: &dyn Fn(usize) -> String, run: &Range<usize>| {
            let texts = run.clone().map(text).filter(|text| !text.is_empty());
            let mut texts: Vec<_> = texts.take(LINES + 1).collect();
            if texts.len() > LINES || run.len() > LINES && !texts.is_empty() {
                texts.truncate(LINES);
                if run.len() > LINES {
                    texts.push("…".into());
                }
            }
            texts.join("\n")
        };
        let row_cells = |first: usize, count: usize| Cells {
            row: first as u32 + 1,
            last_row: (first + count) as u32,
            ..all
        };
        if !is_report {
            for run in gone(&same.rows) {
                let text = lines(
                    &|row| was.row_text(same.was, row + 1, old.size().1 as usize),
                    &run,
                );
                let at = Cells::cell(missed_at(&same.rows, run.start) as u32 + 1, 1);
                if !text.is_empty() {
                    let spot = Spot::Cells(Arc::clone(&name), at);
                    self.add(Part::Rows(run.len() as u32), spot, text, "");
                }
            }
            for run in come(&same.rows) {
                let text = lines(
                    &|row| now.row_text(same.now, row + 1, columns as usize),
                    &run,
                );
                if !text.is_empty() {
                    let spot = Spot::Cells(Arc::clone(&name), row_cells(run.start, run.len()));
                    self.add(Part::Rows(run.len() as u32), spot, "", text);
                }
            }
        }
        for run in gone(&same.columns) {
            let text = lines(
                &|at| was.column_text(same.was, at + 1, old.size().0 as usize),
                &run,
            );
            let at = Cells::cell(1, missed_at(&same.columns, run.start) as u32 + 1);
            if !text.is_empty() {
                let spot = Spot::Cells(Arc::clone(&name), at);
                self.add(Part::Columns(run.len() as u32), spot, text, "");
            }
        }
        for run in come(&same.columns) {
            let text = lines(&|at| now.column_text(same.now, at + 1, rows as usize), &run);
            if !text.is_empty() {
                let cells = Cells {
                    column: run.start as u32 + 1,
                    last_column: run.end as u32,
                    ..all
                };
                let spot = Spot::Cells(Arc::clone(&name), cells);
                self.add(Part::Columns(run.len() as u32), spot, "", text);
            }
        }

        let column_spot =
            |column: usize| Spot::Cells(Arc::clone(&name), Cells::cell(1, column as u32 + 1));
        if section.table().is_some() {
            for (column, before, after) in renamed(was, now, same) {
                let at = same.columns.iter().find(|pair| pair.0 == Some(column));
                let at = at.and_then(|pair| pair.1).unwrap_or_default();
                self.add(Part::Column, column_spot(at), before, after);
            }
        }
        let shaped = self.shaped;
        let of_shaped = shaped.doc.named(&section.name).map(|section| section.id);
        // It did not get its name there, which happens only if it cannot.
        let shaped_id = of_shaped.unwrap_or(same.was);
        self.compare_columns(same, section, &column_spot);
        self.compare_cells(same, section, shaped_id, &name);

        // What a section says of itself.
        let set = |list: Vec<String>| list.into_iter().collect::<HashSet<_>>();
        let (checked, checks) = (shaped.checks(shaped_id), now.checks(same.now));
        for check in &checked {
            if !set(checks.clone()).contains(check) {
                self.add(Part::Check, here.clone(), check, "");
            }
        }
        for check in &checks {
            if !set(checked.clone()).contains(check) {
                self.add(Part::Check, here.clone(), "", check);
            }
        }
        let (named, names) = (shaped.names(shaped_id), now.names(same.now));
        let find = |names: &[(String, String)], name: &str| {
            let mut names = names.iter();
            names
                .find(|(other, _)| other == name)
                .map(|(_, of)| of.clone())
        };
        let write = |name: &str, of: &str| format!("{name} = {of}");
        for (name, of) in &named {
            match find(&names, name) {
                Some(now) if now == *of => {}
                now => {
                    let now = now.map_or(String::new(), |of| write(name, &of));
                    self.add(Part::Name, here.clone(), write(name, of), now);
                }
            }
        }
        for (name, of) in &names {
            if find(&named, name).is_none() {
                self.add(Part::Name, here.clone(), "", write(name, of));
            }
        }
        if let (Some(before), Some(after)) = (old.words(), section.words())
            && let Some((tab, block)) = now.doc.place(section.id)
        {
            let lines = |text| lines_in(std::iter::once((block, text)));
            let file = now.doc.tabs[tab].file.as_str().into();
            self.compare_lines(&lines(before), &lines(after), &file);
        }
        if let (Kind::Report(was), Kind::Report(now)) = (&old.kind, &section.kind) {
            let question = |report: &crate::Report| {
                let note = report.note.as_ref().map(|note| note.question.clone());
                note.unwrap_or_else(|| report.sql.clone())
            };
            let (before, after) = (question(was), question(now));
            if before != after {
                self.add(Part::Question, here.clone(), before, after);
            }
            let formulas = [(shaped, shaped_id), (self.now, same.now)]
                .map(|(book, id)| book.report_formula(id).unwrap_or_default());
            if formulas[0] != formulas[1] {
                let [before, after] = formulas;
                self.add(Part::Formula, here.clone(), before, after);
            }
        }
        let shared: HashSet<String> = (same.columns.iter())
            .filter_map(|(was, now)| was.and(section.columns().get((*now)?)))
            .map(|column| column.name.to_lowercase())
            .collect();
        let looks = [(shaped, shaped_id), (now, same.now)].map(|(book, id)| {
            book.written(id)
                .map(|written| only_look(written, &shared))
                .ok()
        });
        if looks[0] != looks[1] {
            self.add(Part::Look, Spot::Cells(name, all), "", "");
        }
        // Of each section first what somebody did.
        self.changes[begun..].sort_by_key(|change| change.follows);
    }

    /// The formulas and the questions of the columns of a table.
    fn compare_columns(&mut self, same: &Same, section: &Section, spot: &dyn Fn(usize) -> Spot) {
        if section.table().is_none() {
            return;
        }
        let (shaped, now) = (self.shaped, self.now);
        let Some(old) = shaped.doc.named(&section.name) else {
            return;
        };
        let asked = |section: &Section| {
            let question = section.table().and_then(|table| table.question.clone());
            question.unwrap_or_default()
        };
        let (before, after) = (asked(old), asked(section));
        if before != after {
            self.add(Part::Question, spot(0), before, after);
        }
        for (place, column) in section.columns().iter().enumerate() {
            let is = |other: &crate::Column| other.name.eq_ignore_ascii_case(&column.name);
            let Some(at) = old.columns().iter().position(is) else {
                continue;
            };
            let formula = |book: &Book, id, column: usize| {
                book.column_formula(id, column as u32 + 1)
                    .unwrap_or_default()
            };
            let (before, after) = (formula(shaped, old.id, at), formula(now, same.now, place));
            if before != after {
                self.add(Part::Formula, spot(place), before, after);
                self.about_last(&column.name);
            }
            let question = |column: &crate::Column| column.question.clone().unwrap_or_default();
            let (before, after) = (question(&old.columns()[at]), question(column));
            if before != after {
                self.add(Part::Question, spot(place), before, after);
                self.about_last(&column.name);
            }
        }
    }

    fn about_last(&mut self, about: &str) {
        if let Some(change) = self.changes.last_mut() {
            change.about = about.into();
        }
    }

    fn compare_cells(&mut self, same: &Same, section: &Section, shaped_id: Id, name: &Arc<str>) {
        let (was, shaped, now) = (self.was, self.shaped, self.now);
        let is_grid = section.grid().is_some();
        let is_report = section.report().is_some();
        let first = Spot::Cells(Arc::clone(name), Cells::cell(1, 1));
        // The results are others each time.
        let by_chance = now.sections_by_chance().contains(&section.id);
        if is_report {
            let old = was.doc.section(same.was).expect("a section of the earlier");
            let records = |section: &Section| section.size().0.saturating_sub(1).to_string();
            let (before, after) = (records(old), records(section));
            if before != after {
                if !by_chance {
                    self.add(Part::Records, first, before, after);
                }
                return;
            }
        }
        let calculated: Vec<bool> = (section.columns().iter())
            .map(|column| column.is_calculated())
            .collect();
        let of_shaped = Words::new(&shaped.doc);
        let of_now = Words::new(&now.doc);
        let (mut typed, mut results) = (0, 0);
        for (was_row, row) in &same.rows {
            let (Some(was_row), Some(row)) = (*was_row, *row) else {
                continue;
            };
            // The names of the columns are told by themselves.
            if !is_grid && row == 0 {
                continue;
            }
            for (was_column, column) in &same.columns {
                let (Some(was_column), Some(column)) = (*was_column, *column) else {
                    continue;
                };
                let old = (was_row as u32 + 1, was_column as u32 + 1);
                let new = (row as u32 + 1, column as u32 + 1);
                let values = [
                    was.value(same.was, old.0, old.1),
                    now.value(same.now, new.0, new.1),
                ];
                let is_same = is_nearly(&plain(&values[0]), &plain(&values[1]));
                let is_result = is_report || calculated.get(column).copied().unwrap_or_default();
                // Somebody wrote it, or it followed.
                let mut formulas = None;
                let mut follows = is_result;
                if !is_result {
                    let there = if is_grid { new } else { old };
                    let [before, after] = [
                        shaped.input_with(&of_shaped, shaped_id, there.0, there.1),
                        now.input_with(&of_now, same.now, new.0, new.1),
                    ];
                    let is_formula = |input: &Input| matches!(input, Input::Formula(_));
                    if is_formula(&before) || is_formula(&after) {
                        follows = before == after;
                        formulas = (!follows).then(|| (before.write(), after.write()));
                    } else {
                        // What a formula fills holds nothing itself.
                        follows = before == Input::Empty && after == Input::Empty;
                    }
                }
                if is_same && formulas.is_none() || follows && by_chance {
                    continue;
                }
                let (count, most) = match follows {
                    true => (&mut results, RESULTS),
                    false => (&mut typed, TYPED),
                };
                *count += 1;
                if *count <= most {
                    self.add_cell(same, section, (old, new), &values, formulas, follows, name);
                }
            }
        }
        for (count, most, follows) in [(typed, TYPED, false), (results, RESULTS, true)] {
            if count > most {
                self.add(Part::More(count - most), first.clone(), "", "");
                self.changes.last_mut().expect("just added").follows = follows;
            }
        }
    }

    fn add_cell(
        &mut self,
        same: &Same,
        section: &Section,
        (old, new): ((u32, u32), (u32, u32)),
        values: &[Input; 2],
        formulas: Option<(String, String)>,
        follows: bool,
        name: &Arc<str>,
    ) {
        let mut before = self.was.shown_text(same.was, old.0, old.1);
        let mut after = self.now.shown_text(same.now, new.0, new.1);
        if before == after && formulas.is_none() {
            // The format hides it.
            if follows {
                return;
            }
            (before, after) = (plain(&values[0]).write(), plain(&values[1]).write());
        }
        self.changes.push(Change {
            part: if follows { Part::Result } else { Part::Cell },
            spot: Spot::Cells(Arc::clone(name), Cells::cell(new.0, new.1)),
            about: self.now.about(section, new.0, new.1),
            before,
            after,
            formulas,
            follows,
        });
    }
}

/// A value without its format.
fn plain(value: &Input) -> Input {
    match value {
        Input::Number(number, _) => Input::Number(*number, None),
        value => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use sheet_format::{Package, TabFile, cell_name};

    use super::*;

    const TERMS: &str = "::: grid Terms\nname Price = B4\n\n| Profit | 200 | of the last year\n| Multiple | 4\n| Debt | 50\n| Price | =B1*B2-B3\n:::\n\n::: table Payments\nDue\nShare {number}\nAmount {number} = Price * Share\n\n| May | 0.5\n| June | 0.5\n:::\n";

    fn package(texts: &[&str]) -> Package {
        let tabs = texts.iter().enumerate().map(|(index, text)| TabFile {
            id: format!("{index}"),
            file: format!("Sheet {index}.fsheet"),
            name: format!("Sheet {index}"),
            text: (*text).into(),
            ..Default::default()
        });
        let mut package = Package::default();
        package.tabs = tabs.collect();
        package
    }

    /// Each change on a line: `~` before what only followed.
    fn told(old: &str, new: &str) -> Vec<String> {
        let changes = compare(&package(&[old]), &package(&[new]), None);
        let lines = changes.iter().map(|change| {
            let place = match &change.spot {
                Spot::Sheet(file) => file.to_string(),
                Spot::Cells(name, cells) => {
                    format!("{name}!{}", cell_name(cells.row, cells.column))
                }
                Spot::Text(_, block, range) => format!("text {block} {range:?}"),
            };
            let formulas = change.formulas.as_ref();
            let formulas = formulas.map_or(String::new(), |(a, b)| format!(" [{a} > {b}]"));
            format!(
                "{}{:?} {place} ({}): {} > {}{formulas}",
                if change.follows { "~" } else { "" },
                change.part,
                change.about,
                change.before,
                change.after,
            )
        });
        lines.collect()
    }

    #[test]
    fn what_was_typed_comes_before_what_followed() {
        assert_eq!(told(TERMS, TERMS), Vec::<String>::new());
        assert_eq!(
            told(TERMS, &TERMS.replace("200", "210")),
            [
                "Cell Terms!B1 (Profit): 200 > 210",
                "~Result Terms!B4 (Price): 750 > 790",
                "~Result Payments!C2 (May · Amount): 375 > 395",
                "~Result Payments!C3 (June · Amount): 375 > 395",
            ]
        );
    }

    #[test]
    fn a_new_row_changes_no_formula_by_itself() {
        let new = TERMS
            .replace("name Price = B4", "name Price = B5")
            .replace("| Debt | 50\n", "| Growth | 0\n| Debt | 50\n")
            .replace("=B1*B2-B3", "=B1*B2-B4");
        assert_eq!(told(TERMS, &new), ["Rows(1) Terms!A3 ():  > Growth · 0"]);
        assert_eq!(told(&new, TERMS), ["Rows(1) Terms!A3 (): Growth · 0 > "]);
        // With a change in the row that moved, and in its formula.
        let both = new
            .replace("Debt | 50", "Debt | 60")
            .replace("-B4", "-B4+B3");
        assert_eq!(
            told(TERMS, &both)[..3],
            [
                "Rows(1) Terms!A3 ():  > Growth · 0",
                "Cell Terms!B4 (Debt): 50 > 60",
                "Cell Terms!B5 (Price): 750 > 740 [=B1*B2-B4 > =B1*B2-B4+B3]",
            ]
        );
    }

    #[test]
    fn a_new_column_and_new_records_are_told_once() {
        let new = TERMS
            .replace("| Profit | 200", "| Profit | a | 200")
            .replace("| Multiple | 4", "| Multiple | b | 4")
            .replace("| Debt | 50", "| Debt | c | 50")
            .replace("| Price | =B1*B2-B3", "| Price |  | =C1*C2-C3")
            .replace("= B4", "= C4");
        assert_eq!(told(TERMS, &new), ["Columns(1) Terms!B1 ():  > a · b · c"]);
        let more = TERMS.replace("| June | 0.5\n", "| June | 0.25\n| July | 0.25\n");
        assert_eq!(
            told(TERMS, &more),
            [
                "Rows(1) Payments!A4 ():  > July · 0.25 · 187.5",
                "Cell Payments!B3 (June · Share): 0.5 > 0.25",
                "~Result Payments!C3 (June · Amount): 375 > 187.5",
            ]
        );
    }

    #[test]
    fn another_name_is_not_another_formula() {
        let new = TERMS
            .replace("grid Terms", "grid Deal")
            .replace("Share {number}", "Part {number}")
            .replace("Price * Share", "Price * Part");
        assert_eq!(
            told(TERMS, &new),
            [
                "Section Deal!A1 (): Terms > Deal",
                "Column Payments!B1 (): Share > Part",
            ]
        );
        assert_eq!(
            told(TERMS, &TERMS.replace("Price * Share", "Price * Share * 2")),
            [
                "Formula Payments!C1 (Amount): Price*Share > Price*Share*2",
                "~Result Payments!C2 (May · Amount): 375 > 750",
                "~Result Payments!C3 (June · Amount): 375 > 750",
            ]
        );
    }

    #[test]
    fn texts_looks_and_sections_are_told() {
        let old = format!("The price.\n\n{TERMS}");
        let new = old
            .replace("The price.", "The price of the shares.")
            .replace("\nname", "\nB1 {bold}\nname");
        assert_eq!(
            told(&old, &new),
            [
                "Look Terms!A1 ():  > ",
                "Text text 0 0..24 (): The price. > The price of the shares."
            ]
        );
        let table = TERMS.find("::: table").unwrap();
        assert_eq!(
            told(TERMS, &TERMS[..table]),
            ["Section Sheet 0.fsheet (): Payments > "]
        );
        let changes = compare(&package(&[TERMS]), &package(&[TERMS, "Notes.\n"]), None);
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].part, &*changes[0].after),
            (Part::Sheet, "Sheet 1")
        );
    }

    #[test]
    fn a_large_table_is_compared_in_a_moment() {
        let records = |other: bool| {
            let mut text =
                String::from("::: table Big\nName\nCount {number}\nTwice {number} = Count * 2\n\n");
            for row in 0..20_000 {
                if !(other && row % 1000 == 7) {
                    let count = if other && row % 500 == 3 { 0 } else { row };
                    text += &format!("| Record {row} | {count}\n");
                }
            }
            text + ":::\n"
        };
        let begun = Instant::now();
        let changes = told(&records(false), &records(true));
        let rows = changes.iter().filter(|line| line.starts_with("Rows(1)"));
        assert_eq!((rows.count(), changes.len()), (20, 20 + 40 + 40));
        assert!(begun.elapsed() < Duration::from_secs(20));
    }
}
