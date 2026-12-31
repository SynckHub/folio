//! What one of two people typed where the other one put something that leaves no room for it: a
//! formula for the whole column, joined cells, or a table that shows a formula for other values.
//! Only one of the two can stay, unless what was typed is seen anyway. That is known when both
//! are together.

use std::{collections::HashSet, rc::Rc};

use folio_format::settle::{Choose, Clash, Side};
use sheet_format::{Area, Cells, Input, MAX_COLUMNS, MAX_ROWS};

use super::{
    States, common_cells, content_at, entry_text, fact_place, in_section,
    review::{is_told_by_cells, shown},
    tab_of,
};
use crate::{
    book::{Book, Step},
    change::{
        BookChange, Content, Entry, Fact, List, SectionChange, lines::Way, make::replaced,
        respell::Moved, reversal::leave,
    },
    doc::{Id, Section},
    words::{At, Words},
};

/// A cell by the keys of its row and its column.
type Place = (u64, u64);

/// What takes the place of what was typed, as it is in the state of who did it.
enum Over {
    /// The formula of a column, which has this key.
    Column(u32, String),
    Joined(Cells),
    /// Which one it was, if it is not new, and what it says.
    Table(Cells, Option<u32>, Entry),
}

/// What one of them typed, and what the other one put over it.
pub(super) struct Typed {
    id: Id,
    over: Over,
    /// Who put it there.
    by: Side,
    /// All that can come to be under it.
    values: Rc<Vec<(Place, Input)>>,
    /// What theirs typed there and is asked about here, and not by itself, as mine left no room
    /// for it.
    known: Vec<Place>,
    /// What mine has in the first of the cells that it joined.
    first: Input,
    /// Whether it is asked about in a review, also if nothing is lost.
    is_alone: bool,
}

impl Typed {
    /// Whether a change still does it.
    fn is_in(&self, change: &BookChange, step: &Step) -> bool {
        let Some(section) = step.doc.section(self.id) else {
            return false;
        };
        let mut sections = change.sections.iter();
        let there = sections.find(|there| there.name == section.name);
        there.is_some_and(|there| match &self.over {
            Over::Column(key, _) => column_of(section, *key).is_some_and(|column| {
                let mut facts = there.facts.iter();
                facts.any(|fact| matches!(fact, Fact::Formula(of, Some(_)) if *of == column))
            }),
            Over::Joined(cells) => there.merges.contains(&(*cells, true)),
            Over::Table(_, of, entry) => {
                let lists = there.lists.iter().filter(|(list, _)| *list == List::Varies);
                let mut puts = lists.flat_map(|(_, list)| &list.put);
                puts.any(|put| put.of == *of && put.entry.as_ref() == Some(entry))
            }
        })
    }

    fn text(&self) -> String {
        match &self.over {
            Over::Column(_, formula) => formula.clone(),
            Over::Joined(cells) => cells.to_string(),
            Over::Table(_, _, entry) => entry_text(entry),
        }
    }
}

/// The number of a column of a table by its key.
fn column_of(section: &Section, key: u32) -> Option<u32> {
    let mut columns = section.columns().iter();
    Some(columns.position(|there| there.key == key)? as u32 + 1)
}

fn place_of(section: &Section, (row, column): (u32, u32)) -> Option<Place> {
    let key = |rows: bool, line: u32| Some(section.kept.of(rows).keys(line, 1).first()?.0);
    let column = match section.columns() {
        [] => key(false, column)?,
        columns => columns.get(column as usize - 1)?.key.into(),
    };
    Some((key(true, row)?, column))
}

fn cell_of(section: &Section, (row, column): Place) -> Option<(u32, u32)> {
    let column = match section.columns() {
        [] => section.kept.columns.position(column)?,
        _ => column_of(section, column as u32)?,
    };
    Some((section.kept.rows.position(row)?, column))
}

