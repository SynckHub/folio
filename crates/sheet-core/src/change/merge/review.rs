//! What only one of two people did in the sheets, one thing after the other, for the other one who
//! keeps it or not. What is refused is taken out of the state or the change that it is in, before
//! the two come together.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use folio_format::settle::{Choose, Clash, Side};
use sheet_format::{Area, Cells, Input, Section as Written};

use super::{
    Said, States, entry_text, fact_text, facts_said, in_section, patch_text, tab_of,
    typed::{Typed, leave_for_later, said_in},
};
use crate::{
    book::{Book, Result, Step},
    change::{
        BookChange, BookState, Fact, LookPatch, SectionChange,
        check::of_formula,
        lines::{Lines, steps},
        make::replaced,
        rebase::Keeps,
        respell::{Moved, without_answers},
        reversal::leave,
    },
    doc::{Block, Doc, Id, Section},
    edit::free_name,
    formula::quote,
};

/// The cells of a larger block that came at once, such as a pasted one, are one question.
const EACH: u64 = 12;
/// So many of them are shown.
const SHOWN: usize = 3;

/// The first ones of some texts, for a question.
pub(super) fn shown(texts: impl Iterator<Item = String>) -> Option<String> {
    let texts = texts.filter(|text| !text.is_empty());
    let mut shown: Vec<String> = texts.take(SHOWN + 1).collect();
    if shown.len() > SHOWN {
        shown[SHOWN] = "…".into();
    }
    (!shown.is_empty()).then(|| shown.join("\n"))
}

fn asked(part: &str, what: &'static str, place: String) -> Clash {
    Clash {
        part: part.to_owned(),
        what,
        place,
        is_alone: true,
        ..Clash::default()
    }
}

/// What was there, and is as it was in mine, and what they made of it.
fn changed(clash: Clash, was: Option<String>, theirs: Option<String>) -> Clash {
    Clash {
        base: was.clone(),
        mine: was,
        theirs,
        ..clash
    }
}

fn stretches(lines: impl Iterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for line in lines {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == line => *last = line,
            _ => runs.push((line, line)),
        }
    }
    runs
}

/// What some lines are called.
fn place_of_lines(section: &Section, rows: bool, (first, last): (u32, u32)) -> String {
    match (rows, section.columns()) {
        (true, _) => in_section(section, Area::Rows { first, last }),
        (_, []) => in_section(section, Area::Columns { first, last }),
        (_, columns) => {
            let columns = &columns[first as usize - 1..last as usize];
            let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
            format!("{}[{}]", quote(&section.name), names.join(", "))
        }
    }
}

fn has_lines(change: &BookChange, name: &str) -> bool {
    let mut lines = change.lines.iter();
    lines.any(|(there, ops)| there == name && !ops.is_empty())
}

/// The sections that a change does something in, also if it only gives them another size. `was` is
/// the change before anything of it was refused.
pub(super) fn sections_of(
    change: &BookChange,
    was: &BookChange,
    base: &Step,
    theirs: &Step,
) -> HashSet<Id> {
    let find = |name: &str| {
        let there = base.doc.named(name).or_else(|| theirs.doc.named(name));
        there.map(|section| section.id)
    };
    let mut all: HashSet<Id> = HashSet::new();
    let lines = change.lines.iter().filter(|(_, ops)| !ops.is_empty());
    all.extend(lines.filter_map(|(name, _)| find(name)));
    for one in change.sections.iter().filter(|one| !one.is_empty()) {
        let Some(id) = find(&one.name) else {
            continue;
        };
        let size = base.doc.section(id).map(Section::size);
        let is_as_before = one.facts.iter().all(|fact| match fact {
            Fact::Size(rows, columns) => Some((*rows, *columns)) == size,
            _ => true,
        });
        // Another size only came with the lines that are refused.
        let is_left = has_lines(was, &one.name) && !has_lines(change, &one.name);
        if !is_only_size(one) || !is_as_before && !is_left {
            all.insert(id);
        }
    }
    all
}

fn is_only_size(change: &SectionChange) -> bool {
    let is_size = |fact: &Fact| matches!(fact, Fact::Size(..) | Fact::Least(..) | Fact::Added(..));
    let rest = SectionChange {
        facts: Vec::new(),
        ..change.clone()
    };
    !change.facts.is_empty() && change.facts.iter().all(is_size) && rest.is_empty()
}

/// Whether a look came with what the cells say, such as the format of a price.
pub(super) fn is_told_by_cells(change: &SectionChange, look: &Cells) -> bool {
    change.cells.iter().any(|(cells, _)| {
        let is_one = look.count() == 1 && cells.count() <= EACH;
        cells == look || is_one && cells.contains(look.row, look.column)
    })
}

