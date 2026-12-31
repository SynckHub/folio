//! Finds what was done between two states of a book.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use folio_format::edits;
use ironcalc_base::{
    Snapshot,
    types::{ArrayKind, Cell, Col, Row, Styles, Worksheet},
};
use sheet_format::{Area, Cells, Found, Input, Look, MAX_COLUMNS, MAX_ROWS, Marked, rectangles};

use super::{
    Added, Bases, BookChange, Content, Entry, Fact, LineOp, List, LookPatch, OfThread,
    SectionChange, TabChange, ThreadChange,
    apply::OfLines,
    lines::{Way, steps},
    list::{ListChange, Put, in_order},
    skeleton::{Sign, numbers, skeleton},
};
use crate::{
    book::{
        Book, OneFormula, Step, changed_cells, formula_of, one_formula, same_kind, stored_text,
    },
    buttons::button_lines,
    doc::{Doc, Grid, Id, Item, Kind, Report, Section, Table},
    edit::free_name,
    effect::sheet_of,
    rules::link_text,
    words::{At, Words},
};

/// The words of a section that are formulas, as people see them in a state.
#[derive(Default)]
struct Frame {
    /// Of each column of a table.
    formulas: Vec<Option<String>>,
    /// The one that gives a report what it shows.
    result: Option<String>,
    lists: BTreeMap<List, Vec<(Item, Entry)>>,
    choices: Vec<(Area, String)>,
}

impl Book {
    /// What makes the second state of the first one, which both are of this book. The book has
    /// the second one, and keeps it.
    pub(crate) fn between(&mut self, from: &Step, to: &Step) -> BookChange {
        let mut change = BookChange {
            book: to.doc.counters.clone().into(),
            ..Default::default()
        };
        if Arc::ptr_eq(&from.doc, &to.doc) && to.snapshot.is_same(&from.snapshot) {
            return change;
        }
        let typing = self.typing;
        let replaced = replaced(&from.doc, &to.doc);
        self.structure(&mut change, from, to, &replaced);
        // The state after that, from which all else is told.
        let mut middle = from.clone();
        if change.moves_something() {
            self.go_to(from.clone());
            self.receives = true;
            self.apply_structure(&change)
                .expect("the program did this before");
            self.receives = false;
            self.define_names();
            middle = self.capture();
            self.go_to(to.clone());
        }
        let new: HashSet<Id> = change
            .added
            .iter()
            .filter_map(|added| added.id.get().copied())
            .collect();
        let doc = Arc::clone(&to.doc);
        let both = doc.sections().filter(|section| !new.contains(&section.id));
        let both: Vec<Id> = both.map(|section| section.id).collect();

        // What sections say.
        let touched = self.touched(&middle, to, &both);
        let mut sections: BTreeMap<usize, SectionChange> = BTreeMap::new();
        let mut typed: HashSet<(Id, u32)> = HashSet::new();
        if !touched.is_empty() {
            let after = self.frames(&touched);
            self.go_to(from.clone());
            let bases: Vec<Bases> = {
                let words = Words::new(&from.doc);
                let there = touched.iter().map(|id| from.doc.section(*id));
                let bases = there.map(|there| Some(self.bases_of(&words, there?)));
                bases.map(Option::unwrap_or_default).collect()
            };
            self.go_to(middle.clone());
            let mut needs_all = self.names_between(&mut sections, &touched, &bases, &doc, &after);
            // A formula or a kind of value can give a column a look.
            for pass in 0..3 {
                let before = self.frames(&touched);
                let mut more = Vec::new();
                for (index, id) in touched.iter().enumerate() {
                    let (Some(old), Some(new)) = (self.doc.section(*id), doc.section(*id)) else {
                        continue;
                    };
                    let mut facts = facts(old, &before[index], new, &after[index]);
                    if pass > 0 {
                        facts.retain(Fact::is_of_column);
                    }
                    for fact in &facts {
                        needs_all |= fact.is_of_column();
                        if let Fact::Formula(column, None) | Fact::Question(column, Some(_)) = fact
                            && old.columns()[*column as usize - 1].is_calculated()
                        {
                            typed.insert((*id, *column));
                        }
                    }
                    let name = new.name.clone();
                    let mut change = SectionChange {
                        name,
                        facts,
                        ..Default::default()
                    };
                    if let (0, Some(old), Some(new)) = (pass, old.words(), new.words()) {
                        change.text = edits::difference(old, new);
                    }
                    if !change.is_empty() {
                        more.push((index, change));
                    }
                }
                if more.is_empty() {
                    break;
                }
                let all: Vec<SectionChange> = more.iter().map(|(_, one)| one.clone()).collect();
                self.apply_facts(&all).expect("the program did this before");
                for (index, one) in more {
                    let there = sections.entry(index).or_insert_with(|| SectionChange {
                        name: one.name.clone(),
                        ..Default::default()
                    });
                    there.facts.extend(one.facts);
                    there.text.extend(one.text);
                }
            }
            let before = self.frames(&touched);
            for (index, id) in touched.iter().enumerate() {
                if from.doc.section(*id).is_none() {
                    continue;
                }
                let one: &mut SectionChange =
                    sections.entry(index).or_insert_with(|| SectionChange {
                        name: doc.section(*id).expect("it is there").name.clone(),
                        ..Default::default()
                    });
                let nothing = Vec::new();
                for list in List::ALL.into_iter().filter(|list| *list != List::Names) {
                    let none = Vec::new();
                    let old = before[index].lists.get(&list).unwrap_or(&none);
                    let new = after[index].lists.get(&list).unwrap_or(&none);
                    let base = bases[index].get(&list).unwrap_or(&nothing);
                    let change = ListChange::between(base, old, new);
                    if !change.is_empty() {
                        one.lists.push((list, change));
                    }
                }
                one.choices = painted_between(&before[index].choices, &after[index].choices);
                let (Some(old), Some(new)) =
                    (sheet_in(&middle.snapshot, *id), sheet_in(&to.snapshot, *id))
                else {
                    continue;
                };
                if doc
                    .section(*id)
                    .is_some_and(|section| section.grid().is_some())
                {
                    one.merges = merges(old, new);
                    one.lines = self.lines_between(*id, (&middle, old), (to, new));
                    needs_all |= !one.merges.is_empty() || !one.lines.is_empty();
                }
                of_found(&middle.doc, &doc, *id, one);
                let answers = [&middle.doc, &doc].map(|doc| {
                    let section = doc.section(*id).into_iter();
                    let all = section.flat_map(Section::open_answers);
                    all.collect::<BTreeMap<_, _>>()
                });
                let asks = |cell: &Option<(u32, u32)>| match cell {
                    Some((_, column)) => {
                        let mut columns = doc.section(*id).into_iter().flat_map(Section::columns);
                        let column = columns.nth(*column as usize - 1);
                        column.is_some_and(|column| column.question.is_some())
                    }
                    None => doc
                        .section(*id)
                        .is_some_and(|section| section.note().is_some()),
                };
                let cells: BTreeSet<_> = answers.iter().flat_map(|all| all.keys()).collect();
                for cell in cells.into_iter().filter(|cell| asks(cell)) {
                    let now = answers[1].get(cell).copied();
                    if answers[0].get(cell).copied() == now {
                        continue;
                    }
                    match cell {
                        None => one.source = Some(now.cloned()),
                        Some((row, column)) => {
                            one.answers.push((Cells::cell(*row, *column), now.cloned()));
                        }
                    }
                }
            }
            if needs_all {
                let all: Vec<SectionChange> = sections.values().cloned().collect();
                self.apply_lines(&all).expect("the program did this before");
                middle = self.capture();
            }
            self.go_to(to.clone());
        }

        // The cells.
        let words = [Words::new(&middle.doc), Words::new(&doc)];
        for id in &both {
            let index = touched.iter().position(|there| there == id);
            let index = index.unwrap_or(touched.len() + *id as usize);
            let section = doc.section(*id).expect("it is there");
            if matches!(
                section.kind,
                Kind::Text(_) | Kind::Report(_) | Kind::Charts(_) | Kind::Buttons(_)
            ) {
                continue;
            }
            let mut one = sections.remove(&index).unwrap_or_else(|| SectionChange {
                name: section.name.clone(),
                ..Default::default()
            });
            let left = left_by_varies(from, to, *id);
            self.cells_between(&mut one, &words, (&middle, to), section, &typed, &left);
            if !one.is_empty() {
                sections.insert(index, one);
            }
        }
        // Those of new sections have only what is not in their text.
        for section in doc.sections().filter(|section| new.contains(&section.id)) {
            let mut one = SectionChange {
                name: section.name.clone(),
                ..Default::default()
            };
            of_found(&middle.doc, &doc, section.id, &mut one);
            for (cell, answer) in section.open_answers() {
                match cell {
                    None => one.source = Some(Some(answer.clone())),
                    Some((row, column)) => {
                        let cell = Cells::cell(row, column);
                        one.answers.push((cell, Some(answer.clone())));
                    }
                }
            }
            if !one.is_empty() {
                sections.insert(usize::MAX - section.id as usize, one);
            }
        }
        sections.retain(|_, section| !section.is_empty());
        change.sections = sections.into_values().collect();
        let order: HashMap<&str, usize> = {
            let names = doc.sections().map(|section| section.name.as_str());
            names.zip(0..).collect()
        };
        change
            .sections
            .sort_by_key(|section| order.get(section.name.as_str()).copied());
        self.threads_between(&mut change, (from, &middle, to));
        self.typing = typing;
        change
    }

