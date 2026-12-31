//! Moves a change to another state, where it means the same.
//!
//! Where two people changed one value, the change that comes later wins. What it says of
//! something that is not there any more is dropped.

use std::collections::{HashMap, HashSet};

use folio_format::{commands::Edit, edits, merge};
use sheet_format::{
    self as format, Anchor, Area, Cells, MAX_COLUMNS, MAX_ROWS, Package, Paper, TabFile,
};

use super::{
    Added, BookChange, BookState, Content, Entry, Fact, Items, LineOp, List, OfThread,
    SectionChange, TabChange, ThreadChange,
    lines::{Counters, Local, Way, next},
    list::ListChange,
    make::{area_in, renames, replaced, with_places},
    respell::{Moved, without_answers},
    skeleton::{Sign, numbers, skeleton, tidied},
};
use crate::{
    book::{Book, Step},
    buttons::{button_lines, buttons_in},
    doc::{Block, Column, Doc, Id, Item, Kind, Section, Tab},
    edit::free_name,
    words::At,
};

impl Book {
    /// The change with the same meaning for another state. It is against `from`, and both are
    /// states of this book. In every book that has these states it comes out the same.
    pub fn rebase(&self, from: &BookState, change: &BookChange, onto: &BookState) -> BookChange {
        if change.is_empty() || change.is_too_large() {
            return BookChange::default();
        }
        moved_to(&from.0, change, &onto.0, Keeps::default()).0
    }

    /// Where some cells of one state are in another one, with the name of their section there.
    pub fn moved_cells(
        &self,
        from: &BookState,
        section: &str,
        cells: Cells,
        onto: &BookState,
    ) -> Option<(String, Cells)> {
        let old = from.doc().named(section)?;
        let new = onto.doc().section(old.id)?;
        let rows = Way::new(&old.kept.rows, &new.kept.rows);
        let columns = Way::new(&old.kept.columns, &new.kept.columns);
        let (row, last_row) = rows.stretch(cells.row, cells.last_row)?;
        let (column, last_column) = columns.stretch(cells.column, cells.last_column)?;
        let cells = Cells {
            row,
            column,
            last_row: last_row.min(MAX_ROWS),
            last_column: last_column.min(MAX_COLUMNS),
        };
        let is_on_sheet = cells.row <= MAX_ROWS && cells.column <= MAX_COLUMNS;
        is_on_sheet.then(|| (new.name.clone(), cells))
    }
}

impl Book {
    /// Where an area of a section is in a later state, or nothing if it is gone.
    pub fn moved_area(
        &self,
        from: &BookState,
        id: Id,
        area: Area,
        onto: &BookState,
    ) -> Option<Area> {
        let (old, new) = (from.doc().section(id)?, onto.doc().section(id)?);
        let rows = |first, last| Way::new(&old.kept.rows, &new.kept.rows).stretch(first, last);
        let columns =
            |first, last| Way::new(&old.kept.columns, &new.kept.columns).stretch(first, last);
        Some(match area {
            Area::Rows { first, last } => {
                let (first, last) = rows(first, last)?;
                Area::Rows { first, last }
            }
            Area::Columns { first, last } => {
                let (first, last) = columns(first, last)?;
                Area::Columns { first, last }
            }
            Area::Cells(cells) => {
                let (row, last_row) = rows(cells.row, cells.last_row)?;
                let (column, last_column) = columns(cells.column, cells.last_column)?;
                Area::Cells(Cells {
                    row,
                    column,
                    last_row,
                    last_column,
                })
            }
        })
    }
}

/// What stays where it is, whatever a change does to it.
#[derive(Clone, Default)]
pub(super) struct Keeps {
    pub sections: HashSet<Id>,
    /// Those that keep their names.
    pub named: HashSet<Id>,
    pub tabs: HashSet<String>,
    pub tab_names: HashSet<String>,
    /// So many rows, or else columns, from this key on.
    pub lines: Vec<(Id, bool, u64, u32)>,
    /// Columns of tables that keep their names.
    pub columns: HashSet<(Id, u32)>,
}

/// The change for another state, and where everything is after that.
pub(super) fn moved_to(
    from: &Step,
    change: &BookChange,
    onto: &Step,
    keeps: Keeps,
) -> (BookChange, Doc) {
    let mut shapes = Shapes::new(from, onto, keeps);
    let counters = &from.doc.counters;
    let change = &*change.of(counters);
    let mut out = BookChange {
        book: counters.clone().into(),
        ..Default::default()
    };
    shapes.gone(change, &mut out);
    shapes.renamed(change, &mut out);
    for (name, ops) in &change.lines {
        shapes.lines(name, ops, counters, &mut out);
    }
    shapes.tabs(change, &mut out);
    shapes.added(change, &mut out);
    shapes.texts(from, onto, change, &mut out);
    let names = shapes.names(from, onto, change);

    let Shapes { from: old, to, .. } = shapes;
    let moved = Moved::new(old, to);
    for added in &mut out.added {
        // They have the same number in both.
        let id = moved.to.named(&added.name).map(|section| section.id);
        let earlier = id.and_then(|id| moved.from.section(id));
        let is_renamed = earlier.is_none_or(|earlier| earlier.name != added.name);
        if let Some(id) = id.filter(|_| is_renamed || !moved.is_still()) {
            respell(added, id, &moved);
        }
    }
    for (one, names) in change.sections.iter().zip(names) {
        let one = moved.section_change((from, onto), one, names);
        out.sections.extend(one);
    }
    let threads = change.threads.iter();
    out.threads = threads.filter_map(|thread| moved.thread(thread)).collect();
    (out, moved.to)
}