/// The formulas of a section, in one order.
fn formulas_in(section: &mut Written) -> Vec<&mut String> {
    fn of_cell(input: &mut Input) -> Option<&mut String> {
        match input {
            Input::Formula(text) => Some(text),
            _ => None,
        }
    }
    match section {
        Written::Text(_) | Written::Charts(_) | Written::Buttons(_) => Vec::new(),
        Written::Grid(grid) => {
            let names = grid.names.iter_mut().map(|(_, text)| text);
            let rules = grid.rules.iter_mut().map(|rule| &mut rule.when);
            let cells = grid.cells.iter_mut().flatten().filter_map(of_cell);
            let all = names.chain(&mut grid.checks).chain(rules).chain(cells);
            all.collect()
        }
        Written::Table(table) => {
            let columns = table.columns.iter_mut();
            let columns = columns.filter_map(|column| column.formula.as_mut());
            let rules = table.rules.iter_mut().map(|rule| &mut rule.when);
            let cells = table.records.iter_mut().flatten().filter_map(of_cell);
            let all = columns.chain(&mut table.checks).chain(rules).chain(cells);
            all.collect()
        }
        Written::Report(report) => {
            let rules = report.rules.iter_mut().map(|rule| &mut rule.when);
            rules.chain(&mut report.formula).collect()
        }
    }
}

fn line_kind(rows: bool) -> &'static str {
    if rows { "row" } else { "column" }
}

fn lines_of(section: &Section, rows: bool) -> u32 {
    if rows {
        section.size().0
    } else {
        section.size().1
    }
}

/// The keys of the lines of a section, without those after its end.
fn keys_of(section: &Section, rows: bool) -> Vec<u64> {
    let runs = section.kept.of(rows).keys(1, lines_of(section, rows));
    let runs = runs.into_iter();
    runs.flat_map(|(key, len)| key..key + u64::from(len))
        .collect()
}

/// `now` with the lines that were there in the order in which they stood, if that is another one.
/// A new line stays after the one that it was put after.
fn in_order(was: &[u64], now: &[u64]) -> Option<Vec<u64>> {
    let places: BTreeMap<u64, usize> = was.iter().enumerate().map(|(at, key)| (*key, at)).collect();
    let known = now.iter().filter_map(|key| places.get(key));
    if known.is_sorted() {
        return None;
    }
    let mut groups: Vec<(Option<usize>, Vec<u64>)> = vec![(None, Vec::new())];
    for key in now {
        match places.get(key) {
            Some(at) => groups.push((Some(*at), vec![*key])),
            None => groups.last_mut().expect("there is one").1.push(*key),
        }
    }
    groups.sort_by_key(|(at, _)| *at);
    Some(groups.into_iter().flat_map(|(_, keys)| keys).collect())
}

impl States<'_> {
    pub(super) fn name(&self, id: Id) -> String {
        let section = self.whole.doc.section(id);
        section.map_or_else(String::new, |section| section.name.clone())
    }

    /// Where something of a section stood before anything of theirs was refused.
    fn area(&self, section: &Section, area: Area) -> Area {
        let Some(whole) = self.whole.doc.section(section.id) else {
            return area;
        };
        let at = |rows: bool, line: u32| {
            let key = section
                .kept
                .of(rows)
                .keys(line, 1)
                .first()
                .map(|(key, _)| *key);
            let there = key.and_then(|key| whole.kept.of(rows).position(key));
            there.unwrap_or(line)
        };
        match area {
            Area::Rows { first, last } => Area::Rows {
                first: at(true, first),
                last: at(true, last),
            },
            Area::Columns { first, last } => Area::Columns {
                first: at(false, first),
                last: at(false, last),
            },
            Area::Cells(cells) => Area::Cells(Cells {
                row: at(true, cells.row),
                column: at(false, cells.column),
                last_row: at(true, cells.last_row),
                last_column: at(false, cells.last_column),
            }),
        }
    }

    pub(super) fn place(&self, section: &Section, area: Area) -> String {
        let area = self.area(section, area);
        format!("{}!{area}", quote(&self.name(section.id)))
    }

    fn fact_place(&self, section: &Section, fact: &Fact) -> String {
        let name = self.name(section.id);
        let column = match fact {
            Fact::Formula(column, _) | Fact::Question(column, _) => {
                section.columns().get(*column as usize - 1)
            }
            _ => None,
        };
        let whole = self.whole.doc.section(section.id);
        let column = column.zip(whole).and_then(|(column, whole)| {
            let mut there = whole.columns().iter();
            there.find(|there| there.key == column.key)
        });
        match column {
            Some(column) => format!("{name}[{}]", column.name),
            None => name,
        }
    }

    /// Leaves out the new names of theirs for what mine deleted, if that goes: what names it
    /// says what it said. `stays` is what does not go. Says whether there are any.
    pub(super) fn refuse_names(&self, stays: &Keeps, keeps: &mut Keeps) -> bool {
        let (base, mine, theirs) = (&self.base.doc, &self.mine.doc, &self.theirs.doc);
        let new = replaced(base, mine);
        let mut is_any = false;
        for section in base.sections() {
            let id = section.id;
            let Some(there) = theirs.section(id) else {
                continue;
            };
            let own = mine.section(id).filter(|_| !new.contains(&id));
            if own.is_none() && stays.sections.contains(&id) {
                continue;
            }
            if own.is_none() && there.name != section.name {
                is_any |= keeps.named.insert(id);
            }
            for column in section
                .columns()
                .iter()
                .filter(|_| section.table().is_some())
            {
                let key = column.key;
                let goes = own.is_none_or(|own| {
                    own.columns().iter().all(|own| own.key != key)
                        && !stays.has_line(id, false, u64::from(key))
                });
                let mut columns = there.columns().iter();
                if goes && columns.any(|there| there.key == key && there.name != column.name) {
                    is_any |= keeps.columns.insert((id, key));
                }
            }
        }
        is_any
    }
}