    // Where everything is ----------------------------------------------------------------

    fn structure(
        &mut self,
        change: &mut BookChange,
        from: &Step,
        to: &Step,
        replaced: &HashSet<Id>,
    ) {
        let (old, new) = (&*from.doc, &*to.doc);
        let is_kept = |doc: &Doc, id: Id| !replaced.contains(&id) && doc.section(id).is_some();
        let gone = old.sections().filter(|section| !is_kept(new, section.id));
        change.gone = gone.map(|section| section.name.clone()).collect();

        let kept = old.sections().filter(|section| is_kept(new, section.id));
        let kept: Vec<(&Section, &Section)> = kept
            .map(|section| (section, new.section(section.id).expect("it is there")))
            .collect();
        let names = kept.iter().map(|(a, b)| (a.name.clone(), b.name.clone()));
        change.renamed = renames(names, |name| {
            old.named(name).or_else(|| new.named(name)).is_some()
        });
        for (a, b) in &kept {
            let ops = line_ops(a, b);
            if !ops.is_empty() {
                change.lines.push((b.name.clone(), ops));
            }
        }

        for tab in &old.tabs {
            if new.tabs.iter().all(|there| there.id != tab.id) {
                change.tabs.push(TabChange {
                    id: tab.id.clone(),
                    gone: true,
                    ..Default::default()
                });
            }
        }
        let was = new.tabs.iter();
        let was: Vec<Option<usize>> = was
            .map(|tab| old.tabs.iter().position(|there| there.id == tab.id))
            .collect();
        for (index, stays) in in_order(&was).into_iter().enumerate() {
            let tab = &new.tabs[index];
            let before = was[index].map(|was| &old.tabs[was]);
            let said = |of: fn(&crate::doc::Tab) -> &str| {
                let is_same = before.is_some_and(|before| of(before) == of(tab));
                (!is_same).then(|| of(tab).to_owned())
            };
            let was_crlf = before.map_or("\n", |before| before.newline);
            let one = TabChange {
                id: tab.id.clone(),
                gone: false,
                name: said(|tab| &tab.name),
                file: said(|tab| &tab.file),
                after: (!stays).then(|| match index.checked_sub(1) {
                    Some(before) => new.tabs[before].id.clone(),
                    None => String::new(),
                }),
                crlf: (was_crlf != tab.newline).then_some(tab.newline == "\r\n"),
                key: (tab.key).into(),
            };
            if one.name.is_some() || one.file.is_some() || one.after.is_some() || one.crlf.is_some()
            {
                change.tabs.push(one);
            }
        }

        let counts = new.counters.counts();
        let places: Vec<(usize, usize, Id, String)> = new
            .tabs
            .iter()
            .enumerate()
            .flat_map(|(tab, it)| {
                let blocks = it.blocks.iter().enumerate();
                blocks.filter_map(move |(block, it)| match it {
                    crate::doc::Block::Section(section) => {
                        Some((tab, block, section.id, section.name.clone()))
                    }
                    _ => None,
                })
            })
            .filter(|(_, _, id, _)| !is_kept(old, *id))
            .collect();
        for (tab, block, id, name) in places {
            let text = self.text_of(tab, block).expect("it is there");
            change.added.push(Added {
                name,
                text: text.to_string(),
                id: (id).into(),
                counts: (counts).into(),
            });
        }

        // The text around them.
        let of_old = numbers(&[old]);
        let mut of_new = HashMap::new();
        let mut names: HashMap<u32, &str> = HashMap::new();
        for section in new.sections() {
            let number = match is_kept(old, section.id) {
                true => of_old[&section.id],
                false => (of_old.len() + of_new.len()) as u32,
            };
            of_new.insert(section.id, number);
            names.insert(number, &section.name);
        }
        for tab in &new.tabs {
            let before = old.tabs.iter().find(|there| there.id == tab.id);
            if before.is_some_and(|before| {
                before.newline == tab.newline
                    && before.blocks.len() == tab.blocks.len()
                    && before.blocks.iter().zip(&tab.blocks).all(|(a, b)| {
                        use crate::doc::Block::{Broken, Section, Space};
                        match (a, b) {
                            (Space(a), Space(b)) | (Broken(a, _), Broken(b, _)) => a == b,
                            (Section(a), Section(b)) => a.id == b.id && is_kept(old, a.id),
                            _ => false,
                        }
                    })
            }) {
                continue;
            }
            let before = before.map_or(String::new(), |before| skeleton(before, &of_old));
            let mut all = edits::difference(&before, &skeleton(tab, &of_new));
            for (_, text) in &mut all {
                *text = with_places(text, &mut change.placed, |number| {
                    names.get(&number).copied().unwrap_or_default().to_owned()
                });
            }
            if !all.is_empty() {
                change.texts.push((tab.id.clone(), all));
            }
        }
    }