/// A new section in the words of the other state.
fn respell(added: &mut Added, id: Id, moved: &Moved) {
    let mut tab = format::Tab::parse(&added.text);
    if let Some(format::Part::Section(section, text)) = tab.parts.first_mut() {
        let before = section.clone();
        moved.written(id, section, &added.name);
        if *section != before {
            added.text = format::respell(text, &section.write("\n"), true);
        }
    }
}

// Where everything is -----------------------------------------------------------------------------

/// The two states with what the change does to where things are, without what they hold.
struct Shapes {
    from: Doc,
    to: Doc,
    /// The next number for something that both have, from the end, where no other ones are.
    next: u32,
    keeps: Keeps,
}

impl Keeps {
    /// The others among some lines, from the last one, in stretches.
    fn others(&self, section: &Section, rows: bool, first: u32, last: u32) -> Vec<(u32, u32)> {
        let kept = self.lines.iter();
        let kept = kept.filter(|(id, is_row, ..)| (*id, *is_row) == (section.id, rows));
        let kept: Vec<(u64, u64)> = kept
            .map(|(_, _, key, len)| (*key, key + u64::from(*len)))
            .collect();
        if kept.is_empty() {
            return vec![(first, last)];
        }
        let mut others: Vec<(u32, u32)> = Vec::new();
        for line in (first..=last).rev() {
            let (key, _) = section.kept.of(rows).keys(line, 1)[0];
            if kept.iter().any(|(from, to)| (*from..*to).contains(&key)) {
                continue;
            }
            match others.last_mut() {
                Some((first, _)) if *first == line + 1 => *first = line,
                _ => others.push((line, line)),
            }
        }
        others
    }
}

impl Shapes {
    fn new(from: &Step, onto: &Step, keeps: Keeps) -> Self {
        let (mut old, mut to) = ((*from.doc).clone(), (*onto.doc).clone());
        let mut next = u32::MAX;
        // One that has the number of an earlier one, and is another one.
        for id in in_order(&to, &replaced(&from.doc, &onto.doc)) {
            next -= 1;
            to.section_mut(id).expect("it is there").id = next;
        }
        without_answers(&mut old);
        without_answers(&mut to);
        Self {
            from: old,
            to,
            next,
            keeps,
        }
    }

    fn number(&mut self) -> u32 {
        self.next -= 1;
        self.next
    }

    fn item(&mut self) -> Item {
        Item::MAX - (u32::MAX - self.number()) as Item
    }

    fn gone(&mut self, change: &BookChange, out: &mut BookChange) {
        for name in &change.gone {
            let Some(id) = self.from.named(name).map(|section| section.id) else {
                continue;
            };
            remove(&mut self.from, id);
            if self.keeps.sections.contains(&id) {
                continue;
            }
            out.gone.extend(remove(&mut self.to, id));
        }
    }

    fn renamed(&mut self, change: &BookChange, out: &mut BookChange) {
        let mut all: Vec<Id> = Vec::new();
        for (old, new) in &change.renamed {
            let Some(id) = self.from.named(old).map(|section| section.id) else {
                continue;
            };
            let section = self.from.section_mut(id).expect("it is there");
            section.name.clone_from(new);
            if !all.contains(&id) {
                all.push(id);
            }
        }
        all.retain(|id| self.to.section(*id).is_some() && !self.keeps.named.contains(id));
        let mut taken: Vec<String> = self
            .to
            .sections()
            .filter(|section| !all.contains(&section.id))
            .map(|section| section.name.to_lowercase())
            .collect();
        let mut names = Vec::new();
        for id in all {
            let name = &self.from.section(id).expect("it is there").name;
            let new = free(name, |name| taken.contains(&name.to_lowercase()));
            taken.push(new.to_lowercase());
            let section = self.to.section_mut(id).expect("it is there");
            let old = std::mem::replace(&mut section.name, new.clone());
            names.push((old, new));
        }
        out.renamed = renames(names.into_iter(), |name| {
            taken.contains(&name.to_lowercase())
        });
    }

    // Lines ------------------------------------------------------------------------------------