/// Something that has a name which only one thing can have.
#[derive(PartialEq)]
enum Named {
    Tab(String),
    Section(Id),
    Column(Id, u32),
}

impl Book {
    /// Asks about what came with theirs and about what they put in another order or gave another
    /// name. Gives their state without what is refused of that, and the sections that they put
    /// another one in the place of, with whether that is refused.
    pub(super) fn refuse_new(
        &mut self,
        states: &States,
        choose: &mut Choose<'_>,
    ) -> (Option<BookState>, HashMap<Id, bool>) {
        let mut replaced_ones = HashMap::new();
        let (base, mine) = (&states.base.doc, &states.mine.doc);
        self.go_to(states.theirs.clone());
        let theirs = Arc::clone(&states.theirs.doc);
        let mut is_less = false;
        let mut refuses = |clash: Clash, choose: &mut Choose<'_>| {
            let is_refused = choose(clash) == Side::Mine;
            is_less |= is_refused;
            is_refused
        };
        // Names go back at the end, when what they called so is gone.
        let mut names: Vec<(Named, String)> = Vec::new();
        let mut new_tabs: HashSet<&str> = HashSet::new();
        for tab in &theirs.tabs {
            let find = |doc: &Doc| {
                let there = doc.tabs.iter().find(|there| there.id == tab.id);
                there.map(|there| there.name.clone())
            };
            let at = |book: &Self| book.doc().tabs.iter().position(|there| there.id == tab.id);
            let clash = asked(&tab.id, "part", tab.name.clone());
            match (find(base), find(mine)) {
                (None, None) => {
                    new_tabs.insert(&tab.id);
                    let new = changed(clash, None, Some(tab.name.clone()));
                    if refuses(new, choose)
                        && let Some(at) = at(self)
                    {
                        _ = self.change("", |book| book.remove_tab(at));
                    }
                }
                (Some(was), Some(own)) if was == own && was != tab.name => {
                    let new = changed(clash, Some(was.clone()), Some(tab.name.clone()));
                    if refuses(new, choose) {
                        names.push((Named::Tab(tab.id.clone()), was));
                    }
                }
                _ => {}
            }
        }