    // What sections say --------------------------------------------------------------------

    /// The sections of which something is different besides their cells.
    fn touched(&self, from: &Step, to: &Step, both: &[Id]) -> Vec<Id> {
        let mut items: HashSet<Item> = HashSet::new();
        let changed = changed_cells((&from.snapshot, 0), (&to.snapshot, 0));
        let changed = changed.filter(|(_, _, a, b)| {
            formula_of(a.as_deref(), &from.snapshot, 0) != formula_of(b.as_deref(), &to.snapshot, 0)
        });
        items.extend(changed.map(|(row, ..)| row));
        let is_touched = |id: &Id| {
            let (Some(a), Some(b)) = (from.doc.section(*id), to.doc.section(*id)) else {
                return false;
            };
            if a.unknown != b.unknown || a.answers != b.answers || !same_kind(&a.kind, &b.kind) {
                return true;
            }
            if b.items().iter().any(|item| items.contains(item)) {
                return true;
            }
            let sheets = (sheet_in(&from.snapshot, *id), sheet_in(&to.snapshot, *id));
            let (Some(a), Some(b)) = sheets else {
                return false;
            };
            !std::ptr::eq(a, b)
                && (a.rows != b.rows || a.cols != b.cols || a.merged_cells != b.merged_cells)
        };
        let both = both.iter().copied();
        both.filter(is_touched).collect()
    }

    /// What is new with the names of cells. The book has the state after all lines went where
    /// they go, and gets the new names, so that all else is told with them. Gives whether there
    /// is anything new.
    fn names_between(
        &mut self,
        sections: &mut BTreeMap<usize, SectionChange>,
        touched: &[Id],
        bases: &[Bases],
        doc: &Doc,
        after: &[Frame],
    ) -> bool {
        let first = self.frames(touched);
        let old = &first;
        let of = |frames: &[Frame], index: usize| -> Vec<(Item, Entry)> {
            let all = frames[index].lists.get(&List::Names);
            all.cloned().unwrap_or_default()
        };
        let mut change = BookChange::default();
        let mut at = Vec::new();
        for (index, id) in touched.iter().enumerate() {
            let Some(section) = doc.section(*id) else {
                continue;
            };
            let items = bases[index].get(&List::Names).cloned().unwrap_or_default();
            let (old, new) = (of(old, index), with_keys(&of(old, index), of(after, index)));
            let place = |item: Item| items.iter().position(|there| *there == item);
            let mut names = ListChange::default();
            for (item, _) in &old {
                if new.iter().all(|(there, _)| there != item) {
                    names.gone.extend(place(*item).map(|place| place as u32));
                }
            }
            for (item, entry) in &new {
                let was = old.iter().find(|(there, _)| there == item);
                if was.is_none_or(|(_, was)| was.name != entry.name) {
                    names.put.push(Put {
                        of: was.and_then(|_| place(*item)).map(|place| place as u32),
                        entry: Some(entry.clone()),
                        after: None,
                        key: (*item).into(),
                    });
                }
            }
            change.sections.push(SectionChange {
                name: section.name.clone(),
                lists: vec![(List::Names, names)],
                ..Default::default()
            });
            at.push(index);
        }
        let is_same = |one: &SectionChange| one.lists[0].1.is_empty();
        let bases: Vec<Option<Bases>> =
            at.iter().map(|index| Some(bases[*index].clone())).collect();
        if !change.sections.iter().all(is_same) {
            self.apply_names(&change, &bases)
                .expect("the program did this before");
        }
        // One that uses another name says something else if that one is called otherwise now.
        let old = self.frames(touched);
        for ((one, index), base) in change.sections.iter_mut().zip(&at).zip(&bases) {
            let items = base.as_ref().and_then(|base| base.get(&List::Names));
            let first = first[*index].lists.get(&List::Names);
            let first = first.map_or(&[][..], Vec::as_slice);
            for (item, entry) in with_keys(first, of(after, *index)) {
                let old = of(&old, *index);
                let puts = &mut one.lists[0].1.put;
                if old.contains(&(item, entry.clone()))
                    || puts.iter().any(|put| put.key.get() == Some(&item))
                {
                    continue;
                }
                let place = items.into_iter().flatten().position(|there| *there == item);
                puts.push(Put {
                    of: place.map(|place| place as u32),
                    entry: Some(entry),
                    after: None,
                    key: (item).into(),
                });
            }
        }
        if change.sections.iter().all(is_same) {
            return false;
        }
        self.apply_names(&change, &bases)
            .expect("the program did this before");
        for (index, id) in touched.iter().enumerate() {
            let name = doc.section(*id).map(|section| &section.name);
            let one = change.sections.iter().find(|one| Some(&one.name) == name);
            if let Some(one) = one.filter(|one| !is_same(one)) {
                sections.insert(index, one.clone());
            }
        }
        true
    }

    fn frames(&self, ids: &[Id]) -> Vec<Frame> {
        let words = Words::new(&self.doc);
        let frame = |id: &Id| {
            let Some(section) = self.doc.section(*id) else {
                return Frame::default();
            };
            let text = |item: Item| words.external(&self.item(item), At::Item(*id));
            let columns = section.columns().iter();
            let result = match &section.kind {
                Kind::Report(report) => report.formula.map(text),
                _ => None,
            };
            Frame {
                formulas: columns.map(|column| column.formula.map(text)).collect(),
                result,
                lists: self.entries(&words, section),
                choices: match section.grid() {
                    Some(grid) => {
                        let choices = self.painted_choices(grid).into_iter();
                        choices
                            .map(|(area, text)| (area, text.to_owned()))
                            .collect()
                    }
                    None => Vec::new(),
                },
            }
        };
        ids.iter().map(frame).collect()
    }