    fn lines(&mut self, name: &str, ops: &[LineOp], counters: &Counters, out: &mut BookChange) {
        let Some(from) = self.from.named(name).map(|section| section.id) else {
            return;
        };
        let from = self.from.section_mut(from).expect("it is there");
        let mut to = self.to.section_mut(from.id);
        let keeps = &self.keeps;
        let mut all = Vec::new();
        for op in ops {
            let mut op = op.clone();
            let Some(to) = &mut to else {
                does(from, &mut op, counters);
                continue;
            };
            // What is new gets the same key in both.
            let before = [from.kept.rows.clone(), from.kept.columns.clone()];
            if !does(from, &mut op, counters) {
                continue;
            }
            let way =
                |rows: bool, to: &Section| Way::new(&before[usize::from(!rows)], to.kept.of(rows));
            let mut put = |to: &mut Section, mut op: LineOp| {
                if does(to, &mut op, counters) {
                    all.push(op);
                }
            };
            match op {
                LineOp::Insert {
                    rows,
                    at,
                    count,
                    keys,
                } => {
                    let at = way(rows, to).insertion_after_new(at);
                    let op = LineOp::Insert {
                        rows,
                        at,
                        count,
                        keys,
                    };
                    put(to, op);
                }
                LineOp::Delete { rows, at, count } => {
                    let mut left = way(rows, to).split(at, at + count - 1);
                    left.sort_unstable();
                    let left = left.into_iter().rev();
                    let left =
                        left.flat_map(|(first, last, _)| keeps.others(to, rows, first, last));
                    for (first, last) in left.collect::<Vec<_>>() {
                        let (at, count) = (first, last - first + 1);
                        put(to, LineOp::Delete { rows, at, count });
                    }
                }
                LineOp::Move {
                    rows,
                    count,
                    to: at,
                    ..
                } => {
                    // They follow the line that is before them now.
                    let mut line = at;
                    while line < at + count {
                        let way = Way::new(from.kept.of(rows), to.kept.of(rows));
                        let pieces = way.split(line, at + count - 1);
                        let Some(&(first, last, was)) = pieces.first() else {
                            break;
                        };
                        let len = last - first + 1;
                        line = was + len;
                        let after = way.insertion(was);
                        let at = if after > last { after - len } else { after };
                        if (first..=last + 1).contains(&after) {
                            continue;
                        }
                        let op = LineOp::Move {
                            rows,
                            first,
                            count: len,
                            to: at,
                        };
                        put(to, op);
                    }
                }
                LineOp::Order(_) => {
                    let new = from.kept.rows.all();
                    let place: HashMap<u64, usize> = new.into_iter().zip(0..).collect();
                    // Records that others put there stay after the one before them.
                    let now = to.kept.rows.all();
                    let mut after = 0;
                    let mut order: Vec<(usize, u32)> = Vec::new();
                    for (index, key) in (0..).zip(now.iter().skip(1)) {
                        after = place.get(key).copied().unwrap_or(after);
                        order.push((after, index));
                    }
                    order.sort_by_key(|(after, _)| *after);
                    let order: Vec<u32> = order.into_iter().map(|(_, index)| index).collect();
                    if !order.is_sorted() {
                        put(to, LineOp::Order(order));
                    }
                }
                LineOp::AddColumn { at, name, key } => {
                    let at = way(false, to).insertion_after_new(at);
                    let name = free_column(to, &name, None);
                    put(to, LineOp::AddColumn { at, name, key });
                }
                LineOp::DeleteColumn { at } => {
                    let at = way(false, to).here(at);
                    if let Some(at) = at.filter(|at| !keeps.others(to, false, *at, *at).is_empty())
                    {
                        put(to, LineOp::DeleteColumn { at });
                    }
                }
                LineOp::RenameColumn { at, name } => {
                    if let Some(at) = way(false, to).here(at) {
                        let name = free_column(to, &name, Some(at));
                        let there = to.columns().get(at as usize - 1);
                        let is_other = there.is_some_and(|column| {
                            column.name != name && !keeps.columns.contains(&(to.id, column.key))
                        });
                        if is_other {
                            put(to, LineOp::RenameColumn { at, name });
                        }
                    }
                }
            }
        }
        if let Some(to) = to.filter(|_| !all.is_empty()) {
            out.lines.push((to.name.clone(), all));
        }
    }

    // Tabs, new sections and texts ----------------------------------------------------------------

    fn tabs(&mut self, change: &BookChange, out: &mut BookChange) {
        for (at, tab) in change.tabs.iter().enumerate().filter(|(_, tab)| !tab.gone) {
            let was_there = self.from.tabs.iter().any(|there| there.id == tab.id);
            put_tab(&mut self.from, tab);
            let there = self.to.tabs.iter().position(|there| there.id == tab.id);
            if was_there && there.is_none() {
                continue;
            }
            let mut tab = tab.clone();
            if self.keeps.tab_names.contains(&tab.id) {
                tab.name = None;
            }
            let mut others = self.to.tabs.clone();
            others.retain(|there| there.id != tab.id);
            // One that the same change takes away or calls otherwise leaves its name to others.
            let leaves = |there: &Tab| {
                change.tabs.iter().enumerate().any(|(later, tab)| {
                    tab.id == there.id
                        && match tab.gone {
                            true => !self.keeps.tabs.contains(&tab.id),
                            false => {
                                later > at
                                    && tab.name.is_some()
                                    && !self.keeps.tab_names.contains(&tab.id)
                            }
                        }
                })
            };
            tab.name = tab.name.map(|name| {
                let is_taken = |name: &str| {
                    let name = name.to_lowercase();
                    let mut same = others
                        .iter()
                        .filter(|there| there.name.to_lowercase() == name);
                    same.any(|there| !leaves(there))
                };
                free(&name, is_taken)
            });
            if let Some(file) = &mut tab.file {
                let same = |there: &Tab| there.file.to_lowercase() == file.to_lowercase();
                if others.iter().any(same) {
                    let files = others.iter().map(|there| TabFile {
                        file: there.file.clone(),
                        ..Default::default()
                    });
                    let name = tab.name.clone().or_else(|| {
                        let there = there.map(|index| &self.to.tabs[index]);
                        there.map(|there| there.name.clone())
                    });
                    let files: Vec<TabFile> = files.collect();
                    *file = Package::file_for(&name.unwrap_or_default(), &files);
                }
            }
            if tab.after.is_some() {
                let all = &self.from.tabs;
                let at = all.iter().position(|there| there.id == tab.id);
                let mut before = all[..at.unwrap_or(0)].iter().rev();
                let before = before.find(|there| others.iter().any(|other| other.id == there.id));
                tab.after = Some(before.map_or(String::new(), |there| there.id.clone()));
            }
            put_tab(&mut self.to, &tab);
            out.tabs.push(tab);
        }
        for tab in change.tabs.iter().filter(|tab| tab.gone) {
            self.from.tabs.retain(|there| there.id != tab.id);
            let is_there = self.to.tabs.iter().any(|there| there.id == tab.id);
            if is_there && !self.keeps.tabs.contains(&tab.id) {
                self.to.tabs.retain(|there| there.id != tab.id);
                out.tabs.push(tab.clone());
            }
        }
    }