        let other = replaced(base, &theirs);
        for section in theirs.sections() {
            let id = section.id;
            let part = tab_of(&theirs, id);
            let is_new = base.section(id).is_none();
            if new_tabs.contains(part.as_str()) || is_new && mine.section(id).is_some() {
                continue;
            }
            let clash = asked(&part, "section", section.name.clone());
            let now = self.now();
            if is_new {
                let new = changed(clash, None, Some(section.name.clone()));
                if refuses(new, choose) {
                    _ = self.change("", |book| book.delete_section(id));
                }
                continue;
            }
            let (Some(was), Some(own)) = (base.section(id), mine.section(id)) else {
                continue;
            };
            if other.contains(&id) {
                let [base, mine, theirs] = [states.base, states.mine, states.whole].map(|step| {
                    self.go_to(step.clone());
                    let (tab, block) = self.doc().place(id)?;
                    Some(self.block_text(tab, block).ok()?.trim_end().to_owned())
                });
                self.go_back_to(&now);
                let clash = Clash {
                    is_alone: base == mine,
                    base,
                    mine,
                    theirs,
                    ..clash
                };
                let is_refused = refuses(clash, choose);
                if is_refused {
                    _ = self.change("", |book| book.delete_section(id));
                }
                replaced_ones.insert(id, is_refused);
                continue;
            }
            if was.name == own.name && was.name != section.name {
                let new = changed(clash, Some(was.name.clone()), Some(section.name.clone()));
                if refuses(new, choose) {
                    names.push((Named::Section(id), was.name.clone()));
                }
            }
            for column in section.columns().iter().filter(|_| was.table().is_some()) {
                let find = |section: &Section| {
                    let mut columns = section.columns().iter();
                    let there = columns.find(|there| there.key == column.key);
                    there.map(|there| there.name.clone())
                };
                let (Some(before), Some(own)) = (find(was), find(own)) else {
                    continue;
                };
                if before != own || before == column.name {
                    continue;
                }
                let place = format!("{}[{}]", quote(&section.name), column.name);
                let clash = asked(&part, "column", place);
                let new = changed(clash, Some(before.clone()), Some(column.name.clone()));
                if refuses(new, choose) {
                    names.push((Named::Column(id, column.key), before));
                }
            }
            if section.report().is_some() {
                continue;
            }
            for rows in [true, false] {
                let (before, now) = (keys_of(was, rows), keys_of(section, rows));
                if before == now {
                    continue;
                }
                let known: HashSet<u64> = keys_of(was, rows).into_iter().collect();
                // One that is after the end of a grid has its key already.
                let is_known =
                    |key: &u64| known.contains(key) || was.kept.of(rows).position(*key).is_some();
                if let Some(order) = in_order(&before, &now) {
                    let clash = asked(&part, "order", section.name.clone());
                    if refuses(clash, choose) {
                        self.give_order(id, rows, &order);
                    }
                }
                let new = (1..=now.len() as u32).filter(|at| !is_known(&now[*at as usize - 1]));
                for run in stretches(new) {
                    let keys = &now[run.0 as usize - 1..run.1 as usize];
                    let texts = keys.iter().filter_map(|key| {
                        let at = self.doc().section(id)?.kept.of(rows).position(*key)?;
                        Some(self.line_text(id, rows, at))
                    });
                    let text = texts.collect::<Vec<_>>().join("\n");
                    let place = place_of_lines(section, rows, run);
                    let clash = asked(&part, line_kind(rows), place);
                    if refuses(changed(clash, None, Some(text)), choose) {
                        self.delete_lines(id, rows, keys);
                    }
                }
            }
        }
        for (thing, name) in names {
            self.give_name(&thing, &name);
        }
        (is_less.then(|| self.now()), replaced_ones)
    }

    /// Calls something so. Whatever else has that name gets another one.
    fn give_name(&mut self, thing: &Named, name: &str) {
        let same = |there: &str| there.to_lowercase() == name.to_lowercase();
        let doc = self.doc();
        let others: Vec<(Named, String)> = match thing {
            Named::Tab(_) => {
                let tabs = doc.tabs.iter();
                tabs.map(|tab| (Named::Tab(tab.id.clone()), tab.name.clone()))
                    .collect()
            }
            Named::Section(_) => {
                let sections = doc.sections();
                sections
                    .map(|section| (Named::Section(section.id), section.name.clone()))
                    .collect()
            }
            Named::Column(id, _) => {
                let columns = doc.section(*id).map_or(&[][..], Section::columns).iter();
                columns
                    .map(|column| (Named::Column(*id, column.key), column.name.clone()))
                    .collect()
            }
        };
        let holds = others
            .iter()
            .find(|(there, name)| there != thing && same(name));
        if let Some((there, _)) = holds {
            let is_taken = |name: &str| {
                let name = name.to_lowercase();
                others.iter().any(|(_, there)| there.to_lowercase() == name)
            };
            self.call(there, &free_name(name, is_taken));
        }
        self.call(thing, name);
    }

    fn call(&mut self, thing: &Named, name: &str) {
        _ = self.change("", |book| match thing {
            Named::Tab(id) => {
                let at = book.doc().tabs.iter().position(|tab| tab.id == *id);
                at.map_or(Ok(()), |at| book.rename_tab(at, name))
            }
            Named::Section(id) => book.rename_section(*id, name),
            Named::Column(id, key) => {
                let columns = book.doc().section(*id).map_or(&[][..], Section::columns);
                let at = columns.iter().position(|column| column.key == *key);
                at.map_or(Ok(()), |at| book.rename_column(*id, at as u32 + 1, name))
            }
        });
    }

    /// Writes each section that says what it said in `state` as it is written there. A grid that
    /// only has more or fewer empty rows and columns has as many as it had, unless something of
    /// theirs in it was `taken`, or that is not said.
    pub(super) fn write_as_in(
        &mut self,
        state: &BookState,
        taken: Option<&HashSet<Id>>,
    ) -> Result<()> {
        let texts = |book: &mut Self| -> Result<Vec<(Id, Arc<str>)>> {
            let doc = Arc::clone(&book.doc);
            let mut texts = Vec::new();
            for (at, tab) in doc.tabs.iter().enumerate() {
                for (block, there) in tab.blocks.iter().enumerate() {
                    if let Block::Section(section) = there {
                        texts.push((section.id, book.block_text(at, block)?));
                    }
                }
            }
            Ok(texts)
        };
        let ours = texts(self)?;
        let now = self.now();
        self.go_back_to(state);
        let mut there: BTreeMap<Id, (Arc<str>, Written)> = BTreeMap::new();
        let known: BTreeMap<Id, Arc<str>> = ours.into_iter().collect();
        for (id, text) in texts(self)? {
            if known.get(&id).is_some_and(|known| *known != text) {
                there.insert(id, (text, self.written(id)?));
            }
        }
        self.go_back_to(&now);
        for (id, (text, mut was)) in there {
            let mut is = self.written(id)?;
            // One that cannot be read here any more has our spelling.
            for (is, was) in formulas_in(&mut is).into_iter().zip(formulas_in(&mut was)) {
                if of_formula(is) == of_formula(was) {
                    is.clone_from(was);
                }
            }
            if let (Written::Grid(was), Written::Grid(is)) = (&was, &mut is)
                && taken.is_some_and(|taken| !taken.contains(&id))
            {
                let used = self.held_size(id, None);
                let size = (is.rows, is.columns);
                (is.rows, is.columns) = (was.rows, was.columns);
                let is_same = *is == *was && used.0 <= was.rows && used.1 <= was.columns;
                let (rows, columns) = match is_same {
                    true => (was.rows, was.columns),
                    false => (size.0.max(used.0), size.1.max(used.1)),
                };
                if size != (rows, columns) {
                    let now = self.now();
                    self.change("", |book| {
                        book.forget_outside(id)?;
                        let grid = book.grid_mut(id)?;
                        (grid.rows, grid.columns) = (rows, columns);
                        Ok(())
                    })?;
                    self.end_steps(&now.0);
                }
            }
            if is == was
                && let Some(section) = self.doc_mut().section_mut(id)
            {
                section.written = Some(text);
                section.earlier = None;
            }
        }
        Ok(())
    }

    fn give_order(&mut self, id: Id, rows: bool, order: &[u64]) {
        let Some(section) = self.doc().section(id) else {
            return;
        };
        let now = section.kept.of(rows).clone();
        let mut then = Lines::from_keys(order.iter().copied());
        let count = order.len() as u32;
        if now.count() > count {
            let below = now.keys(count + 1, now.count() - count);
            then.insert(count + 1, &below);
        }
        let steps = steps(&now, &then, rows);
        _ = self.change("", |book| {
            steps.iter().try_for_each(|op| book.apply_line_op(id, op))
        });
    }

    fn delete_lines(&mut self, id: Id, rows: bool, keys: &[u64]) {
        let Some(section) = self.doc().section(id) else {
            return;
        };
        let is_table = section.table().is_some();
        let lines = section.kept.of(rows);
        let mut at: Vec<u32> = keys.iter().filter_map(|key| lines.position(*key)).collect();
        at.sort_unstable();
        for (first, last) in stretches(at.into_iter()).into_iter().rev() {
            _ = self.change("", |book| {
                if !is_table {
                    // It can end before them once other empty lines went.
                    let (row, column) = if rows { (last, 1) } else { (1, last) };
                    book.grow(id, row, column)?;
                }
                match (rows, is_table) {
                    (true, _) => book.delete_rows(id, first, last - first + 1),
                    (false, true) => {
                        let mut columns = (first..=last).rev();
                        columns.try_for_each(|column| book.delete_column(id, column))
                    }
                    (false, false) => book.delete_columns(id, first, last - first + 1),
                }
            });
        }
    }

    /// Asks about what only they deleted. What stays is put in `keeps`. Says whether anything
    /// does. `is_mine` is what stays because I did something in it, which was asked already, as
    /// the `replaced` ones were.
    pub(super) fn refuse_deletions(
        &mut self,
        states: &States,
        is_mine: &Keeps,
        replaced: &HashMap<Id, bool>,
        keeps: &mut Keeps,
        choose: &mut Choose<'_>,
    ) -> bool {
        let (base, mine, theirs) = (states.base, states.mine, states.theirs);
        let mut is_kept = replaced.values().any(|stays| *stays);
        let mut refuses = |clash: Clash| {
            let is_refused = choose(clash) == Side::Mine;
            is_kept |= is_refused;
            is_refused
        };
        let mut known: HashSet<Id> = HashSet::new();
        for tab in &base.doc.tabs {
            let find = |step: &Step| step.doc.tabs.iter().any(|there| there.id == tab.id);
            if find(theirs) {
                continue;
            }
            known.extend(tab.sections().map(|section| section.id));
            if is_mine.tabs.contains(&tab.id) || !find(mine) {
                continue;
            }
            let clash = asked(&tab.id, "part", tab.name.clone());
            if refuses(changed(clash, Some(tab.name.clone()), None)) {
                keeps.tabs.insert(tab.id.clone());
                let gone = tab.sections().map(|section| section.id);
                let gone = gone.filter(|id| theirs.doc.section(*id).is_none());
                keeps.sections.extend(gone);
            }
        }
        for section in base.doc.sections() {
            let id = section.id;
            let Some(own) = mine.doc.section(id).filter(|_| !known.contains(&id)) else {
                continue;
            };
            let part = tab_of(&base.doc, id);
            let Some(there) = theirs.doc.section(id) else {
                if !is_mine.sections.contains(&id) {
                    let clash = asked(&part, "section", section.name.clone());
                    let stays = replaced.get(&id).copied();
                    if stays.unwrap_or_else(|| {
                        refuses(changed(clash, Some(section.name.clone()), None))
                    }) {
                        keeps.sections.insert(id);
                    }
                }
                continue;
            };
            if section.report().is_some() {
                continue;
            }
            for rows in [true, false] {
                let (was, now) = (section.kept.of(rows), there.kept.of(rows));
                if was == now {
                    continue;
                }
                let own = own.kept.of(rows);
                let key = |line: u32| was.keys(line, 1).first().map(|(key, _)| *key);
                let gone = (1..=lines_of(section, rows)).filter(|line| {
                    key(*line).is_some_and(|key| {
                        now.position(key).is_none()
                            && own.position(key).is_some()
                            && !is_mine.has_line(id, rows, key)
                    })
                });
                for run in stretches(gone) {
                    self.go_to(base.clone());
                    let texts = (run.0..=run.1).map(|line| self.line_text(id, rows, line));
                    let text = texts.collect::<Vec<_>>().join("\n");
                    let place = place_of_lines(section, rows, run);
                    let clash = asked(&part, line_kind(rows), place);
                    if refuses(changed(clash, Some(text), None)) {
                        let keys = was.keys(run.0, run.1 - run.0 + 1).into_iter();
                        keeps
                            .lines
                            .extend(keys.map(|(key, len)| (id, rows, key, len)));
                    }
                }
            }
        }
        is_kept
    }

    /// Asks about what only they say in the sections that were there, and takes out of `other` what
    /// is refused, but for the words of a report, which are asked with the other texts. `alone` is
    /// `other` without what both changed, and of what is put over `typed` it is asked later.
    pub(super) fn refuse_said(
        &mut self,
        states: &States,
        alone: &BookChange,
        typed: &[Typed],
        other: &mut BookChange,
        choose: &mut Choose<'_>,
    ) -> Result<()> {
        let docs = [states.base, states.mine, states.theirs].map(|step| {
            let mut doc = (*step.doc).clone();
            without_answers(&mut doc);
            doc
        });
        let [base, mine, theirs] = docs;
        let new = replaced(&base, &theirs);
        let to_base = Moved::new(theirs.clone(), base.clone());
        let to_mine = Moved::new(theirs.clone(), mine.clone());
        let still = Moved::new(theirs.clone(), theirs.clone());
        for one in &alone.sections {
            let Some(section) = theirs.named(&one.name) else {
                continue;
            };
            let id = section.id;
            if base.section(id).is_none() || mine.section(id).is_none() || new.contains(&id) {
                continue;
            }
            // Whether something of it is in the other two states.
            let is_there = |area: Area| {
                let both = [&to_base, &to_mine];
                let row = |row| both.iter().all(|moved| moved.row(id, row).is_some());
                let column = |column| both.iter().all(|moved| moved.column(id, column).is_some());
                match area {
                    Area::Rows { first, last } => (first..=last).any(row),
                    Area::Columns { first, last } => (first..=last).any(column),
                    Area::Cells(cells) => cells.iter().any(|at| row(at.0) && column(at.1)),
                }
            };
            let mut others = other.sections.iter_mut();
            let Some(there) = others.find(|there| there.name == one.name) else {
                continue;
            };
            let part = tab_of(&theirs, id);
            let was_calculated = |key: u32| {
                let sections = [base.section(id), mine.section(id)].into_iter().flatten();
                let mut columns = sections.flat_map(Section::columns);
                columns.any(|there| there.key == key && there.is_calculated())
            };
            let mut one = one.clone();
            let known = leave_for_later(typed, section, was_calculated, &mut one);
            leave(&mut one, &known, id, &still, (states.theirs, states.theirs));
            let one = &one;
            let mut lost = SectionChange::default();
            let moved = (&to_base, &is_there as &dyn Fn(Area) -> bool);
            self.refuse_cells(states, section, &part, one, moved, &mut lost, choose);
            self.refuse_looks(states, section, &part, one, moved, &mut lost, choose);
            for fact in facts_said(&one.facts) {
                let what = match fact {
                    Fact::Size(..) | Fact::Least(..) | Fact::Added(..) => continue,
                    Fact::Look(..) | Fact::ColumnLook(..) => continue,
                    Fact::Freeze(_)
                    | Fact::Plain(_)
                    | Fact::Paper(_)
                    | Fact::Unknown(_)
                    | Fact::Totals(_)
                    | Fact::Folded(_)
                    | Fact::TableLook(_)
                    | Fact::Buttons(_) => "look",
                    Fact::Formula(..) | Fact::Result(_) => "formula",
                    Fact::Question(..) | Fact::Sought(_) | Fact::Sql(_) | Fact::Asked(_) => {
                        "question"
                    }
                    Fact::Across(_) => "across",
                };
                if let Fact::Formula(column, _) | Fact::Question(column, _) = fact
                    && !is_there(Area::Columns {
                        first: *column,
                        last: *column,
                    })
                {
                    continue;
                }
                let was = self.fact_before(states.base, id, fact, &to_base);
                let mut text = fact_text(fact);
                if let Fact::Formula(column, _) | Fact::Question(column, _) = fact {
                    let there_is = &section.columns()[*column as usize - 1];
                    if !there_is.is_calculated() && was_calculated(there_is.key) {
                        let steps = (states.base, states.theirs);
                        text = self.text_with_typed(text, steps, there, there_is.key);
                    }
                }
                let clash = asked(&part, what, states.fact_place(section, fact));
                if choose(changed(clash, was, text)) == Side::Mine {
                    lost.facts.push(fact.clone());
                }
            }
            for (cells, is_joined) in &one.merges {
                if !is_there(Area::Cells(*cells)) {
                    continue;
                }
                let text = cells.to_string();
                let clash = asked(&part, "merge", states.place(section, Area::Cells(*cells)));
                let clash = match is_joined {
                    true => changed(clash, None, Some(text)),
                    false => changed(clash, Some(text), None),
                };
                if choose(clash) == Side::Mine {
                    lost.merges.push((*cells, *is_joined));
                }
            }
            for (area, choice) in &one.choices {
                let said = (choice != "none").then(|| choice.clone());
                let clash = asked(&part, "choice", states.place(section, *area));
                if choose(changed(clash, None, said)) == Side::Mine {
                    lost.choices.push((*area, choice.clone()));
                }
            }
            for (cells, link) in &one.links {
                if !is_there(Area::Cells(*cells)) {
                    continue;
                }
                self.go_to(states.base.clone());
                let row = to_base.row(id, cells.row);
                let at = row.zip(to_base.column(id, cells.column));
                let was = at.and_then(|(row, column)| self.own_link(id, row, column));
                let clash = asked(&part, "link", states.place(section, Area::Cells(*cells)));
                if choose(changed(clash, was, link.clone())) == Side::Mine {
                    lost.links.push((*cells, None));
                }
            }
            leave(there, &lost, id, &still, (states.theirs, states.theirs));
            self.refuse_entries(states, id, &part, one, there, choose);
            // How large it is follows from what is in it, unless they did nothing else.
            let size = |doc: &Doc| {
                let (rows, columns) = doc.section(id)?.size();
                Some(format!("{rows} × {columns}"))
            };
            let is_by_lines = has_lines(alone, &one.name);
            if !is_by_lines && is_only_size(there) && size(&base) != size(&theirs) {
                let is_refused = !is_only_size(one) || {
                    let clash = asked(&part, "size", states.name(id));
                    choose(changed(clash, size(&base), size(&theirs))) == Side::Mine
                };
                if is_refused {
                    let (rows, columns) = base.section(id).map_or((0, 0), Section::size);
                    there.facts = vec![Fact::Size(rows, columns)];
                }
            }
        }
        other.sections.retain(|section| !section.is_empty());
        Ok(())
    }

    fn refuse_cells(
        &mut self,
        states: &States,
        section: &Section,
        part: &str,
        alone: &SectionChange,
        (to_base, is_there): (&Moved, &dyn Fn(Area) -> bool),
        lost: &mut SectionChange,
        choose: &mut Choose<'_>,
    ) {
        let id = section.id;
        let mut blocks: Vec<Cells> = Vec::new();
        for (cells, _) in &alone.cells {
            match cells.count() <= EACH {
                true => blocks.extend(cells.iter().map(|(row, column)| Cells::cell(row, column))),
                false => blocks.push(*cells),
            }
        }
        blocks.retain(|cells| is_there(Area::Cells(*cells)));
        blocks.sort_by_key(|cells| (cells.row, cells.column));
        let mut texts: Vec<[Option<String>; 2]> = Vec::with_capacity(blocks.len());
        for (step, moved) in [(states.base, Some(to_base)), (states.theirs, None)] {
            self.go_to(step.clone());
            for (index, cells) in blocks.iter().enumerate() {
                let there = cells
                    .iter()
                    .filter(|at| is_there(Area::Cells(Cells::cell(at.0, at.1))));
                let there = there.filter_map(|(row, column)| {
                    let (row, column) = match moved {
                        Some(moved) => (moved.row(id, row)?, moved.column(id, column)?),
                        None => (row, column),
                    };
                    Some(self.text_to_edit(id, row, column))
                });
                let text = shown(there);
                match moved {
                    Some(_) => texts.push([text, None]),
                    None => texts[index][1] = text,
                }
            }
        }
        for (cells, [was, is]) in blocks.into_iter().zip(texts) {
            let clash = asked(part, "cell", states.place(section, Area::Cells(cells)));
            if choose(changed(clash, was, is)) == Side::Mine {
                // Its number format goes with what it says.
                lost.add(said_in(alone, cells));
            }
        }
    }

    fn refuse_looks(
        &mut self,
        states: &States,
        section: &Section,
        part: &str,
        alone: &SectionChange,
        (to_base, is_there): (&Moved, &dyn Fn(Area) -> bool),
        lost: &mut SectionChange,
        choose: &mut Choose<'_>,
    ) {
        // The same look in several places is one question.
        let mut groups: Vec<(&LookPatch, Vec<Area>)> = Vec::new();
        let looks = alone.looks.iter();
        let looks = looks
            .filter(|(cells, _)| !is_told_by_cells(alone, cells) && is_there(Area::Cells(*cells)));
        let looks = looks.map(|(cells, patch)| (Area::Cells(*cells), patch));
        let lines = alone.lines.iter().filter(|(area, _)| is_there(*area));
        for (area, patch) in looks.chain(lines.map(|(area, patch)| (*area, patch))) {
            match groups.iter_mut().find(|(there, _)| *there == patch) {
                Some((_, areas)) => areas.push(area),
                None => groups.push((patch, vec![area])),
            }
        }
        for (patch, areas) in groups {
            let look = self.look_before(states.base, section.id, &areas[0], to_base);
            let was = look.and_then(|look| {
                let said = Said::all(patch).into_iter();
                let texts: Vec<String> = said.filter_map(|said| said.text_in(&look)).collect();
                (!texts.is_empty()).then(|| texts.join(" "))
            });
            let places: Vec<String> = areas
                .iter()
                .map(|area| states.area(section, *area).to_string())
                .collect();
            let name = states.name(section.id);
            let place = format!("{}!{}", quote(&name), places.join(", "));
            let is = Some(patch_text(patch)).filter(|text| !text.is_empty());
            if choose(changed(asked(part, "look", place), was, is)) != Side::Mine {
                continue;
            }
            for area in areas {
                match area {
                    Area::Cells(cells) => lost.looks.push((cells, patch.clone())),
                    area => lost.lines.push((area, patch.clone())),
                }
            }
        }
        for fact in &alone.facts {
            let (patch, name) = match fact {
                Fact::Look(column, patch)
                    if is_there(Area::Columns {
                        first: *column,
                        last: *column,
                    }) =>
                {
                    let column = section.columns().get(*column as usize - 1);
                    (patch, column.map_or("", |column| column.name.as_str()))
                }
                Fact::ColumnLook(name, patch) => (patch, name.as_str()),
                _ => continue,
            };
            let place = format!("{}[{name}]", quote(&states.name(section.id)));
            let is = Some(patch_text(patch)).filter(|text| !text.is_empty());
            if choose(changed(asked(part, "look", place), None, is)) == Side::Mine {
                lost.facts.push(fact.clone());
            }
        }
    }

    /// Names, rules, checks and the like, which are called by their place in the state from
    /// before.
    fn refuse_entries(
        &mut self,
        states: &States,
        id: Id,
        part: &str,
        alone: &SectionChange,
        other: &mut SectionChange,
        choose: &mut Choose<'_>,
    ) {
        for (list, theirs) in &alone.lists {
            let mut others = other.lists.iter_mut();
            let Some((_, there)) = others.find(|(there, _)| there == list) else {
                continue;
            };
            let section = states.base.doc.section(id).expect("both have it");
            self.go_to(states.base.clone());
            let words = crate::words::Words::new(&states.base.doc);
            let base = self.entries(&words, section).remove(list);
            let base = base.unwrap_or_default();
            let was = |index: u32| base.get(index as usize).map(|(_, entry)| entry_text(entry));
            let clash = || asked(part, list.what(), states.name(id));
            for index in &theirs.gone {
                if choose(changed(clash(), was(*index), None)) == Side::Mine {
                    there.gone.retain(|there| there != index);
                }
            }
            for put in &theirs.put {
                let Some(entry) = &put.entry else {
                    continue;
                };
                let text = put.of.and_then(was);
                if choose(changed(clash(), text, Some(entry_text(entry)))) == Side::Mine {
                    there.refuse(base.len(), put.of, entry);
                }
            }
        }
        other.lists.retain(|(_, list)| !list.is_empty());
    }
}