    /// The looks of whole rows and columns.
    fn lines_between(
        &self,
        id: Id,
        (from, old): (&Step, &Worksheet),
        (to, new): (&Step, &Worksheet),
    ) -> Vec<(Area, LookPatch)> {
        let mut all: Vec<(Area, LookPatch)> = Vec::new();
        let (before, after) = (from.snapshot.styles(), to.snapshot.styles());
        // What waits outside of a grid is not in the files.
        let size = |step: &Step| step.doc.section(id).map_or((0, 0), Section::size);
        let (was, is) = (size(from), size(to));
        let mut add = |is_row: bool, first: i32, last: i32, a: Option<Look>, b: Option<Look>| {
            let patch = LookPatch::between(&a.unwrap_or_default(), &b.unwrap_or_default());
            if patch.is_empty() {
                return;
            }
            let (first, last) = (first as u32, last as u32);
            match all.last_mut() {
                Some((Area::Rows { last: end, .. }, there))
                    if is_row && *end + 1 == first && *there == patch =>
                {
                    *end = last;
                }
                Some((Area::Columns { last: end, .. }, there))
                    if !is_row && *end + 1 == first && *there == patch =>
                {
                    *end = last;
                }
                _ if is_row => all.push((Area::Rows { first, last }, patch)),
                _ => all.push((Area::Columns { first, last }, patch)),
            }
        };
        if old.rows != new.rows || was != is {
            let by_number = |rows: &[Row]| -> BTreeMap<i32, Row> {
                rows.iter().map(|row| (row.r, row.clone())).collect()
            };
            let (a, b) = (by_number(&old.rows), by_number(&new.rows));
            let numbers: BTreeSet<i32> = a.keys().chain(b.keys()).copied().collect();
            for row in numbers {
                let a = a.get(&row).filter(|_| row <= was.0 as i32);
                let b = b.get(&row).filter(|_| row <= is.0 as i32);
                if a != b {
                    let a = a.map(|row| self.row_look(before, row));
                    let b = b.map(|row| self.row_look(after, row));
                    add(true, row, row, a, b);
                }
            }
        }
        if old.cols != new.cols || was != is {
            let (was, is) = (was.1 as i32, is.1 as i32);
            let starts = old.cols.iter().chain(&new.cols);
            let mut starts: BTreeSet<i32> = starts.flat_map(|col| [col.min, col.max + 1]).collect();
            starts.extend([was + 1, is + 1]);
            let starts: Vec<i32> = starts.into_iter().collect();
            let of = |cols: &[Col], styles: &Styles, at: i32| {
                let mut cols = cols.iter();
                let col = cols.find(|col| (col.min..=col.max).contains(&at))?;
                Some(self.column_look(styles, col))
            };
            for pair in starts.windows(2) {
                let a = of(&old.cols, before, pair[0]).filter(|_| pair[0] <= was);
                let b = of(&new.cols, after, pair[0]).filter(|_| pair[0] <= is);
                add(false, pair[0], pair[1] - 1, a, b);
            }
        }
        all
    }

    // Cells ----------------------------------------------------------------------------------

    /// `typed` are the columns whose values are not results any more.
    fn cells_between(
        &self,
        change: &mut SectionChange,
        words: &[Words; 2],
        (from, to): (&Step, &Step),
        section: &Section,
        typed: &HashSet<(Id, u32)>,
        left_by_varies: &[Cells],
    ) {
        let id = section.id;
        let sheets = (sheet_of(&from.snapshot, id), sheet_of(&to.snapshot, id));
        let (Some(old), Some(new)) = sheets else {
            return;
        };
        let sheet_of = |step: &'_ Step, sheet: u32| {
            let sheet = step.snapshot.sheet(sheet).expect("it is there");
            let mut links = sheet.links.clone();
            let size = step.doc.section(id).map_or((0, 0), Section::size);
            links.retain(|at, _| at.0 <= size.0 as i32 && at.1 <= size.1 as i32);
            (OfLines::new(sheet, size), links)
        };
        let ((old_lines, old_links), (new_lines, new_links)) =
            (sheet_of(from, old), sheet_of(to, new));
        let is_table = section.table().is_some();
        let is_grid = section.grid().is_some();
        let was = from.doc.section(id).map_or((0, 0), Section::size);
        let is = section.size();
        let columns = section.columns();
        let shown = self.shown_only(section);
        let mut filled: BTreeMap<(u32, u32), OneFormula> = BTreeMap::new();
        let mut values: BTreeMap<(u32, u32), Content> = BTreeMap::new();
        let mut looks: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        let mut patches: Vec<LookPatch> = Vec::new();
        let mut known: HashMap<(i32, i32), Option<u32>> = HashMap::new();
        let mut same_texts: HashMap<(i32, i32), bool> = HashMap::new();
        let mut put = |at: (u32, u32), cell: Option<&Cell>| match cell {
            Some(
                Cell::CellFormula { f, .. }
                | Cell::ArrayFormula {
                    f,
                    kind: ArrayKind::Dynamic,
                    ..
                },
            ) => {
                let there = formula_of(cell, &to.snapshot, new);
                let one = there.map_or((*f, None), |formula| one_formula(*f, formula, at));
                filled.insert(at, one);
            }
            Some(Cell::ArrayFormula { r, .. }) => {
                let array = self.formula_text(&words[1], id, at.0 as i32, at.1 as i32);
                let size = (r.1.max(1) as u32, r.0.max(1) as u32);
                values.insert(at, Content::Array { array, size });
            }
            Some(cell) => {
                let content = Content::of(self.input_of(&words[1], id, at, cell));
                values.insert(at, content);
            }
            None => _ = values.insert(at, Content::Empty(())),
        };
        let is_of_book = |row: u32, column: u32| {
            !is_table
                || row > 1
                    && columns
                        .get(column as usize - 1)
                        .is_some_and(|c| !c.is_calculated())
        };
        for (row, column, a, b) in changed_cells((&from.snapshot, old), (&to.snapshot, new)) {
            let at = (row as u32, column as u32);
            if !is_of_book(at.0, at.1) {
                continue;
            }
            let was_inside = !is_grid || at.0 <= was.0 && at.1 <= was.1;
            let is_inside = !is_grid || at.0 <= is.0 && at.1 <= is.1;
            let a = a.as_deref().filter(|_| was_inside);
            let b = b.as_deref().filter(|_| is_inside);
            let is_shown = shown.iter().any(|cells| cells.contains(at.0, at.1));
            if !is_shown && !typed.contains(&(id, at.1)) {
                let mut same_formula = |a: &Cell, b: &Cell| {
                    let pair = (a.get_formula()?, b.get_formula()?);
                    let is_same = *same_texts.entry(pair).or_insert_with(|| {
                        let a = formula_of(Some(a), &from.snapshot, old).map(stored_text);
                        let b = formula_of(Some(b), &to.snapshot, new).map(stored_text);
                        let (Some(a), Some(b)) = (a, b) else {
                            return false;
                        };
                        let at = At::Cell(id);
                        words[0].external(a, at) == words[1].external(b, at)
                    });
                    Some(is_same)
                };
                let is_same = match (kind_of(a), kind_of(b)) {
                    (Holds::Nothing, Holds::Nothing) => true,
                    (Holds::Value(a), Holds::Value(b)) => same_value(a, b),
                    (Holds::Formula(a, one), Holds::Formula(b, other)) => {
                        one == other && same_formula(a, b) == Some(true)
                    }
                    _ => false,
                };
                if !is_same {
                    put(at, b);
                }
            }
            // An empty cell of a table looks as its column does, as the file has no place to say
            // something else of it.
            let is_empty = |cell: Option<&Cell>| matches!(kind_of(cell), Holds::Nothing);
            if is_table && is_empty(b) {
                continue;
            }
            let a = a.filter(|_| !is_table || !is_empty(a));
            let styles = (
                a.map_or_else(|| old_lines.style(row, column), Cell::get_style),
                b.map_or_else(|| new_lines.style(row, column), Cell::get_style),
            );
            let patch = *known.entry(styles).or_insert_with(|| {
                let look = |step: &Step, style| self.look_in(step.snapshot.styles(), style);
                let (mut a, mut b) = (look(from, styles.0), look(to, styles.1));
                if is_table {
                    // The rest is of the column.
                    (a, b) = (only_marks(&a), only_marks(&b));
                }
                let patch = LookPatch::between(&a, &b);
                (!patch.is_empty()).then(|| {
                    let known = patches.iter().position(|there| *there == patch);
                    known.unwrap_or_else(|| {
                        patches.push(patch);
                        patches.len() - 1
                    }) as u32
                })
            });
            if let Some(patch) = patch {
                looks.insert(at, patch);
            }
        }
        // What was a result is a value now, which others may not have.
        let sheet = self.worksheet(id);
        let mut again = |cells: Cells| {
            for (row, column) in cells.iter() {
                let cell = sheet.cell(row as i32, column as i32);
                put((row, column), cell.as_deref());
            }
        };
        for (_, column) in typed.iter().filter(|(of, _)| *of == id) {
            if section.size().0 > 1 {
                again(Cells {
                    row: 2,
                    column: *column,
                    last_row: section.size().0,
                    last_column: *column,
                });
            }
        }
        for cells in left_by_varies {
            again(*cells);
        }