    /// The new sections, with names that nobody else has.
    fn added(&mut self, change: &BookChange, out: &mut BookChange) {
        // Those whose place is in a tab that is gone go with it.
        let placed = |all: &mut dyn Iterator<Item = &(String, Vec<Edit>)>| -> HashSet<u32> {
            let texts = all.flat_map(|(_, edits)| edits).map(|(_, text)| text);
            let signs = texts.flat_map(|text| text.chars()).filter_map(Sign::read);
            let signs = signs.filter_map(|sign| match sign {
                Sign::Placed(index) => Some(index),
                Sign::There(_) => None,
            });
            signs.collect()
        };
        let is_there = |tab: &str| self.to.tabs.iter().any(|there| there.id == tab);
        let all = placed(&mut change.texts.iter());
        let left = placed(&mut change.texts.iter().filter(|(tab, _)| is_there(tab)));
        let is_lost = |name: &str| {
            let place = change.placed.iter().position(|placed| placed == name);
            let place = place.map(|place| place as u32);
            place.is_some_and(|place| all.contains(&place) && !left.contains(&place))
        };
        for added in &change.added {
            let id = self.number();
            let parsed = format::Tab::parse(&added.text).parts.into_iter().next();
            let Some(format::Part::Section(written, _)) = parsed else {
                continue;
            };
            let mut section = self.section(id, &written);
            section.name.clone_from(&added.name);
            put_last(&mut self.from, section.clone());
            if is_lost(&added.name) {
                continue;
            }
            let name = free(&added.name, |name| self.to.named(name).is_some());
            section.name.clone_from(&name);
            let mut added = Added {
                name,
                ..added.clone()
            };
            // It had the number of one that took its place, which stays.
            let id = added.id.get();
            if id.is_some_and(|id| self.to.section(*id).is_some()) {
                added.id = Local::default();
            }
            put_last(&mut self.to, section);
            out.added.push(added);
        }
    }

    /// What formulas can know of a new section.
    fn section(&mut self, id: Id, written: &format::Section) -> Section {
        let mut section = Section::new(id, written);
        match (written, &mut section.kind) {
            (format::Section::Grid(grid), kind) => {
                let names = grid.names.iter();
                let names = names.map(|(name, _)| (name.clone(), self.item()));
                *kind = Kind::Grid(crate::doc::Grid {
                    rows: grid.rows,
                    columns: grid.columns,
                    names: names.collect(),
                    ..Default::default()
                });
            }
            (format::Section::Table(table), kind) => {
                let columns = table.columns.iter().map(|column| Column {
                    key: self.number(),
                    name: column.name.clone(),
                    look: Default::default(),
                    formula: None,
                    question: None,
                });
                let columns: Vec<Column> = columns.collect();
                section.kept = super::lines::Kept {
                    rows: super::lines::Lines::first(table.records.len() as u32 + 1),
                    columns: super::lines::Lines::from_keys(
                        columns.iter().map(|column| u64::from(column.key)),
                    ),
                };
                *kind = Kind::Table(crate::doc::Table {
                    look: table.look.clone(),
                    question: table.question.clone(),
                    columns,
                    records: table.records.len() as u32,
                    ..Default::default()
                });
            }
            _ => {}
        }
        section
    }

    fn texts(&mut self, from: &Step, onto: &Step, change: &BookChange, out: &mut BookChange) {
        if change.texts.is_empty() {
            return;
        }
        // Sections that are other ones have other numbers here.
        let mut now = (*onto.doc).clone();
        let mut other = u32::MAX;
        for id in in_order(&now, &replaced(&from.doc, &onto.doc)) {
            other -= 1;
            now.section_mut(id).expect("it is there").id = other;
        }
        let numbers = numbers(&[&from.doc, &now]);
        let ids: HashMap<u32, Id> = numbers.iter().map(|(id, number)| (*number, *id)).collect();
        let name = |number: u32| {
            let section = ids.get(&number).and_then(|id| self.to.section(*id));
            section.map_or(String::new(), |section| section.name.clone())
        };
        let placed = change.placed.iter().map(|name| {
            let id = self.from.named(name).map(|section| section.id);
            let section = id.and_then(|id| self.to.section(id));
            section.map_or(String::new(), |section| section.name.clone())
        });
        out.placed = placed.collect();
        // Those that the change puts somewhere, so that they need not stay where they were.
        let texts = change.texts.iter();
        let texts = texts.filter(|(tab, _)| self.to.tabs.iter().any(|there| there.id == *tab));
        let letters = texts.flat_map(|(_, edits)| edits.iter().flat_map(|(_, text)| text.chars()));
        let moved = letters.filter_map(|letter| match Sign::read(letter)? {
            Sign::Placed(index) => {
                let name = change.placed.get(index as usize)?;
                self.from.named(name).map(|section| section.id)
            }
            Sign::There(_) => None,
        });
        let moved: HashSet<Id> = moved.collect();
        for (tab, mine) in &change.texts {
            if self.to.tabs.iter().all(|there| there.id != *tab) {
                continue;
            }
            let text = |doc: &Doc| {
                let there = doc.tabs.iter().find(|there| there.id == *tab);
                there.map_or(String::new(), |there| skeleton(there, &numbers))
            };
            let (base, theirs) = (text(&from.doc), text(&now));
            if !edits::fits(&base, mine) {
                continue;
            }
            let mut mine = match base == theirs {
                true => mine.clone(),
                false => {
                    let theirs = edits::difference(&base, &theirs);
                    merge::rebase(&base, &theirs, mine)
                }
            };
            for (range, text) in &mut mine {
                // The sign of a section that stays.
                let signs = theirs[range.clone()].chars();
                let signs = signs.filter(|sign| match Sign::read(*sign) {
                    Some(Sign::There(number)) => {
                        let id = ids.get(&number);
                        id.is_some_and(|id| self.keeps.sections.contains(id) && !moved.contains(id))
                    }
                    _ => false,
                });
                for sign in signs.collect::<Vec<_>>() {
                    if !text.contains(sign) {
                        *text = tidied(&format!("{text}{sign}"));
                    }
                }
                *text = with_places(text, &mut out.placed, name);
            }
            if !mine.is_empty() {
                out.texts.push((tab.clone(), mine));
            }
        }
        if out.texts.is_empty() {
            out.placed.clear();
        }
    }