/// Where cells of a grid are in another state, from the first of them that is there to the last
/// one, with what came between them.
fn stretched(from: &Section, to: &Section, cells: Cells) -> Option<Cells> {
    let ends = |rows: bool, first: u32, last: u32| {
        let runs = Way::new(from.kept.of(rows), to.kept.of(rows)).split(first, last);
        let first = runs.iter().map(|run| run.0).min()?;
        Some((first, runs.iter().map(|run| run.1).max()?))
    };
    let (row, last_row) = ends(true, cells.row, cells.last_row)?;
    let (column, last_column) = ends(false, cells.column, cells.last_column)?;
    Some(Cells {
        row,
        column,
        last_row,
        last_column,
    })
}

fn is_about(fact: &Fact, column: u32) -> bool {
    matches!(fact, Fact::Formula(of, _) | Fact::Question(of, _) if *of == column)
}

fn is_nothing(content: &Content) -> bool {
    matches!(content, Content::Empty(()))
}

/// The cells of some in which a change puts something.
fn cells_put(change: &SectionChange, within: Cells) -> Vec<(u32, u32)> {
    let mut all = Vec::new();
    for (cells, contents) in &change.cells {
        if contents.iter().all(is_nothing) || !cells.intersects(&within) {
            continue;
        }
        let there = common_cells(*cells, within);
        all.extend(there.iter().filter(|at| match contents.len() {
            1 => true,
            _ => !is_nothing(&content_at(*cells, contents, *at)),
        }));
    }
    all.sort_unstable();
    all
}

/// All the records of a column.
fn records(section: &Section, column: u32) -> Cells {
    Cells {
        row: 2,
        column,
        last_row: section.size().0.max(2),
        last_column: column,
    }
}

/// What a change says of some cells: what is in them, and the format that came with it.
pub(super) fn said_in(change: &SectionChange, cells: Cells) -> SectionChange {
    let looks = change
        .looks
        .iter()
        .filter(|(there, _)| there.intersects(&cells) && is_told_by_cells(change, there));
    SectionChange {
        cells: vec![(cells, vec![Content::Empty(())])],
        answers: cells
            .iter()
            .map(|(row, column)| (Cells::cell(row, column), None))
            .collect(),
        looks: looks.map(|(_, patch)| (cells, patch.clone())).collect(),
        ..Default::default()
    }
}

/// Takes out of a change of `step` what is in some cells.
fn leave_cells(
    change: &mut SectionChange,
    id: Id,
    step: &Step,
    cells: impl Iterator<Item = (u32, u32)>,
) {
    let mut lost = SectionChange::default();
    for (row, column) in cells {
        lost.add(said_in(change, Cells::cell(row, column)));
    }
    let still = Moved::new((*step.doc).clone(), (*step.doc).clone());
    leave(change, &lost, id, &still, (step, step));
}

/// Takes out of what is asked of theirs alone in a section what is asked later.
pub(super) fn leave_for_later(
    all: &[Typed],
    section: &Section,
    was_calculated: impl Fn(u32) -> bool,
    alone: &mut SectionChange,
) -> SectionChange {
    let mut known = SectionChange::default();
    for one in all.iter().filter(|one| one.id == section.id) {
        for (row, column) in one.known.iter().filter_map(|at| cell_of(section, *at)) {
            known.add(said_in(alone, Cells::cell(row, column)));
        }
        if one.by == Side::Mine {
            continue;
        }
        match &one.over {
            Over::Column(key, _) => {
                let column = column_of(section, *key);
                known
                    .facts
                    .extend(column.map(|column| Fact::Formula(column, None)));
            }
            Over::Joined(cells) => alone.merges.retain(|there| *there != (*cells, true)),
            Over::Table(_, of, entry) => {
                let lists = alone.lists.iter_mut();
                let lists = lists.filter(|(list, _)| *list == List::Varies);
                for put in lists.flat_map(|(_, list)| &mut list.put) {
                    if put.of == *of && put.entry.as_ref() == Some(entry) {
                        put.entry = None;
                    }
                }
            }
        }
    }
    // What they typed in a calculated column comes with that it is not calculated.
    for (column, there) in (1..).zip(section.columns()) {
        if !there.is_calculated() && was_calculated(there.key) {
            let nothing = vec![Content::Empty(())];
            known.cells.push((records(section, column), nothing));
        }
    }
    known
}

