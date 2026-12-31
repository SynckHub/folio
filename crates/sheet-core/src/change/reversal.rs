//! Undoes what one person did, and leaves what others did since.

use std::collections::{BTreeMap, HashSet};

use sheet_format::{Area, Cells, MAX_COLUMNS, MAX_ROWS, rectangles};

use super::{
    BookChange, BookState, Content, Fact, List, LookPatch, OfThread, SectionChange,
    list::ListChange,
    make::blocks,
    rebase::{Keeps, items_in, moved_to},
    respell::Moved,
};
use crate::{
    book::{Book, Step},
    doc::{Doc, Id, Section},
    rules::formula_at,
};

impl Book {
    /// What undoes a step for everybody, against the state now. The step made `after` of
    /// `before`, two states of this book. What somebody did since to the same cell, look or
    /// words stays, and so do the rows, the columns and the sections in which others put
    /// something.
    pub fn reversal(&mut self, before: &BookState, after: &BookState) -> BookChange {
        self.settle();
        let now = self.step("");
        let typing = self.typing;
        self.go_to(before.0.clone());
        let back = self.between(&after.0, &before.0);
        self.go_to(now.clone());
        let theirs = self.between(&after.0, &now);
        self.typing = typing;
        if theirs.is_empty() || back.is_empty() {
            return back;
        }
        let keeps = keeps(&theirs, &after.0.doc, &now.doc);
        let (mut change, to) = moved_to(&after.0, &back, &now, keeps);
        // Where others did something, after what the change does.
        let mut doc = (*now.doc).clone();
        super::respell::without_answers(&mut doc);
        let moved = Moved::new(doc, to);
        for one in &mut change.sections {
            let id = moved.to.named(&one.name).map(|section| section.id);
            let name = id.and_then(|id| moved.from.section(id)).map(|s| &s.name);
            let theirs = theirs.sections.iter().find(|of| Some(&of.name) == name);
            if let (Some(id), Some(theirs)) = (id, theirs) {
                leave(one, theirs, id, &moved, (&after.0, &now));
            }
        }
        change.sections.retain(|section| !section.is_empty());
        change.threads.retain(|mine| {
            let mut theirs = theirs.threads.iter().filter(|there| there.id == mine.id);
            !theirs.any(|there| match (&mine.what, &there.what) {
                // Others said something in it.
                (OfThread::Gone, _) => true,
                (OfThread::Resolved(_), OfThread::Resolved(_)) => true,
                (OfThread::About(_), OfThread::About(_)) => true,
                (OfThread::Comment(mine), OfThread::Comment(there)) => mine.id == there.id,
                (OfThread::Comment(mine), OfThread::CommentGone(id)) => mine.id == *id,
                (OfThread::CommentGone(id), OfThread::Comment(there)) => there.id == *id,
                _ => false,
            })
        });
        change
    }
}

/// What others put something in.
pub(super) fn keeps(theirs: &BookChange, after: &Doc, now: &Doc) -> Keeps {
    let mut keeps = Keeps::default();
    let told = theirs.sections.iter().map(|section| &section.name);
    let moved = theirs.lines.iter().map(|(name, _)| name);
    let new = theirs.added.iter().map(|added| &added.name);
    for name in told.chain(moved).chain(new) {
        keeps.sections.extend(now.named(name).map(|there| there.id));
    }
    for section in now.sections() {
        let Some(old) = after.section(section.id) else {
            continue;
        };
        if old.name != section.name {
            keeps.sections.insert(section.id);
            keeps.named.insert(section.id);
        }
        for column in section.columns() {
            let mut before = old.columns().iter();
            if before.any(|there| there.key == column.key && there.name != column.name) {
                keeps.columns.insert((section.id, column.key));
                let key = u64::from(column.key);
                keeps.lines.push((section.id, false, key, 1));
            }
        }
    }
    for one in &theirs.sections {
        let Some(section) = now.named(&one.name) else {
            continue;
        };
        let put = one.cells.iter().filter(|(_, contents)| {
            let mut contents = contents.iter();
            contents.any(|content| !matches!(content, Content::Empty(())))
        });
        let put = put.map(|(cells, _)| *cells);
        for cells in put.chain(one.answers.iter().map(|(cells, _)| *cells)) {
            keeps.put_cells(section, &cells);
        }
        for fact in &one.facts {
            if let Fact::Look(at, _) | Fact::Formula(at, _) | Fact::Question(at, _) = fact
                && let Some(column) = section.columns().get(*at as usize - 1)
            {
                let key = u64::from(column.key);
                keeps.lines.push((section.id, false, key, 1));
            }
        }
    }
    // A tab with something new in it stays.
    let edited = theirs.texts.iter().map(|(tab, _)| tab.clone());
    keeps.tabs.extend(edited);
    for tab in &now.tabs {
        if tab
            .sections()
            .any(|section| keeps.sections.contains(&section.id))
        {
            keeps.tabs.insert(tab.id.clone());
        }
        let old = after.tabs.iter().find(|old| old.id == tab.id);
        if old.is_some_and(|old| old.name != tab.name) {
            keeps.tab_names.insert(tab.id.clone());
            keeps.tabs.insert(tab.id.clone());
        }
    }
    keeps
}