    // Names of cells -------------------------------------------------------------------------------

    /// What cells are called after the change. Gives what it does to names, for each section that
    /// it says something of. What they stand for is told later, with all names.
    fn names(&mut self, from: &Step, onto: &Step, change: &BookChange) -> Vec<Option<ListChange>> {
        let mut all = Vec::new();
        for one in &change.sections {
            let names = one.lists.iter().find(|(list, _)| *list == List::Names);
            let id = self.from.named(&one.name).map(|section| section.id);
            let (Some((_, names)), Some(id)) = (names, id) else {
                all.push(None);
                continue;
            };
            let base = items_in(from, id, List::Names);
            let there = items_in(onto, id, List::Names);
            let mut new: Vec<Item> = Vec::new();
            for put in &names.put {
                new.push(match put.of.and_then(|of| base.get(of as usize)) {
                    Some(item) => *item,
                    None => self.item(),
                });
            }
            for doc in [&mut self.from, &mut self.to] {
                let Some(Kind::Grid(grid)) = doc.section_mut(id).map(|section| &mut section.kind)
                else {
                    continue;
                };
                let gone = names.gone.iter().filter_map(|at| base.get(*at as usize));
                let gone: Vec<Item> = gone.copied().collect();
                grid.names.retain(|(_, item)| !gone.contains(item));
            }
            // The entries as they are, to find where they go.
            let mut moved = names.rebase(&base, &there, |entry| Some(entry.clone()));
            let mut puts = moved.put.iter_mut();
            for (put, item) in names.put.iter().zip(new) {
                let is_gone = put.of.is_some() && !there.contains(&item);
                let moved = if is_gone { None } else { puts.next() };
                let Some(name) = put.entry.as_ref().and_then(|entry| entry.name.clone()) else {
                    continue;
                };
                name_cells(&mut self.from, id, item, &name);
                let Some(moved) = moved.filter(|_| self.to.section(id).is_some()) else {
                    continue;
                };
                let grid = self.to.section(id).and_then(Section::grid);
                let is_taken = |name: &str| {
                    let mut names = grid.into_iter().flat_map(|grid| &grid.names);
                    names.any(|(n, of)| n.to_lowercase() == name.to_lowercase() && *of != item)
                };
                let name = match is_taken(&name) {
                    false => name,
                    true => (2..)
                        .map(|number| format!("{name}_{number}"))
                        .find(|name| !is_taken(name))
                        .expect("some number is free"),
                };
                name_cells(&mut self.to, id, item, &name);
                if let Some(entry) = &mut moved.entry {
                    entry.name = Some(name);
                }
            }
            all.push(Some(moved));
        }
        all
    }
}

fn name_cells(doc: &mut Doc, id: Id, item: Item, name: &str) {
    if let Some(Kind::Grid(grid)) = doc.section_mut(id).map(|section| &mut section.kind) {
        match grid.names.iter_mut().find(|(_, there)| *there == item) {
            Some((there, _)) => *there = name.into(),
            None => grid.names.push((name.into(), item)),
        }
    }
}

/// Some sections in the order of the file, which is the same for everybody.
fn in_order(doc: &Doc, some: &HashSet<Id>) -> Vec<Id> {
    let ids = doc.sections().map(|section| section.id);
    ids.filter(|id| some.contains(id)).collect()
}

/// This name, or the next one that is free.
fn free(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    match is_taken(name) {
        true => free_name(name, is_taken),
        false => name.into(),
    }
}

fn free_column(section: &Section, name: &str, own: Option<u32>) -> String {
    let is_taken = |name: &str| {
        let mut columns = (1..).zip(section.columns());
        columns.any(|(at, column)| {
            Some(at) != own && column.name.to_lowercase() == name.to_lowercase()
        })
    };
    free(name, is_taken)
}

/// Gives the name that it had.
fn remove(doc: &mut Doc, id: Id) -> Option<String> {
    let name = doc.section(id)?.name.clone();
    for tab in &mut doc.tabs {
        let is_it = |block: &Block| matches!(block, Block::Section(there) if there.id == id);
        tab.blocks.retain(|block| !is_it(block));
    }
    Some(name)
}

fn put_last(doc: &mut Doc, section: Section) {
    if let Some(tab) = doc.tabs.last_mut() {
        tab.blocks.push(Block::Section(Box::new(section)));
    }
}