/// Says of what theirs alone put over something that it is asked about later.
pub(super) fn are_alone(all: &mut [Typed], alone: &BookChange, theirs: &Step) {
    for one in all {
        one.is_alone = one.by == Side::Theirs && one.is_in(alone, theirs);
    }
}

impl Book {
    pub(super) fn typed_over(
        &mut self,
        states: &States,
        own: &BookChange,
        other: &BookChange,
        is_review: bool,
    ) -> Vec<Typed> {
        let (mine, theirs) = ((states.mine, own), (states.theirs, other));
        let mut all = Vec::new();
        for (by, one, there) in [(Side::Mine, mine, theirs), (Side::Theirs, theirs, mine)] {
            let ((put, change), (typed, there)) = (one, there);
            let others = [put, typed].map(|step| replaced(&states.base.doc, &step.doc));
            for one in &change.sections {
                let Some(section) = put.doc.named(&one.name) else {
                    continue;
                };
                let id = section.id;
                let is_other = others.iter().any(|others| others.contains(&id));
                let with = typed.doc.section(id).filter(|_| !is_other);
                let with = with.filter(|_| states.base.doc.section(id).is_some());
                let said = with.and_then(|with| {
                    let mut sections = there.sections.iter();
                    Some((with, sections.find(|there| there.name == with.name)?))
                });
                let Some((with, said)) = said else {
                    continue;
                };
                let is_as_there = section.kept.rows == with.kept.rows
                    && section.kept.columns == with.kept.columns;
                let mut everything = None;
                for over in overs(one, section) {
                    let mut value = |cells: Cells| {
                        let cells = cells_put(said, cells);
                        Rc::new(self.values_typed(states.base, typed, with, cells))
                    };
                    let values = match &over {
                        Over::Column(key, _) => {
                            let column = column_of(with, *key);
                            // What both say of the column is a question already.
                            let column = column.filter(|column| {
                                !said.facts.iter().any(|fact| is_about(fact, *column))
                            });
                            column.map(|column| value(records(with, column)))
                        }
                        Over::Joined(cells) | Over::Table(cells, ..) if is_as_there => {
                            Some(value(*cells))
                        }
                        // Where the lines of both come to be is only known when they are together.
                        _ => {
                            let all = everything.get_or_insert_with(|| {
                                value(Cells {
                                    row: 1,
                                    column: 1,
                                    last_row: MAX_ROWS,
                                    last_column: MAX_COLUMNS,
                                })
                            });
                            Some(Rc::clone(all))
                        }
                    };
                    let Some(values) = values.filter(|values| !values.is_empty()) else {
                        continue;
                    };
                    let mut one = Typed {
                        id,
                        over,
                        by,
                        values,
                        known: Vec::new(),
                        first: Input::Empty,
                        is_alone: false,
                    };
                    if is_review && by == Side::Mine {
                        self.know(states, &mut one);
                    }
                    all.push(one);
                }
            }
        }
        all
    }

    /// Finds what theirs typed where mine left no room for it.
    fn know(&mut self, states: &States, one: &mut Typed) {
        let docs = [states.mine, states.base].map(|step| step.doc.section(one.id));
        let [Some(section), Some(base)] = docs else {
            return;
        };
        let (cells, first) = match &one.over {
            Over::Column(..) => return,
            Over::Table(cells, ..) => (*cells, None),
            Over::Joined(cells) => (*cells, Some((cells.row, cells.column))),
        };
        if let Some((row, column)) = first {
            self.go_to(states.mine.clone());
            let words = Words::new(&states.mine.doc);
            one.first = self.input_with(&words, one.id, row, column);
            if one.first == Input::Empty {
                return;
            }
        }
        let places = one.values.iter().map(|(at, _)| *at);
        let places = places.filter(|at| {
            let there = cell_of(section, *at).filter(|there| Some(*there) != first);
            there.is_some_and(|(row, column)| cells.contains(row, column))
                && cell_of(base, *at).is_some()
        });
        one.known = places.collect();
    }