impl Keeps {
    /// The rows and the columns of some cells stay.
    pub(super) fn put_cells(&mut self, section: &Section, cells: &Cells) {
        for (rows, first, last) in [
            (true, cells.row, cells.last_row),
            (false, cells.column, cells.last_column),
        ] {
            let keys = section.kept.of(rows).keys(first, last - first + 1);
            let keys = keys.into_iter();
            self.lines
                .extend(keys.map(|(key, len)| (section.id, rows, key, len)));
        }
    }
}

/// Takes out of `mine` what `theirs` says something of. That is told of the state before `mine`.
pub(super) fn leave(
    mine: &mut SectionChange,
    theirs: &SectionChange,
    id: Id,
    moved: &Moved,
    (after, now): (&Step, &Step),
) {
    mine.facts.retain_mut(|fact| {
        let mut theirs = theirs.facts.iter();
        let place = |column: &u32| moved.column(id, *column);
        match fact {
            Fact::Look(column, patch) => {
                for there in theirs {
                    if let Fact::Look(of, there) = there
                        && place(of) == Some(*column)
                    {
                        patch.without(there);
                    }
                }
                !patch.is_empty()
            }
            Fact::ColumnLook(name, patch) => {
                for there in theirs {
                    if let Fact::ColumnLook(of, there) = there
                        && of.eq_ignore_ascii_case(name)
                    {
                        patch.without(there);
                    }
                }
                !patch.is_empty()
            }
            Fact::Formula(column, _) | Fact::Question(column, _) => {
                // The two take each other's place.
                !theirs.any(|there| match there {
                    Fact::Formula(of, _) | Fact::Question(of, _) => place(of) == Some(*column),
                    _ => false,
                })
            }
            // What is larger stays so already.
            Fact::Size(..) => true,
            Fact::Sql(_) | Fact::Result(_) => {
                !theirs.any(|there| matches!(there, Fact::Sql(_) | Fact::Result(_)))
            }
            fact => {
                let kind = std::mem::discriminant(&*fact);
                !theirs.any(|there| std::mem::discriminant(there) == kind)
            }
        }
    });
    for (list, change) in &mut mine.lists {
        let there = theirs.lists.iter().find(|(there, _)| there == list);
        if let Some((_, there)) = there {
            leave_entries(change, there, *list, id, (after, now));
        }
    }
    mine.lists.retain(|(_, change)| !change.is_empty());
    let split = |cells: &Cells| moved.split(id, *cells).into_iter().map(|(now, _)| now);
    let merges = theirs.merges.iter();
    let merges: Vec<Cells> = merges
        .filter_map(|(cells, _)| moved.stretch(id, *cells))
        .collect();
    let meets = |all: &[Cells], cells: &Cells| all.iter().any(|there| there.intersects(cells));
    mine.merges.retain(|(cells, _)| !meets(&merges, cells));
    let on_sheet = |area: &Area| area.within(MAX_ROWS, MAX_COLUMNS);
    let choices = theirs.choices.iter();
    let choices = choices.filter_map(|(area, _)| on_sheet(&moved.area(id, *area)?));
    let choices: Vec<Cells> = choices.collect();
    mine.choices
        .retain(|(area, _)| on_sheet(area).is_some_and(|cells| !meets(&choices, &cells)));

    let lines = theirs.lines.iter().flat_map(|(area, patch)| {
        let areas = moved.lines(id, *area).into_iter();
        areas.map(move |area| (area, patch))
    });
    let lines: Vec<(Area, &LookPatch)> = lines.collect();
    let all = std::mem::take(&mut mine.lines);
    mine.lines = all
        .into_iter()
        .flat_map(|one| leave_lines(one, &lines))
        .collect();

    let touched: Vec<Cells> = theirs
        .cells
        .iter()
        .flat_map(|(cells, _)| split(cells))
        .collect();
    let mut left = Vec::new();
    for (cells, contents) in std::mem::take(&mut mine.cells) {
        if !meets(&touched, &cells) {
            left.push((cells, contents));
            continue;
        }
        let mut one = BTreeMap::new();
        for (index, (row, column)) in cells.iter().enumerate() {
            let at = Cells::cell(row, column);
            if meets(&touched, &at) {
                continue;
            }
            let content = contents.get(index).unwrap_or(&contents[0]);
            let content = match content {
                Content::Formula { f } if contents.len() == 1 => Content::Formula {
                    f: formula_at(f, cells, at),
                },
                content => content.clone(),
            };
            one.insert((row, column), content);
        }
        left.extend(blocks(one));
    }
    mine.cells = left;

    let theirs_of = |links: &[(Cells, Option<String>)]| -> Vec<Cells> {
        links.iter().flat_map(|(cells, _)| split(cells)).collect()
    };
    let links = theirs_of(&theirs.links);
    let mut left = Vec::new();
    for (cells, link) in std::mem::take(&mut mine.links) {
        let places = cells.iter();
        let places = places.filter(|(row, column)| !meets(&links, &Cells::cell(*row, *column)));
        let places: BTreeMap<(u32, u32), ()> = places.map(|at| (at, ())).collect();
        let places = rectangles(places).into_iter();
        left.extend(places.map(|(cells, ())| (cells, link.clone())));
    }
    mine.links = left;

    let looks = theirs.looks.iter().flat_map(|(cells, patch)| {
        let cells: Vec<Cells> = split(cells).collect();
        cells.into_iter().map(move |cells| (cells, patch))
    });
    let looks: Vec<(Cells, &LookPatch)> = looks.collect();
    let mut left = Vec::new();
    for (cells, patch) in std::mem::take(&mut mine.looks) {
        let near = looks.iter().filter(|(there, _)| there.intersects(&cells));
        let near: Vec<&(Cells, &LookPatch)> = near.collect();
        if near.is_empty() {
            left.push((cells, patch));
            continue;
        }
        let mut patches: Vec<LookPatch> = Vec::new();
        let mut places = BTreeMap::new();
        for (row, column) in cells.iter() {
            let mut patch = patch.clone();
            for (_, there) in near.iter().filter(|(cells, _)| cells.contains(row, column)) {
                patch.without(there);
            }
            if patch.is_empty() {
                continue;
            }
            let known = patches.iter().position(|there| *there == patch);
            let index = known.unwrap_or_else(|| {
                patches.push(patch);
                patches.len() - 1
            });
            places.insert((row, column), index);
        }
        let places = rectangles(places).into_iter();
        left.extend(places.map(|(cells, index)| (cells, patches[index].clone())));
    }
    mine.looks = left;

    let answers = theirs.answers.iter().flat_map(|(cells, _)| split(cells));
    let answers: HashSet<(u32, u32)> = answers.flat_map(|cells| cells.iter()).collect();
    mine.answers
        .retain(|(cells, _)| !answers.contains(&(cells.row, cells.column)));
    mine.found
        .retain(|(row, _)| !theirs.found.iter().any(|(there, _)| there.is_same(row)));
    if theirs.search.is_some() {
        mine.search = None;
    }
    if theirs.source.is_some() {
        mine.source = None;
    }
}