fn put_tab(doc: &mut Doc, tab: &TabChange) {
    let there = doc.tabs.iter().position(|there| there.id == tab.id);
    let mut index = there.unwrap_or_else(|| {
        doc.tabs.push(Tab {
            key: 0,
            id: tab.id.clone(),
            file: String::new(),
            name: String::new(),
            newline: "\n",
            blocks: Vec::new(),
            threads: Vec::new(),
            lost_answers: Default::default(),
        });
        doc.tabs.len() - 1
    });
    if let Some(after) = &tab.after {
        let tab = doc.tabs.remove(index);
        let before = doc.tabs.iter().position(|there| there.id == *after);
        index = match before {
            Some(before) => before + 1,
            None if after.is_empty() => 0,
            None => doc.tabs.len(),
        };
        doc.tabs.insert(index, tab);
    }
    if let Some(name) = &tab.name {
        doc.tabs[index].name.clone_from(name);
    }
    if let Some(file) = &tab.file {
        doc.tabs[index].file.clone_from(file);
    }
}

/// Does something to the lines of a section, as the program does. What cannot be done is not.
fn does(section: &mut Section, op: &mut LineOp, counters: &Counters) -> bool {
    let is_on_sheet = match *op {
        LineOp::Insert { at, count, .. } | LineOp::Delete { at, count, .. } => {
            (1..=MAX_ROWS).contains(&at) && (1..=MAX_ROWS).contains(&count)
        }
        LineOp::Move {
            first, count, to, ..
        } => [first, count, to]
            .iter()
            .all(|n| (1..=MAX_ROWS).contains(n)),
        _ => true,
    };
    if !is_on_sheet {
        return false;
    }
    match (&mut section.kind, &mut *op) {
        (Kind::Grid(grid), LineOp::Insert { rows, count, .. }) => {
            let (size, most) = match rows {
                true => (&mut grid.rows, MAX_ROWS),
                false => (&mut grid.columns, MAX_COLUMNS),
            };
            if *size + *count > most {
                return false;
            }
            *size += *count;
        }
        (Kind::Grid(grid), LineOp::Delete { rows, at, count }) => {
            let size = if *rows {
                &mut grid.rows
            } else {
                &mut grid.columns
            };
            *count = (*count).min((*size + 1).saturating_sub(*at));
            if *count == 0 {
                return false;
            }
            *size = (*size - *count).max(1);
        }
        (
            Kind::Grid(_) | Kind::Table(_),
            LineOp::Move {
                rows,
                first,
                count,
                to,
            },
        ) => {
            let (all_rows, columns) = section.size();
            let size = if *rows { all_rows } else { columns };
            let start = u32::from(*rows && section.grid().is_none()) + 1;
            if (*first).min(*to) < start || (*first).max(*to) + *count - 1 > size {
                return false;
            }
            if let (Kind::Table(table), false) = (&mut section.kind, *rows) {
                let from = *first as usize - 1;
                let moved: Vec<_> = table.columns.drain(from..from + *count as usize).collect();
                let to = *to as usize - 1;
                table.columns.splice(to..to, moved);
            }
        }
        (Kind::Table(table), LineOp::Insert { at, count, .. }) => {
            if table.records + *count + 1 > MAX_ROWS || *at < 2 {
                return false;
            }
            table.records += *count;
        }
        (Kind::Table(table), LineOp::Delete { at, count, .. }) => {
            let (first, last) = ((*at).max(2), (*at + *count - 1).min(table.records + 1));
            if first > last {
                return false;
            }
            (*at, *count) = (first, last - first + 1);
            table.records -= *count;
        }
        (Kind::Table(table), LineOp::Order(order)) => {
            if order.len() as u32 != table.records {
                return false;
            }
        }
        (Kind::Table(table), LineOp::AddColumn { at, name, key }) => {
            if *at == 0 || table.columns.len() as u32 >= MAX_COLUMNS {
                return false;
            }
            let key = *key.get_or(|| next(&counters.key));
            let index = (*at as usize - 1).min(table.columns.len());
            let column = Column {
                key,
                name: name.clone(),
                look: Default::default(),
                formula: None,
                question: None,
            };
            table.columns.insert(index, column);
        }
        (Kind::Table(table), LineOp::DeleteColumn { at }) => {
            if table.columns.len() < 2 || !(1..=table.columns.len()).contains(&(*at as usize)) {
                return false;
            }
            table.columns.remove(*at as usize - 1);
        }
        (Kind::Table(table), LineOp::RenameColumn { at, name }) => {
            let index = (*at as usize).wrapping_sub(1);
            let Some(column) = table.columns.get_mut(index) else {
                return false;
            };
            column.name.clone_from(name);
        }
        _ => return false,
    }
    section.kept.apply(op, counters);
    true
}

// What sections say -------------------------------------------------------------------------------

/// The items of a list of a section in a state, as in its file.
pub(super) fn items_in(step: &Step, id: Id, list: List) -> Items {
    let Some(section) = step.doc.section(id) else {
        return Vec::new();
    };
    let area = |item: Item| area_in(&step.snapshot, item);
    match (list, section.grid()) {
        (List::Scales, Some(grid)) => {
            let (apart, in_order) = Book::scales_in(grid, area);
            apart.iter().chain(&in_order).map(|scale| scale.0).collect()
        }
        (List::Unknown, Some(grid)) => {
            let seen = Book::unknown_in(grid, area).into_values();
            seen.map(|(item, _)| item).collect()
        }
        // One whose cells are gone says nothing.
        (List::Rules | List::Loops | List::Varies, _) => {
            let mut items = section.list(list);
            items.retain(|item| area(*item).is_some());
            items
        }
        _ => section.list(list),
    }
}