        for (cells, _) in rectangles(filled) {
            let f = self.formula_text(&words[1], id, cells.row as i32, cells.column as i32);
            change.cells.push((cells, vec![Content::Formula { f }]));
        }
        change.cells.extend(blocks(values));
        change
            .cells
            .sort_by_key(|(cells, _)| (cells.row, cells.column));
        let looks = rectangles(looks).into_iter();
        change
            .looks
            .extend(looks.map(|(cells, patch)| (cells, patches[patch as usize].clone())));

        if old_links != new_links {
            let keys: BTreeSet<_> = old_links.keys().chain(new_links.keys()).collect();
            let mut texts: Vec<Option<String>> = Vec::new();
            let mut places = BTreeMap::new();
            for at in keys {
                let (old, new) = (
                    old_links.get(at).map(link_text),
                    new_links.get(at).map(link_text),
                );
                if old == new {
                    continue;
                }
                let known = texts.iter().position(|there| *there == new);
                let index = known.unwrap_or_else(|| {
                    texts.push(new);
                    texts.len() - 1
                });
                places.insert((at.0 as u32, at.1 as u32), index);
            }
            let places = rectangles(places).into_iter();
            change.links = places
                .map(|(cells, index)| (cells, texts[index].clone()))
                .collect();
        }
    }

    // Comments ----------------------------------------------------------------------------------

    /// `middle` is the state after everything went where it goes. The book has the last one.
    fn threads_between(
        &mut self,
        change: &mut BookChange,
        (from, middle, to): (&Step, &Step, &Step),
    ) {
        let is_same = |a: &Doc, b: &Doc| {
            let threads = |doc: &Doc| doc.tabs.iter().map(|tab| tab.threads.len()).sum::<usize>();
            threads(a) == 0 && threads(b) == 0
        };
        if is_same(&from.doc, &to.doc) {
            return;
        }
        let written = |book: &Self| -> Vec<(String, sheet_format::Thread)> {
            let tabs = book.doc.tabs.iter();
            let all =
                tabs.flat_map(|tab| tab.threads.iter().map(|thread| (tab.id.clone(), thread)));
            all.map(|(tab, thread)| (tab, book.write_thread(thread)))
                .collect()
        };
        let new = written(self);
        self.go_to(middle.clone());
        let old = written(self);
        self.go_to(to.clone());
        let mut put = |id: &str, what: OfThread| {
            let id = id.to_owned();
            change.threads.push(ThreadChange { id, what });
        };
        for (_, thread) in &old {
            if new.iter().all(|(_, there)| there.id != thread.id) {
                put(&thread.id, OfThread::Gone);
            }
        }
        for (tab, thread) in new {
            let Some((_, was)) = old.iter().find(|(_, there)| there.id == thread.id) else {
                let id = thread.id.clone();
                put(&id, OfThread::New(tab, thread));
                continue;
            };
            let id = &thread.id;
            if was.resolved != thread.resolved {
                put(id, OfThread::Resolved(thread.resolved));
            }
            if was.anchor != thread.anchor {
                put(id, OfThread::About(thread.anchor.clone()));
            }
            for comment in &thread.comments {
                if !was.comments.contains(comment) {
                    put(id, OfThread::Comment(comment.clone()));
                }
            }
            for comment in &was.comments {
                if thread.comments.iter().all(|there| there.id != comment.id) {
                    put(id, OfThread::CommentGone(comment.id.clone()));
                }
            }
        }
    }
}

impl BookChange {
    /// Whether formulas can say something else after its first part.
    fn moves_something(&self) -> bool {
        !(self.gone.is_empty()
            && self.renamed.is_empty()
            && self.lines.is_empty()
            && self.added.is_empty()
            && self.tabs.is_empty())
            || !self.placed.is_empty()
    }
}

impl Fact {
    fn is_of_column(&self) -> bool {
        matches!(
            self,
            Self::Look(..) | Self::Formula(..) | Self::Question(..)
        )
    }
}

impl Content {
    pub(super) fn of(input: Input) -> Self {
        match input {
            Input::Empty => Self::Empty(()),
            Input::Boolean(value) => Self::Boolean(value),
            Input::Number(number, _) => Self::Number(number),
            Input::Text(text) => Self::Text(text),
            Input::Formula(f) => Self::Formula { f },
            Input::Error(error) => Self::Error { error },
            Input::Marked(marked) => Self::of_marked(&marked),
        }
    }