fn leave_lines(
    (area, patch): (Area, LookPatch),
    theirs: &[(Area, &LookPatch)],
) -> Vec<(Area, LookPatch)> {
    let ends = |area: &Area| match *area {
        Area::Rows { first, last } => Some((true, first, last)),
        Area::Columns { first, last } => Some((false, first, last)),
        Area::Cells(_) => None,
    };
    let Some((is_row, first, last)) = ends(&area) else {
        return Vec::new();
    };
    let theirs: Vec<(u32, u32, &LookPatch)> = theirs
        .iter()
        .filter_map(|(area, patch)| {
            let (rows, a, b) = ends(area)?;
            (rows == is_row && a <= last && b >= first).then_some((a, b, *patch))
        })
        .collect();
    let mut starts = vec![first, last + 1];
    for (a, b, _) in &theirs {
        starts.extend(
            [*a, b + 1]
                .into_iter()
                .filter(|at| (first..=last).contains(at)),
        );
    }
    starts.sort_unstable();
    starts.dedup();
    let mut left = Vec::new();
    for pair in starts.windows(2) {
        let mut patch = patch.clone();
        for (_, _, there) in theirs
            .iter()
            .filter(|(a, b, _)| (a..=b).contains(&&pair[0]))
        {
            patch.without(there);
        }
        let (first, last) = (pair[0], pair[1] - 1);
        if !patch.is_empty() {
            let area = match is_row {
                true => Area::Rows { first, last },
                false => Area::Columns { first, last },
            };
            left.push((area, patch));
        }
    }
    left
}

/// `mine` calls entries by their place in the state now, and `theirs` by that in the one after
/// the step.
fn leave_entries(
    mine: &mut ListChange,
    theirs: &ListChange,
    list: List,
    id: Id,
    (after, now): (&Step, &Step),
) {
    let (before, there) = (items_in(after, id, list), items_in(now, id, list));
    let said = theirs.put.iter().filter(|put| put.entry.is_some());
    let said = said.filter_map(|put| before.get(put.of? as usize));
    let said: HashSet<_> = said.copied().collect();
    let is_said = |index: u32| {
        there
            .get(index as usize)
            .is_some_and(|item| said.contains(item))
    };
    mine.gone.retain(|index| !is_said(*index));
    for put in &mut mine.put {
        if put.of.is_some_and(is_said) {
            put.entry = None;
        }
    }
    if mine
        .put
        .iter()
        .all(|put| put.entry.is_none() && put.after.is_none())
    {
        mine.put.clear();
    }
}