    /// What there is in some cells of a state, but for what only stays of a table that showed it.
    fn values_typed(
        &mut self,
        base: &Step,
        step: &Step,
        section: &Section,
        cells: Vec<(u32, u32)>,
    ) -> Vec<(Place, Input)> {
        if cells.is_empty() {
            return Vec::new();
        }
        self.go_to(step.clone());
        let words = Words::new(&step.doc);
        let values = cells.into_iter().filter_map(|(row, column)| {
            let input = self.input_with(&words, section.id, row, column);
            Some((place_of(section, (row, column))?, input))
        });
        let mut values: Vec<(Place, Input)> = values.collect();
        let was = base.doc.section(section.id);
        if let Some(was) = was.filter(|was| was.grid().is_some_and(|it| !it.varies.is_empty())) {
            self.go_to(base.clone());
            let shown = self.shown_only(was);
            values.retain(|(at, typed)| {
                let at = cell_of(was, *at);
                let at = at.filter(|at| shown.iter().any(|cells| cells.contains(at.0, at.1)));
                at.is_none_or(|at| !self.shows(section.id, at, typed))
            });
        }
        values
    }

    /// Whether a cell shows a value.
    fn shows(&self, id: Id, (row, column): (u32, u32), typed: &Input) -> bool {
        let cell = self.worksheet(id).cell(row as i32, column as i32);
        let value = cell
            .as_ref()
            .map_or(Input::Empty, |cell| self.value_of(cell));
        let is_same = match (&value, typed) {
            (Input::Number(a, _), Input::Number(b, _)) => a == b,
            // In a column of texts.
            (_, Input::Text(text)) => value == *typed || value.write() == *text,
            _ => value == *typed,
        };
        is_same && (self.calculates || cell.is_none_or(|cell| !cell.has_formula()))
    }

    /// Of what was typed, that which is not seen now that both are together, and of what is known
    /// that over which there is nothing.
    fn lost(
        &self,
        states: &States,
        one: &Typed,
        [own, other]: [&BookChange; 2],
    ) -> [Vec<Place>; 2] {
        let id = one.id;
        let Some(section) = self.doc().section(id) else {
            return Default::default();
        };
        // That a row went is a question of its own.
        let there = |at: Place| cell_of(section, at);
        let (cells, is_joined) = match &one.over {
            Over::Column(key, _) => {
                let column = column_of(section, *key);
                if !column.is_some_and(|at| section.columns()[at as usize - 1].is_calculated()) {
                    return Default::default();
                }
                let lost = one.values.iter().filter(|(at, typed)| {
                    there(*at).is_some_and(|cell| !self.shows(id, cell, typed))
                });
                return [lost.map(|(at, _)| *at).collect(), Vec::new()];
            }
            Over::Joined(cells) => (*cells, true),
            Over::Table(cells, ..) => (*cells, false),
        };
        let (put, typed, over, change) = match one.by {
            Side::Mine => (states.mine, states.theirs, own, other),
            Side::Theirs => (states.theirs, states.mine, other, own),
        };
        if !one.is_in(over, put) {
            return [Vec::new(), one.known.clone()];
        }
        let put = put.doc.section(id).expect("both have it");
        let from = typed.doc.section(id).expect("both have it");
        let mut sections = change.sections.iter();
        let Some(change) = sections.find(|there| there.name == from.name) else {
            return Default::default();
        };
        let Some(area) = stretched(put, section, cells) else {
            return Default::default();
        };
        let blocks = match is_joined {
            true => self.merges(id),
            false => self.shown_only(section),
        };
        let (mut lost, mut free) = (Vec::new(), Vec::new());
        let mut taken: HashSet<(u32, u32)> = HashSet::new();
        let known: HashSet<Place> = one.known.iter().copied().collect();
        for (at, value) in one.values.iter() {
            let Some(cell) = there(*at) else {
                continue;
            };
            let is_known = known.contains(at);
            let mut blocks = blocks.iter().filter(|block| block.intersects(&area));
            let Some(block) = blocks.find(|block| block.contains(cell.0, cell.1)) else {
                free.extend(is_known.then_some(*at));
                continue;
            };
            // It can have been taken out since.
            let was = cell_of(from, *at).map(|(row, column)| Cells::cell(row, column));
            if was.is_none_or(|was| cells_put(change, was).is_empty()) {
                continue;
            }
            let first = (block.row, block.column);
            let is_seen = match is_joined {
                false => self.shows(id, cell, value),
                // One cell shows one of them.
                true if cell == first => {
                    taken.insert(first);
                    true
                }
                true => {
                    let is_there = !is_known || one.first == *value;
                    is_there && self.holds(typed, id, first, value) && taken.insert(first)
                }
            };
            if !is_seen {
                lost.push(*at);
            }
        }
        [lost, free]
    }