    fn of_marked(marked: &Marked) -> Self {
        let runs = marked.runs().iter();
        Self::Marked {
            marked: marked.text().into(),
            runs: runs
                .map(|(range, marks)| (range.start, range.end, marks.bits()))
                .collect(),
        }
    }
}

/// What a cell has by itself.
enum Holds<'a> {
    Nothing,
    Value(&'a Cell),
    /// And how many cells it fills, if that is said.
    Formula(&'a Cell, Option<(i32, i32)>),
}

fn kind_of(cell: Option<&Cell>) -> Holds<'_> {
    match cell {
        None | Some(Cell::EmptyCell { .. } | Cell::SpillCell { .. }) => Holds::Nothing,
        Some(cell) => match cell {
            Cell::ArrayFormula {
                r,
                kind: ArrayKind::Cse,
                ..
            } => Holds::Formula(cell, Some(*r)),
            Cell::CellFormula { .. } | Cell::ArrayFormula { .. } => Holds::Formula(cell, None),
            _ => Holds::Value(cell),
        },
    }
}

fn same_value(a: &Cell, b: &Cell) -> bool {
    match (a, b) {
        (Cell::BooleanCell { v: a, .. }, Cell::BooleanCell { v: b, .. }) => a == b,
        (Cell::NumberCell { v: a, .. }, Cell::NumberCell { v: b, .. }) => {
            a.to_bits() == b.to_bits()
        }
        (Cell::ErrorCell { ei: a, .. }, Cell::ErrorCell { ei: b, .. }) => a == b,
        // Each text is kept once.
        (Cell::SharedString { si: a, .. }, Cell::SharedString { si: b, .. }) => a == b,
        _ => false,
    }
}

pub(super) fn only_marks(look: &Look) -> Look {
    let mut marks = Look::default();
    marks.mark(look.marks());
    marks
}

/// A section that was read again has its names anew. One that is called as before is the same.
fn with_keys(old: &[(Item, Entry)], mut new: Vec<(Item, Entry)>) -> Vec<(Item, Entry)> {
    for index in 0..new.len() {
        let is_known = |item: Item| old.iter().any(|(there, _)| *there == item);
        if is_known(new[index].0) {
            continue;
        }
        let mut same = old
            .iter()
            .filter(|(_, there)| there.name == new[index].1.name);
        if let Some((item, _)) = same.find(|(item, _)| new.iter().all(|(there, _)| there != item)) {
            new[index].0 = *item;
        }
    }
    new
}

/// Sections that have the name and the number of an earlier one, but none of what it was.
pub(super) fn replaced(from: &Doc, to: &Doc) -> HashSet<Id> {
    let is_other = |old: &Section, new: &Section| match (&old.kind, &new.kind) {
        (Kind::Text(_), Kind::Text(_))
        | (Kind::Grid(_), Kind::Grid(_))
        | (Kind::Charts(_), Kind::Charts(_))
        | (Kind::Buttons(_), Kind::Buttons(_)) => false,
        (Kind::Table(old), Kind::Table(new)) => {
            let mut keys = old.columns.iter().map(|column| column.key);
            !keys.any(|key| new.columns.iter().any(|column| column.key == key))
        }
        (Kind::Report(old), Kind::Report(new)) => old.note.is_some() != new.note.is_some(),
        _ => true,
    };
    let new = to.sections();
    let other = new.filter(|new| from.section(new.id).is_some_and(|old| is_other(old, new)));
    other.map(|section| section.id).collect()
}

/// New names one after the other, so that no two have the same one at any time. `is_taken` says
/// which names others have, that no new name is for a moment.
pub(super) fn renames(
    names: impl Iterator<Item = (String, String)>,
    is_taken: impl Fn(&str) -> bool,
) -> Vec<(String, String)> {
    let mut now: Vec<(String, String)> = names.collect();
    let mut all = Vec::new();
    loop {
        let is_free = |index: usize, name: &str| {
            let lower = name.to_lowercase();
            let mut others = now.iter().enumerate();
            others.all(|(other, (there, _))| other == index || there.to_lowercase() != lower)
        };
        let mut left = (0..now.len()).filter(|index| now[*index].0 != now[*index].1);
        let Some(first) = left.clone().next() else {
            return all;
        };
        let (index, new) = match left.find(|index| is_free(*index, &now[*index].1)) {
            Some(index) => (index, now[index].1.clone()),
            // They take each other's name.
            None => (
                first,
                free_name(&now[first].0, |name| {
                    !is_free(first, name)
                        || is_taken(name)
                        || now.iter().any(|(_, new)| new.eq_ignore_ascii_case(name))
                }),
            ),
        };
        all.push((now[index].0.clone(), new.clone()));
        now[index].0 = new;
    }
}

fn line_ops(old: &Section, new: &Section) -> Vec<LineOp> {
    match (&old.kind, &new.kind) {
        (Kind::Grid(_), Kind::Grid(_)) => {
            let mut ops = steps(&old.kept.rows, &new.kept.rows, true);
            ops.extend(steps(&old.kept.columns, &new.kept.columns, false));
            ops
        }
        (Kind::Table(before), Kind::Table(after)) => {
            let mut ops = steps(&old.kept.rows, &new.kept.rows, true);
            column_ops(before, after, &mut ops);
            ops
        }
        _ => Vec::new(),
    }
}

fn column_ops(old: &Table, new: &Table, ops: &mut Vec<LineOp>) {
    let keys = |table: &Table| -> Vec<u32> { table.columns.iter().map(|c| c.key).collect() };
    let (before, after) = (keys(old), keys(new));
    if before != after {
        let lines =
            |keys: &[u32]| super::lines::Lines::from_keys(keys.iter().map(|key| u64::from(*key)));
        let kept: Vec<u32> = after
            .iter()
            .copied()
            .filter(|key| before.contains(key))
            .collect();
        ops.extend(
            steps(&lines(&before), &lines(&kept), false)
                .into_iter()
                .flat_map(|op| {
                    match op {
                        // From the last one, so that the others stay where they are.
                        LineOp::Delete { at, count, .. } => {
                            let gone = (at..at + count).rev();
                            gone.map(|at| LineOp::DeleteColumn { at }).collect()
                        }
                        op => vec![op],
                    }
                }),
        );
    }
    let there = new
        .columns
        .iter()
        .filter(|column| before.contains(&column.key));
    let mut names = there.map(|column| {
        let was = old.columns.iter().find(|there| there.key == column.key);
        (was.expect("it was there").name.clone(), column.name.clone())
    });
    let mut now: Vec<String> = names.clone().map(|(old, _)| old).collect();
    let is_taken = |name: &str| {
        let mut columns = old.columns.iter().chain(&new.columns);
        columns.any(|column| column.name.to_lowercase() == name.to_lowercase())
    };
    for (old, name) in renames(&mut names, is_taken) {
        let at = now
            .iter()
            .position(|there| *there == old)
            .expect("it is there");
        now[at].clone_from(&name);
        let at = at as u32 + 1;
        ops.push(LineOp::RenameColumn { at, name });
    }
    for (at, column) in (1u32..).zip(&new.columns) {
        if !before.contains(&column.key) {
            let name = column.name.clone();
            let key = column.key.into();
            ops.push(LineOp::AddColumn { at, name, key });
        }
    }
}