impl Moved {
    pub(super) fn section_change(
        &self,
        (from, onto): (&Step, &Step),
        change: &SectionChange,
        names: Option<ListChange>,
    ) -> Option<SectionChange> {
        let (old, new) = self.section(&change.name)?;
        let id = old.id;
        let mut out = SectionChange {
            name: new.name.clone(),
            source: change.source.clone(),
            ..Default::default()
        };
        for fact in &change.facts {
            out.facts.extend(self.fact(old, new, fact));
        }
        if !change.text.is_empty() {
            let words = |step: &Step| step.doc.section(id)?.words().map(str::to_owned);
            // A section that is new says it in its text.
            if let (Some(base), Some(theirs)) = (words(from), words(onto))
                && edits::fits(&base, &change.text)
            {
                out.text = match base == theirs {
                    true => change.text.clone(),
                    false => {
                        let theirs = edits::difference(&base, &theirs);
                        merge::rebase(&base, &theirs, &change.text)
                    }
                };
            }
        }
        for (list, all) in &change.lists {
            let all = match list {
                List::Names => {
                    let mut names = names.clone().unwrap_or_default();
                    for entry in names.put.iter_mut().filter_map(|put| put.entry.as_mut()) {
                        for formula in &mut entry.formulas {
                            *formula = self.formula(formula, At::Item(id));
                        }
                    }
                    names
                }
                _ => {
                    let (from, onto) = (items_in(from, id, *list), items_in(onto, id, *list));
                    all.rebase(&from, &onto, |entry| self.entry(id, *list, entry))
                }
            };
            if !all.is_empty() {
                out.lists.push((*list, all));
            }
        }
        if new.report().is_none() {
            self.cells(id, change, &mut out);
        }
        (!out.is_empty()).then_some(out)
    }

    fn fact(&self, old: &Section, new: &Section, fact: &Fact) -> Option<Fact> {
        let id = old.id;
        Some(match fact {
            Fact::Size(rows, columns) => {
                let ((all_rows, all_columns), now) = (old.size(), new.size());
                let size = (
                    self.size(id, true, (all_rows, *rows), now.0),
                    self.size(id, false, (all_columns, *columns), now.1),
                );
                if size == now {
                    return None;
                }
                Fact::Size(size.0, size.1)
            }
            Fact::Least(rows, columns) => {
                Fact::Least(self.end(id, true, *rows), self.end(id, false, *columns))
            }
            Fact::Added(rows, columns) => Fact::Added(
                (rows.0, self.end(id, true, rows.1)),
                (columns.0, self.end(id, false, columns.1)),
            ),
            Fact::Freeze(cell) => {
                let cell = cell.map(|cell| self.before(id, cell));
                Fact::Freeze(cell.filter(|cell| *cell != (1, 1)))
            }
            Fact::Paper(paper) => {
                let paper = Paper::parse(paper).ok()?;
                let rows = paper.rows.iter().map(|row| self.before(id, (*row, 1)).0);
                let columns = paper.columns.iter();
                let columns = columns.map(|column| self.before(id, (1, *column)).1);
                let paper = Paper {
                    area: paper.area.and_then(|area| self.area(id, area)),
                    rows: rows.filter(|row| (2..=MAX_ROWS).contains(row)).collect(),
                    columns: columns
                        .filter(|column| (2..=MAX_COLUMNS).contains(column))
                        .collect(),
                    ..paper
                };
                Fact::Paper(paper.write())
            }
            Fact::Plain(_) | Fact::Unknown(_) => fact.clone(),
            Fact::Look(column, patch) => {
                Fact::Look(self.column(id, *column)?, self.patch(id, patch))
            }
            Fact::Formula(column, formula) => {
                let formula = formula.as_ref();
                let formula = formula.map(|formula| self.formula(formula, At::Item(id)));
                Fact::Formula(self.column(id, *column)?, formula)
            }
            Fact::Question(column, question) => {
                let question = question.as_ref();
                let question = question.map(|question| self.question(id, question));
                Fact::Question(self.column(id, *column)?, question)
            }
            Fact::Sought(question) => {
                Fact::Sought(question.as_ref().map(|question| self.note(question)))
            }
            Fact::Sql(sql) => Fact::Sql(self.sql(sql)),
            Fact::Result(formula) => {
                let formula = formula.as_ref();
                Fact::Result(formula.map(|formula| self.formula(formula, At::Item(id))))
            }
            Fact::Across(name) => {
                let name = name.as_ref().and_then(|name| self.column_name(id, name));
                Fact::Across(name.map(str::to_owned))
            }
            Fact::Totals(totals) => Fact::Totals(*totals),
            Fact::Folded(paths) => Fact::Folded(paths.clone()),
            Fact::TableLook(look) => Fact::TableLook(look.clone()),
            Fact::Buttons(lines) => {
                let mut columns = buttons_in(lines).ok()?;
                self.buttons(&mut columns);
                Fact::Buttons(button_lines(&columns))
            }
            Fact::ColumnLook(name, patch) => {
                let name = self.column_name(id, name)?.to_owned();
                Fact::ColumnLook(name, self.patch(id, patch))
            }
            Fact::Asked(question) => Fact::Asked(self.note(question)),
        })
    }

    /// How many lines a grid has. `was` is how many it had, and how many the change gives it.
    fn size(&self, id: Id, is_row: bool, (was, wanted): (u32, u32), now: u32) -> u32 {
        if wanted == was {
            return now;
        }
        let there = self.end(id, is_row, wanted).max(1);
        match wanted > was {
            true => now.max(there),
            // Nobody else made it larger or smaller.
            false if self.end(id, is_row, was) == now => there,
            false => now,
        }
    }