    /// Whether a cell holds or shows what is typed in one of another state.
    fn holds(&self, step: &Step, id: Id, (row, column): (u32, u32), typed: &Input) -> bool {
        if let Input::Formula(formula) = typed {
            let moved = Moved::new((*step.doc).clone(), self.doc().clone());
            let formula = Input::Formula(moved.formula(formula, At::Cell(id)));
            return self.input_with(&Words::new(self.doc()), id, row, column) == formula;
        }
        let there = self.input_with(&Words::new(self.doc()), id, row, column);
        there == *typed || self.shows(id, (row, column), typed)
    }

    /// Asks where something that was typed is lost, and in a review about each other thing that
    /// theirs put over something. What is refused is taken out of its change. Says whether
    /// something was.
    pub(super) fn settle_typed(
        &mut self,
        states: &States,
        all: &mut Vec<Typed>,
        [own, other]: [&mut BookChange; 2],
        is_review: bool,
        choose: &mut Choose<'_>,
    ) -> bool {
        let now = self.now();
        let mut is_less = false;
        for is_alone in [false, true] {
            if is_alone && is_less {
                break;
            }
            self.go_back_to(&now);
            let lost = all.iter().map(|one| self.lost(states, one, [own, other]));
            let lost: Vec<[Vec<Place>; 2]> = lost.collect();
            for (one, [mut places, free]) in std::mem::take(all).into_iter().zip(lost) {
                let (put, typed) = match one.by {
                    Side::Mine => (states.mine, states.theirs),
                    Side::Theirs => (states.theirs, states.mine),
                };
                let is_column = matches!(one.over, Over::Column(..));
                if is_alone && !one.known.is_empty() {
                    // What is seen anyway is not needed, and what is free is as any other cell.
                    let mut places = one.known.clone();
                    places.retain(|at| {
                        !free.contains(at) || !self.is_taken(states, &one, *at, choose)
                    });
                    is_less |= leave_values(other, one.id, typed, &places);
                    continue;
                }
                if places.is_empty() != is_alone || is_alone && !one.is_alone {
                    all.push(one);
                    continue;
                }
                if is_alone {
                    places = one.values.iter().map(|(at, _)| *at).collect();
                }
                let clash = Clash {
                    part: tab_of(&states.base.doc, one.id),
                    is_alone,
                    ..self.asked_of(states, &one, &places, is_alone)
                };
                let change = match one.by {
                    Side::Mine => &mut *own,
                    Side::Theirs => &mut *other,
                };
                if choose(clash) != one.by {
                    is_less = true;
                    // In a review it is asked by itself what came to the first cell for it.
                    let is_whole = !is_review || one.by == Side::Mine;
                    self.take_out(states, change, &one, put, is_whole);
                } else if !is_alone && !is_column {
                    let change = match one.by {
                        Side::Mine => &mut *other,
                        Side::Theirs => &mut *own,
                    };
                    places.extend(one.known.iter().filter(|at| !free.contains(at)));
                    is_less |= leave_values(change, one.id, typed, &places);
                }
            }
        }
        self.go_back_to(&now);
        is_less
    }

    /// Whether something that theirs typed is taken, asked by itself.
    fn is_taken(
        &mut self,
        states: &States,
        one: &Typed,
        at: Place,
        choose: &mut Choose<'_>,
    ) -> bool {
        let section = states.theirs.doc.section(one.id).expect("both have it");
        let (row, column) = cell_of(section, at).expect("it was typed there");
        let was = self.texts_in(states.base, one.id, &[at]);
        choose(Clash {
            part: tab_of(&states.base.doc, one.id),
            what: "cell",
            place: states.place(section, Area::Cells(Cells::cell(row, column))),
            base: was.clone(),
            mine: was,
            theirs: self.texts_in(states.theirs, one.id, &[at]),
            is_alone: true,
        }) == Side::Theirs
    }