/// A text in which signs stand for sections by their place in this list. `name` gives the name of
/// one by the number that it has there.
pub(super) fn with_places(
    text: &str,
    placed: &mut Vec<String>,
    name: impl Fn(u32) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match Sign::read(c) {
            Some(Sign::There(number)) => {
                let name = name(number);
                let known = placed.iter().position(|there| *there == name);
                let index = known.unwrap_or_else(|| {
                    placed.push(name);
                    placed.len() - 1
                });
                out.push(Sign::Placed(index as u32).write());
            }
            _ => out.push(c),
        }
    }
    out
}

pub(super) fn sheet_in(snapshot: &Snapshot, id: Id) -> Option<&Worksheet> {
    snapshot.sheet(sheet_of(snapshot, id)?)
}

/// The cells in which results stay as values, since they are not worked out any more for other
/// values of a cell.
fn left_by_varies(from: &Step, to: &Step, id: Id) -> Vec<Cells> {
    let sections = (from.doc.section(id), to.doc.section(id));
    let (Some(old), Some(new)) = sections else {
        return Vec::new();
    };
    let (Some(was), Some(is)) = (old.grid(), new.grid()) else {
        return Vec::new();
    };
    let mut left = Vec::new();
    for (item, _, _) in &was.varies {
        if is.varies.iter().any(|(there, _, _)| there == item) {
            continue;
        }
        let Some(Area::Cells(cells)) = area_in(&from.snapshot, *item) else {
            continue;
        };
        let rows = Way::new(&old.kept.rows, &new.kept.rows).split(cells.row, cells.last_row);
        let columns =
            Way::new(&old.kept.columns, &new.kept.columns).split(cells.column, cells.last_column);
        for (row, last_row, _) in rows {
            for (column, last_column, _) in &columns {
                left.push(Cells {
                    row,
                    column: *column,
                    last_row,
                    last_column: *last_column,
                });
            }
        }
    }
    left
}

/// The cells that an item was about in a state.
pub(super) fn area_in(snapshot: &Snapshot, item: Item) -> Option<Area> {
    let cell = snapshot.cells(0)?.cell(item, 1)?.into_owned();
    let text = stored_text(formula_of(Some(&cell), snapshot, 0)?);
    // Absolute references are stored as `Sheet!R2C3:R4C5`.
    let place = text.rsplit_once('!')?.1.trim_end_matches(')');
    let corner = |text: &str| -> Option<(u32, u32)> {
        let (row, column) = text.strip_prefix('R')?.split_once('C')?;
        Some((row.parse().ok()?, column.parse().ok()?))
    };
    let (first, last) = place.split_once(':').unwrap_or((place, place));
    let ((row, column), (last_row, last_column)) = (corner(first)?, corner(last)?);
    Some(match ((row, last_row), (column, last_column)) {
        ((1, MAX_ROWS), _) => Area::Columns {
            first: column,
            last: last_column,
        },
        (_, (1, MAX_COLUMNS)) => Area::Rows {
            first: row,
            last: last_row,
        },
        _ => Area::Cells(Cells {
            row,
            column,
            last_row,
            last_column,
        }),
    })
}

fn merges(old: &Worksheet, new: &Worksheet) -> Vec<(Cells, bool)> {
    let of = |sheet: &Worksheet| -> Vec<(u32, u32, u32, u32)> {
        let merged = sheet.merged_cells.iter();
        let mut all: Vec<_> = merged
            .map(|merge| {
                let (row, column) = (merge.row as u32, merge.column as u32);
                (
                    row,
                    column,
                    merge.last_row() as u32,
                    merge.last_column() as u32,
                )
            })
            .collect();
        all.sort_unstable();
        all
    };
    let (old, new) = (of(old), of(new));
    let cells = |&(row, column, last_row, last_column): &(u32, u32, u32, u32)| Cells {
        row,
        column,
        last_row,
        last_column,
    };
    let gone = old.iter().filter(|merge| !new.contains(merge));
    let come = new.iter().filter(|merge| !old.contains(merge));
    let gone = gone.map(|merge| (cells(merge), false));
    gone.chain(come.map(|merge| (cells(merge), true))).collect()
}

/// Neighbours as one block, with one value if they all have the same.
pub(super) fn blocks(mut values: BTreeMap<(u32, u32), Content>) -> Vec<(Cells, Vec<Content>)> {
    let mut blocks: Vec<(Cells, Vec<Content>)> = Vec::new();
    // The last block that ends in each column, by where it starts and ends.
    let mut open: HashMap<(u32, u32), usize> = HashMap::new();
    let is_alone = |content: &Content| matches!(content, Content::Array { .. });
    let is_empty = |content: &Content| matches!(content, Content::Empty(()));
    while let Some(((row, column), first)) = values.pop_first() {
        let kind = is_empty(&first);
        let mut run = vec![first];
        while !is_alone(&run[0])
            && let next = (row, column + run.len() as u32)
            && values
                .get(&next)
                .is_some_and(|next| !is_alone(next) && is_empty(next) == kind)
        {
            run.extend(values.remove(&next));
        }
        let last = column + run.len() as u32 - 1;
        let above = open.get(&(column, last)).map(|index| &mut blocks[*index]);
        match above {
            Some((cells, contents))
                if cells.last_row + 1 == row
                    && !is_alone(&run[0])
                    && !is_alone(&contents[0])
                    && is_empty(&contents[0]) == kind =>
            {
                cells.last_row = row;
                contents.extend(run);
            }
            _ => {
                open.insert((column, last), blocks.len());
                let cells = Cells {
                    row,
                    column,
                    last_row: row,
                    last_column: last,
                };
                blocks.push((cells, run));
            }
        }
    }
    for (_, contents) in &mut blocks {
        // A formula in each of them would be another one for each.
        let is_same = !matches!(contents[0], Content::Formula { .. });
        if is_same && contents.iter().all(|content| *content == contents[0]) {
            contents.truncate(1);
        }
    }
    blocks
}