    pub(super) fn entry(&self, id: Id, list: List, entry: &Entry) -> Option<Entry> {
        let mut entry = entry.clone();
        entry.look = self.patch(id, &entry.look);
        match (list, entry.of) {
            (List::Rules, Some(of)) => {
                let when = entry.formulas.first().map_or("", String::as_str);
                let (of, when) = self.for_first(id, of, when)?;
                (entry.of, entry.formulas) = (Some(of), vec![when]);
                return Some(entry);
            }
            (_, Some(of)) => entry.of = Some(self.area(id, of)?),
            (List::ColumnRules, None) => {
                if let Some(name) = &entry.name {
                    entry.name = Some(self.column_name(id, name)?.to_owned());
                }
            }
            (List::Things, None) => {
                let text = entry.words.join("\n");
                let lines: Vec<&str> = text.lines().collect();
                let (mut thing, _) = slide_format::read_thing(&lines, 0)?;
                let before = thing.clone();
                self.thing(id, &mut thing)?;
                if thing != before {
                    entry.words = vec![slide_format::write_thing(&thing).join("\n")];
                }
                return Some(entry);
            }
            _ => {}
        }
        for formula in &mut entry.formulas {
            *formula = self.formula(formula, At::Item(id));
        }
        Some(entry)
    }

    // Cells -------------------------------------------------------------------------------------

    fn cells(&self, id: Id, change: &SectionChange, out: &mut SectionChange) {
        for (cells, is_joined) in &change.merges {
            let cells = self.stretch(id, *cells);
            let cells = cells.filter(|cells| !cells.is_single());
            out.merges.extend(cells.map(|cells| (cells, *is_joined)));
        }
        for (area, choice) in &change.choices {
            let area = self.area(id, *area);
            let choice = area.map(|area| (area, self.choice(id, choice)));
            out.choices.extend(choice);
        }
        for (area, patch) in &change.lines {
            let patch = self.patch(id, patch);
            let areas = self.lines(id, *area).into_iter();
            out.lines.extend(areas.map(|area| (area, patch.clone())));
        }
        for (cells, contents) in &change.cells {
            if let ([Content::Formula { f }], false) = (&**contents, cells.is_single()) {
                let filled = self.filled(id, *cells, f).into_iter();
                let filled = filled.map(|(cells, f)| (cells, vec![Content::Formula { f }]));
                out.cells.extend(filled);
                continue;
            }
            let respelled = |content: &Content| match content {
                Content::Formula { f } => Content::Formula {
                    f: self.formula(f, At::Cell(id)),
                },
                Content::Array { array, size } => Content::Array {
                    array: self.formula(array, At::Cell(id)),
                    size: *size,
                },
                content => content.clone(),
            };
            let width = (cells.last_column - cells.column + 1) as usize;
            for (now, was) in self.split(id, *cells) {
                let contents = match contents.len() {
                    1 => vec![respelled(&contents[0])],
                    _ => {
                        let of = |(row, column): (u32, u32)| {
                            let row = (row - cells.row) as usize;
                            let content =
                                contents.get(row * width + (column - cells.column) as usize);
                            respelled(content.unwrap_or(&Content::Empty(())))
                        };
                        was.iter().map(of).collect()
                    }
                };
                out.cells.push((now, contents));
            }
        }
        for (cells, patch) in &change.looks {
            let patch = self.patch(id, patch);
            let split = self.split(id, *cells).into_iter();
            out.looks.extend(split.map(|(now, _)| (now, patch.clone())));
        }
        for (cells, link) in &change.links {
            let link = link.as_ref().map(|link| self.link(link));
            let split = self.split(id, *cells).into_iter();
            out.links.extend(split.map(|(now, _)| (now, link.clone())));
        }
        for (row, is_there) in &change.found {
            let mut row = row.clone();
            if let Some(at) = &mut row.row {
                let Some(now) = self.row(id, *at) else {
                    continue;
                };
                *at = now;
            }
            self.found(id, &mut row);
            out.found.push((row, *is_there));
        }
        out.search.clone_from(&change.search);
        for (cells, answer) in &change.answers {
            let at = self.row(id, cells.row).zip(self.column(id, cells.column));
            let at = at.map(|(row, column)| (Cells::cell(row, column), answer.clone()));
            out.answers.extend(at);
        }
    }

    // Comments ------------------------------------------------------------------------------------

    fn thread(&self, thread: &ThreadChange) -> Option<ThreadChange> {
        let mut thread = thread.clone();
        match &mut thread.what {
            OfThread::New(tab, new) => {
                self.anchor(&mut new.anchor)?;
                if self.to.tabs.iter().all(|there| there.id != *tab) {
                    // Its section can be in another one now.
                    let Anchor::Cells { section, .. } = &new.anchor else {
                        return None;
                    };
                    let (at, _) = self.to.place(self.to.named(section)?.id)?;
                    tab.clone_from(&self.to.tabs[at].id);
                }
            }
            OfThread::About(anchor) => self.anchor(anchor)?,
            _ => {}
        }
        Some(thread)
    }

    fn anchor(&self, anchor: &mut Anchor) -> Option<()> {
        if let Anchor::Cells { section, cells } = anchor
            && let Some(old) = self.from.named(section)
        {
            let new = self.to.section(old.id)?;
            *cells = self.stretch(old.id, *cells)?;
            section.clone_from(&new.name);
        }
        Some(())
    }
}