    fn asked_of(
        &mut self,
        states: &States,
        one: &Typed,
        places: &[Place],
        is_alone: bool,
    ) -> Clash {
        let section = states.mine.doc.section(one.id).expect("both have it");
        let theirs = states.theirs.doc.section(one.id).expect("both have it");
        let (what, place) = match &one.over {
            Over::Column(key, _) => {
                let column = column_of(section, *key).expect("both have it");
                ("formula", fact_place(section, &Fact::Formula(column, None)))
            }
            Over::Joined(cells) => {
                let place = match one.by {
                    Side::Mine => in_section(section, Area::Cells(*cells)),
                    Side::Theirs => states.place(theirs, Area::Cells(*cells)),
                };
                ("merge", place)
            }
            Over::Table(..) => {
                let place = match one.by {
                    Side::Mine => section.name.clone(),
                    Side::Theirs => states.name(one.id),
                };
                (List::Varies.what(), place)
            }
        };
        if is_alone && !matches!(one.over, Over::Column(..)) {
            // Nothing that was typed goes for it.
            let was = match one.over {
                Over::Table(_, Some(of), _) => self.table_before(states.base, one.id, of),
                _ => None,
            };
            return Clash {
                what,
                place,
                base: was.clone(),
                mine: was,
                theirs: Some(one.text()),
                ..Clash::default()
            };
        }
        let typed = match one.by {
            Side::Mine => states.theirs,
            Side::Theirs => states.mine,
        };
        let base = self.texts_in(states.base, one.id, places);
        let typed = self.texts_in(typed, one.id, places);
        let (mine, theirs) = match one.by {
            Side::Mine => (Some(one.text()), typed),
            Side::Theirs => (typed, Some(one.text())),
        };
        Clash {
            what,
            place,
            base,
            mine,
            theirs,
            ..Clash::default()
        }
    }

    /// What one of the tables for other values said before.
    fn table_before(&mut self, base: &Step, id: Id, of: u32) -> Option<String> {
        self.go_to(base.clone());
        let section = base.doc.section(id)?;
        let mut lists = self.entries(&Words::new(&base.doc), section);
        let (_, entry) = lists.remove(&List::Varies)?.into_iter().nth(of as usize)?;
        Some(entry_text(&entry))
    }

    /// Takes what is put over something out of the change that made `step`.
    fn take_out(
        &mut self,
        states: &States,
        change: &mut BookChange,
        one: &Typed,
        step: &Step,
        is_whole: bool,
    ) {
        let section = step.doc.section(one.id).expect("both have it");
        let mut sections = change.sections.iter_mut();
        let Some(there) = sections.find(|there| there.name == section.name) else {
            return;
        };
        match &one.over {
            Over::Column(key, _) => {
                let column = column_of(section, *key).expect("both have it");
                there.facts.retain(|fact| !is_about(fact, column));
            }
            Over::Joined(cells) => self.unjoin(states, there, (one.id, *cells), step, is_whole),
            Over::Table(cells, of, entry) => {
                let base = states.base.doc.section(one.id).expect("both have it");
                let count = base.grid().map_or(0, |grid| grid.varies.len());
                let mut lists = there.lists.iter_mut();
                if let Some((_, list)) = lists.find(|(list, _)| *list == List::Varies) {
                    list.refuse(count, *of, entry);
                }
                there.lists.retain(|(_, list)| !list.is_empty());
                // Those in its place were taken apart for it.
                there
                    .merges
                    .retain(|(merge, is_joined)| *is_joined || !merge.intersects(cells));
            }
        }
        change.sections.retain(|section| !section.is_empty());
    }