fn facts(old: &Section, before: &Frame, new: &Section, after: &Frame) -> Vec<Fact> {
    let mut facts = Vec::new();
    if old.unknown != new.unknown {
        facts.push(Fact::Unknown(new.unknown.clone()));
    }
    match (&old.kind, &new.kind) {
        (Kind::Grid(old), Kind::Grid(new)) => of_grid(old, new, &mut facts),
        (Kind::Table(old), Kind::Table(new)) => {
            if old.look != new.look {
                facts.push(Fact::TableLook(new.look.write()));
            }
            if old.question != new.question {
                facts.push(Fact::Sought(new.question.clone()));
            }
            for (index, (old, new)) in old.columns.iter().zip(&new.columns).enumerate() {
                let column = index as u32 + 1;
                let formula = after.formulas[index].clone();
                if before.formulas[index] != formula {
                    facts.push(Fact::Formula(column, formula));
                }
                if old.question != new.question {
                    facts.push(Fact::Question(column, new.question.clone()));
                }
                let patch = LookPatch::between(&old.look, &new.look);
                if !patch.is_empty() {
                    facts.push(Fact::Look(column, patch));
                }
            }
        }
        (Kind::Buttons(old), Kind::Buttons(new)) if old != new => {
            facts.push(Fact::Buttons(button_lines(new)));
        }
        (Kind::Report(old), Kind::Report(new)) => {
            of_report(old, new, &mut facts);
            if before.result != after.result {
                facts.push(Fact::Result(after.result.clone()));
            }
        }
        _ => {}
    }
    facts
}

/// What was found for the records of a table since then.
fn of_found(from: &Doc, to: &Doc, id: Id, one: &mut SectionChange) {
    let [old, new] = [from, to].map(|doc| doc.section(id).and_then(Section::found));
    let rows = |found: Option<&Found>| found.map_or_else(Vec::new, |found| found.rows.clone());
    let (before, after) = (rows(old), rows(new));
    if new.is_none() || before == after && old.map(|old| &old.search) == new.map(|new| &new.search)
    {
        return;
    }
    let gone = before
        .iter()
        .filter(|row| !after.iter().any(|there| there.is_same(row)));
    one.found.extend(gone.map(|row| (row.clone(), false)));
    let put = after.iter().filter(|row| !before.contains(row));
    one.found.extend(put.map(|row| (row.clone(), true)));
    if old.map(|old| &old.search) != new.map(|new| &new.search) {
        one.search = new.map(|new| new.search.clone());
    }
}

fn of_grid(old: &Grid, new: &Grid, facts: &mut Vec<Fact>) {
    if (old.rows, old.columns) != (new.rows, new.columns) {
        facts.push(Fact::Size(new.rows, new.columns));
    }
    if old.least != new.least {
        facts.push(Fact::Least(new.least.0, new.least.1));
    }
    if old.added != new.added {
        let (rows, columns) = new.added;
        facts.push(Fact::Added(
            (rows.count, rows.last),
            (columns.count, columns.last),
        ));
    }
    if old.freeze != new.freeze {
        facts.push(Fact::Freeze(new.freeze));
    }
    if old.paper != new.paper {
        facts.push(Fact::Paper(new.paper.write()));
    }
    if old.plain != new.plain {
        facts.push(Fact::Plain(new.plain));
    }
}

fn of_report(old: &Report, new: &Report, facts: &mut Vec<Fact>) {
    if old.sql != new.sql {
        facts.push(Fact::Sql(new.sql.clone()));
    }
    if old.across != new.across {
        facts.push(Fact::Across(new.across.clone()));
    }
    if old.totals != new.totals {
        facts.push(Fact::Totals(new.totals));
    }
    if old.folded != new.folded {
        facts.push(Fact::Folded(new.folded.clone()));
    }
    let mut names: Vec<&String> = Vec::new();
    for (name, _) in old.looks.iter().chain(&new.looks) {
        if !names
            .iter()
            .any(|there| there.to_lowercase() == name.to_lowercase())
        {
            names.push(name);
        }
    }
    for name in names {
        let look = |report: &Report| {
            let mut looks = report.looks.iter();
            let there = looks.find(|(of, _)| of.to_lowercase() == name.to_lowercase());
            there.map(|(_, look)| look.clone()).unwrap_or_default()
        };
        let patch = LookPatch::between(&look(old), &look(new));
        if !patch.is_empty() {
            facts.push(Fact::ColumnLook(name.clone(), patch));
        }
    }
    if let (Some(old), Some(new)) = (&old.note, &new.note)
        && old.question != new.question
    {
        facts.push(Fact::Asked(new.question.clone()));
    }
}

/// Where something else can be chosen, `none` for anything.
fn painted_between(old: &[(Area, String)], new: &[(Area, String)]) -> Vec<(Area, String)> {
    if old == new {
        return Vec::new();
    }
    let cells = |area: &Area| {
        area.within(MAX_ROWS, MAX_COLUMNS)
            .expect("it is on the sheet")
    };
    let (mut rows, mut columns) = (vec![1, MAX_ROWS + 1], vec![1, MAX_COLUMNS + 1]);
    for (area, _) in old.iter().chain(new) {
        let cells = cells(area);
        rows.extend([cells.row, cells.last_row + 1]);
        columns.extend([cells.column, cells.last_column + 1]);
    }
    for starts in [&mut rows, &mut columns] {
        starts.sort_unstable();
        starts.dedup();
    }
    let mut left: BTreeMap<(u32, u32), &str> = BTreeMap::new();
    for (index, row) in rows[..rows.len() - 1].iter().enumerate() {
        for (along, column) in columns[..columns.len() - 1].iter().enumerate() {
            let of = |all: &'_ [(Area, String)]| {
                let mut all = all.iter().enumerate().rev();
                let found = all.find(|(_, (area, _))| cells(area).contains(*row, *column));
                found.map(|(index, _)| index)
            };
            let text =
                |all: &[(Area, String)]| of(all).map_or("none", |at| all[at].1.as_str()).to_owned();
            if text(old) != text(new) {
                let choice = of(new).map_or("none", |at| new[at].1.as_str());
                left.insert((index as u32 + 1, along as u32 + 1), choice);
            }
        }
    }
    let areas = rectangles(left).into_iter().map(|(places, choice)| {
        let (first, last) = (
            rows[places.row as usize - 1],
            rows[places.last_row as usize] - 1,
        );
        let from = columns[places.column as usize - 1];
        let to = columns[places.last_column as usize] - 1;
        let area = match (last == MAX_ROWS, to == MAX_COLUMNS) {
            (true, _) if first == 1 => Area::Columns {
                first: from,
                last: to,
            },
            (_, true) if from == 1 => Area::Rows { first, last },
            _ => Area::Cells(Cells {
                row: first,
                column: from,
                last_row: last,
                last_column: to,
            }),
        };
        (area, choice.to_owned())
    });
    areas.collect()
}