    /// Takes out of a change of `step` that it joins some cells, and with `is_whole` also that a
    /// formula went to the first of them for it.
    pub(super) fn unjoin(
        &mut self,
        states: &States,
        change: &mut SectionChange,
        (id, cells): (Id, Cells),
        step: &Step,
        is_whole: bool,
    ) {
        change.merges.retain(|(there, is_joined)| match is_joined {
            true => *there != cells,
            false => !there.intersects(&cells),
        });
        let first = Cells::cell(cells.row, cells.column);
        let sections = [step, states.base].map(|step| step.doc.section(id));
        let ([Some(section), Some(base)], true) = (sections, is_whole) else {
            return;
        };
        if cells_put(change, first).is_empty() {
            return;
        }
        self.go_to(step.clone());
        let formula = self.input_with(&Words::new(&step.doc), id, first.row, first.column);
        let was = stretched(section, base, cells);
        if let (Input::Formula(_), Some(was)) = (&formula, was) {
            self.go_to(states.base.clone());
            let words = Words::new(&states.base.doc);
            let mut before = was.iter();
            let before = before.find_map(|(row, column)| {
                let input = self.input_with(&words, id, row, column);
                (input != Input::Empty).then_some(input)
            });
            if before == Some(formula) {
                let first = std::iter::once((first.row, first.column));
                leave_cells(change, id, step, first);
            }
        }
    }

    /// What some cells say in a state, for a question.
    fn texts_in(&mut self, step: &Step, id: Id, places: &[Place]) -> Option<String> {
        let section = step.doc.section(id)?;
        self.go_to(step.clone());
        let cells = places.iter().filter_map(|at| cell_of(section, *at));
        shown(cells.map(|(row, column)| self.text_to_edit(id, row, column)))
    }

    /// What a change of `step` says of a column that is not calculated: what it asks, if that is
    /// `said`, and what was typed there.
    pub(super) fn text_with_typed(
        &mut self,
        said: Option<String>,
        (base, step): (&Step, &Step),
        change: &SectionChange,
        key: u32,
    ) -> Option<String> {
        let section = step.doc.named(&change.name)?;
        let id = section.id;
        let cells = cells_put(change, records(section, column_of(section, key)?));
        let values = self.values_typed(base, step, section, cells);
        // What the formula from before gave is not what somebody typed.
        self.go_to(base.clone());
        let was = base.doc.section(id);
        let is_new = |(at, typed): &&(Place, Input)| {
            let cell = was.and_then(|was| cell_of(was, *at));
            !cell.is_some_and(|cell| self.shows(id, cell, typed))
        };
        let mut places: Vec<Place> = values.iter().filter(is_new).map(|(at, _)| *at).collect();
        if places.is_empty() && said.is_none() {
            places = values.iter().map(|(at, _)| *at).collect();
        }
        let typed = self.texts_in(step, id, &places);
        let texts: Vec<String> = said.into_iter().chain(typed).collect();
        (!texts.is_empty()).then(|| texts.join("\n"))
    }
}

/// What a change of a section puts over what others can have typed there.
fn overs(change: &SectionChange, section: &Section) -> Vec<Over> {
    let columns = change.facts.iter().filter_map(|fact| match fact {
        Fact::Formula(column, Some(formula)) => {
            let key = section.columns()[*column as usize - 1].key;
            Some(Over::Column(key, format!("={formula}")))
        }
        _ => None,
    });
    let joined = change.merges.iter().filter(|(_, is_joined)| *is_joined);
    let joined = joined.map(|(cells, _)| Over::Joined(*cells));
    let lists = change
        .lists
        .iter()
        .filter(|(list, _)| *list == List::Varies);
    let puts = lists.flat_map(|(_, list)| &list.put);
    let tables = puts.filter_map(|put| {
        let entry = put.entry.as_ref()?;
        match entry.of {
            Some(Area::Cells(cells)) => Some(Over::Table(cells, put.of, entry.clone())),
            _ => None,
        }
    });
    columns.chain(joined).chain(tables).collect()
}

/// Takes out of a change of `step` what was typed in some cells. Says whether something was there.
fn leave_values(change: &mut BookChange, id: Id, step: &Step, places: &[Place]) -> bool {
    let section = step.doc.section(id).expect("both have it");
    let mut sections = change.sections.iter_mut();
    let Some(there) = sections.find(|there| there.name == section.name) else {
        return false;
    };
    let was = there.clone();
    let cells = places.iter().filter_map(|at| cell_of(section, *at));
    leave_cells(there, id, step, cells);
    let is_less = *there != was;
    change.sections.retain(|section| !section.is_empty());
    is_less
}
