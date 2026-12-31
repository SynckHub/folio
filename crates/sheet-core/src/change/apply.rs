//! Does in a book what a change says.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use folio_format::edits;
use ironcalc_base::{
    COLUMN_WIDTH_FACTOR, ROW_HEIGHT_FACTOR,
    types::{ArrayKind, Cell, Col, Outline, Row, Styles, Worksheet},
};
use sheet_format::{
    self as format, Area, Attribute, Cells, Emphasis, Input, Look, MAX_COLUMNS, MAX_ROWS, Marked,
    Paper, Section as Written, without_covered,
};

use super::{
    Added, Bases, BookChange, Content, Entry, Fact, Items, LineOp, List, LookPatch, OfThread,
    SectionChange, TabChange, ThreadChange,
    lines::Counts,
    list::{ListChange, Put},
    skeleton::{Part, Sign, numbers, parts, skeleton, tidied},
};
use crate::{
    book::{Book, Result, of_cells},
    buttons::buttons_in,
    doc::{Anchor, Block, Doc, Grid, Id, Item, Kind, Rule, Section, Tab, Thread},
    edit::check_cell_name,
    formula::quote,
    rules::formula_at,
    words::{At, Words, area_of, fixed, unfixed},
};

/// What a change got here for what it makes, to give the same again.
#[derive(Default)]
pub(super) struct Given {
    pub counts: Option<Counts>,
}

impl Section {
    /// The keys of the entries of a list, in order.
    pub(super) fn list(&self, list: List) -> Items {
        match (&self.kind, list) {
            (Kind::Grid(grid), List::Names) => grid.names.iter().map(|(_, item)| *item).collect(),
            (Kind::Grid(grid), List::Rules) => grid.rules.iter().map(|rule| rule.of).collect(),
            (Kind::Grid(grid), List::Scales) => grid.scales.iter().map(|(item, _)| *item).collect(),
            (Kind::Grid(grid), List::Loops) => grid.loops.iter().map(|(item, _)| *item).collect(),
            (Kind::Grid(grid), List::Varies) => {
                grid.varies.iter().map(|(item, _, _)| *item).collect()
            }
            (Kind::Grid(grid), List::Unknown) => {
                grid.unknown.iter().map(|(item, _)| *item).collect()
            }
            (_, List::Things) => self.things().iter().map(|placed| placed.at).collect(),
            (Kind::Grid(grid), List::Checks) => grid.checks.clone(),
            (Kind::Table(table), List::Checks) => table.checks.clone(),
            (Kind::Table(_) | Kind::Report(_), List::ColumnRules) => {
                self.column_rules().iter().map(|rule| rule.when).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Puts the entries of a list in the order of these keys.
    fn order_list(&mut self, list: List, order: &Items) {
        let place = |item: Item| order.iter().position(|there| *there == item);
        match (&mut self.kind, list) {
            (Kind::Grid(grid), List::Rules) => grid.rules.sort_by_key(|rule| place(rule.of)),
            (Kind::Grid(grid), List::Scales) => grid.scales.sort_by_key(|(item, _)| place(*item)),
            (Kind::Grid(grid), List::Loops) => grid.loops.sort_by_key(|(item, _)| place(*item)),
            (Kind::Grid(grid), List::Varies) => {
                grid.varies.sort_by_key(|(item, _, _)| place(*item));
            }
            (Kind::Grid(grid), List::Unknown) => grid.unknown.sort_by_key(|(item, _)| place(*item)),
            (Kind::Grid(Grid { things, .. }) | Kind::Charts(things), List::Things) => {
                things.sort_by_key(|placed| place(placed.at));
            }
            (Kind::Grid(grid), List::Checks) => grid.checks.sort_by_key(|item| place(*item)),
            (Kind::Grid(grid), List::Names) => grid.names.sort_by_key(|(_, item)| place(*item)),
            (Kind::Table(table), List::Checks) => table.checks.sort_by_key(|item| place(*item)),
            _ => {
                if let Some(rules) = self.column_rules_mut() {
                    rules.sort_by_key(|rule| place(rule.when));
                }
            }
        }
    }
}

impl Book {
    /// The keys that places in the lists of each section are counted in: those that there are
    /// before anything goes elsewhere. Nothing for a new section.
    pub(super) fn bases(&self, change: &BookChange) -> Vec<Option<Bases>> {
        if change
            .sections
            .iter()
            .all(|section| section.lists.is_empty())
        {
            return Vec::new();
        }
        let words = Words::new(&self.doc);
        let sections = change.sections.iter().map(|of| {
            let is_new = change.added.iter().any(|added| added.name == of.name);
            if of.lists.is_empty() || is_new {
                return None;
            }
            let mut name = &of.name;
            for (old, new) in change.renamed.iter().rev() {
                if new == name {
                    name = old;
                }
            }
            Some(self.bases_of(&words, self.doc.named(name)?))
        });
        sections.collect()
    }

    pub(super) fn bases_of(&self, words: &Words, section: &Section) -> Bases {
        let entries = self.entries(words, section).into_iter();
        let keys = |all: Vec<(Item, Entry)>| all.into_iter().map(|(item, _)| item).collect();
        entries.map(|(list, all)| (list, keys(all))).collect()
    }

    // Tabs, sections and lines ----------------------------------------------------------------

    /// All that changes where something is. The book has the state that the change is against.
    pub(super) fn apply_structure(&mut self, change: &BookChange) -> Result<Given> {
        self.order_as_in_file()?;
        let before = Arc::clone(&self.doc);
        for name in &change.gone {
            let id = self.id_of(name)?;
            self.delete_section(id)?;
        }
        for (old, new) in &change.renamed {
            let id = self.id_of(old)?;
            self.rename_section(id, new)?;
        }
        for (name, ops) in &change.lines {
            let id = self.id_of(name)?;
            for op in ops {
                self.apply_line_op(id, op)?;
            }
        }
        for tab in change.tabs.iter().filter(|tab| !tab.gone) {
            self.apply_tab(tab);
        }
        let mut given = Given::default();
        if !change.texts.is_empty() || !change.added.is_empty() {
            let counters = self.doc.counters.clone();
            let last = counters.counts();
            if let Some(added) = change.added.first() {
                counters.go_back_to(*added.counts.get_or(|| last));
            }
            given.counts = Some(counters.counts());
            let done = self.apply_texts(change, &before);
            counters.go_on_from(last);
            done?;
        }
        for tab in change.tabs.iter().filter(|tab| tab.gone) {
            let Some(index) = self.doc.tabs.iter().position(|there| there.id == tab.id) else {
                continue;
            };
            let left: Vec<Id> = self.doc.tabs[index].sections().map(|s| s.id).collect();
            for id in left {
                self.delete_section(id)?;
            }
            self.doc_mut().tabs.remove(index);
        }
        Ok(given)
    }

    /// The order of the colours by value and of the choices only counts in the file where they have
    /// cells in common. They can come to have some, so all have the order of the file before.
    fn order_as_in_file(&mut self) -> Result<()> {
        let several =
            |grid: &Grid| grid.scales.len() > 1 || grid.choices.len() > 1 || grid.unknown.len() > 1;
        let grids = self.doc.sections();
        let grids = grids.filter(|section| section.grid().is_some_and(several));
        let ids: Vec<Id> = grids.map(|section| section.id).collect();
        for id in ids {
            self.order_scales(id)?;
            self.join_unknown(id)?;
            let grid = self.grid(id)?.clone();
            let areas = grid.choices.iter();
            let areas = areas.filter_map(|(item, _)| area_of(&self.item(*item)));
            let now: Vec<Area> = areas.collect();
            let painted = self.painted_choices(&grid);
            if !painted.iter().map(|(area, _)| *area).eq(now) {
                self.set_painted(id, &grid, &painted)?;
            }
        }
        Ok(())
    }

    fn order_scales(&mut self, id: Id) -> Result<()> {
        self.drop_covered_scales(id)?;
        let (apart, in_order) = self.seen_scales(self.grid(id)?);
        let order: Items = apart.iter().chain(&in_order).map(|scale| scale.0).collect();
        if self.section(id)?.list(List::Scales) != order {
            let section = self.doc_mut().section_mut(id).expect("it is there");
            section.order_list(List::Scales, &order);
        }
        Ok(())
    }

    /// The file has the words of the same cells together, so a change says them together too.
    fn join_unknown(&mut self, id: Id) -> Result<()> {
        let old = &self.grid(id)?.unknown;
        let seen = self.seen_unknown(self.grid(id)?).into_values();
        let new: Vec<(Item, Vec<String>)> = seen
            .map(|(item, mut look)| (item, look.take_unknown()))
            .collect();
        if *old == new {
            return Ok(());
        }
        let gone = old.iter().map(|(item, _)| *item);
        let gone = gone.filter(|item| !new.iter().any(|(there, _)| there == item));
        let gone: Items = gone.collect();
        self.grid_mut(id)?.unknown = new;
        gone.into_iter().for_each(|item| self.remove_item(item));
        Ok(())
    }

    fn id_of(&self, name: &str) -> Result<Id> {
        let section = self.doc.named(name);
        let section = section.ok_or_else(|| format!("there is no section `{name}`"))?;
        Ok(section.id)
    }

    pub(crate) fn apply_line_op(&mut self, id: Id, op: &LineOp) -> Result<()> {
        if self.section(id)?.grid().is_some() {
            self.forget_outside(id)?;
        }
        let is_table = self.section(id)?.table().is_some();
        let fits = |rows: bool, at: u32, count: u32| {
            let most = if rows { MAX_ROWS } else { MAX_COLUMNS };
            match at > 0 && count > 0 && at <= most && count <= most {
                true => Ok(()),
                false => Err(String::from("there are no such rows or columns")),
            }
        };
        match op {
            LineOp::Insert {
                rows,
                at,
                count,
                keys,
            } => {
                fits(*rows, *at, *count)?;
                keys.get_or(|| self.doc.counters.new_lines(*count));
                let keys = keys.clone();
                match (is_table, rows) {
                    (true, true) => self.put_in_records(id, *at, *count, keys),
                    (false, true) => self.put_in_rows(id, *at, *count, keys),
                    (false, false) => self.put_in_columns(id, *at, *count, keys),
                    (true, false) => Err("a column of a table needs a name".into()),
                }
            }
            LineOp::Delete { rows, at, count } => {
                fits(*rows, *at, *count)?;
                match rows {
                    true => self.delete_rows(id, *at, *count),
                    false => self.delete_columns(id, *at, *count),
                }
            }
            LineOp::Move {
                rows,
                first,
                count,
                to,
            } => {
                fits(*rows, *first, *count)?;
                fits(*rows, *to, *count)?;
                self.move_lines(id, *rows, (*first, *count), *to);
                Ok(())
            }
            LineOp::Order(order) => {
                let records = self.section(id)?.table().map_or(0, |table| table.records);
                let order: Vec<usize> = order.iter().map(|old| *old as usize).collect();
                let mut all = order.clone();
                all.sort_unstable();
                if !all.into_iter().eq(0..records as usize) {
                    return Err("these are not the records of the table".into());
                }
                let cells = Cells {
                    row: 2,
                    column: 1,
                    last_row: records + 1,
                    last_column: 1,
                };
                self.or_not_at_all(|book| {
                    let (cells, rows) = book.rows_to_move(id, cells)?;
                    book.put_in_order(id, cells, &rows, &order)?;
                    book.calculate_records(id, None);
                    Ok(())
                });
                Ok(())
            }
            LineOp::AddColumn { at, name, key } => {
                let key = *key.get_or(|| self.doc.key());
                self.put_in_column(id, *at, Some(name), Some(key))
            }
            LineOp::DeleteColumn { at } => self.delete_column(id, *at),
            LineOp::RenameColumn { at, name } => self.rename_column(id, *at, name),
        }
    }

    /// Does all of it or nothing, and says whether it did.
    fn or_not_at_all(&mut self, act: impl FnOnce(&mut Self) -> Result<()>) -> bool {
        let before = self.capture();
        let is_done = act(self).is_ok();
        if !is_done {
            self.go_to(before);
        }
        is_done
    }

    /// The state in the middle of a change.
    pub(super) fn capture(&mut self) -> crate::book::Step {
        let mut step = self.step("");
        step.snapshot = self.model.snapshot(Some(&self.now));
        step
    }

    /// `to` is where the first of them is afterwards. Cells that somebody joined over the end of
    /// the lines come apart, and lines that cannot move stay.
    fn move_lines(&mut self, id: Id, rows: bool, (first, count): (u32, u32), to: u32) {
        let before = if to < first { to } else { to + count };
        let act = |book: &mut Self| {
            let moved = match rows {
                true => book.move_rows(id, first, count, before),
                false => book.move_columns(id, first, count, before),
            };
            moved.map(|_| ())
        };
        if self.or_not_at_all(act) {
            return;
        }
        self.or_not_at_all(|book| {
            let (low, high) = (first.min(to), (first + count - 1).max(to + count - 1));
            let area = match rows {
                true => Area::Rows {
                    first: low,
                    last: high,
                },
                false => Area::Columns {
                    first: low,
                    last: high,
                },
            };
            if let Some(cells) = area.within(MAX_ROWS, MAX_COLUMNS) {
                book.unmerge(id, cells)?;
            }
            act(book)
        });
    }

    fn apply_tab(&mut self, tab: &TabChange) {
        let there = self.doc.tabs.iter().position(|there| there.id == tab.id);
        let key = *tab.key.get_or(|| self.doc.key());
        let doc = self.doc_mut();
        let mut index = there.unwrap_or_else(|| {
            doc.tabs.push(Tab {
                key,
                id: tab.id.clone(),
                file: String::new(),
                name: String::new(),
                newline: "\n",
                blocks: Vec::new(),
                threads: Vec::new(),
                lost_answers: Arc::default(),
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
        if let Some(crlf) = tab.crlf {
            doc.tabs[index].newline = if crlf { "\r\n" } else { "\n" };
        }
        if let Some(file) = &tab.file {
            doc.tabs[index].file.clone_from(file);
        }
    }

    /// What is around the sections, and where these are.
    fn apply_texts(&mut self, change: &BookChange, before: &Doc) -> Result<()> {
        let mut fill: Vec<(Id, Written)> = Vec::new();
        // The new sections, which wait for their place.
        let mut waiting: HashMap<Id, Block> = HashMap::new();
        let mut names: HashMap<String, Id> = HashMap::new();
        for section in self.doc.sections() {
            names.insert(section.name.to_lowercase(), section.id);
        }
        for Added { name, text, id, .. } in &change.added {
            let parsed = format::Tab::parse(text).parts.into_iter().next();
            let Some(format::Part::Section(section, text)) = parsed else {
                return Err(format!("`{name}` is no section"));
            };
            if section.name() != name || names.contains_key(&name.to_lowercase()) {
                return Err(format!("there cannot be a new section `{name}`"));
            }
            let id = *id.get_or(|| self.doc.counters.new_section());
            self.new_sheet(name, Some(id));
            names.insert(name.to_lowercase(), id);
            waiting.insert(id, new_block(id, &section, text));
            fill.push((id, *section));
        }
        // By their number: what a sign stands for.
        let mut there: Vec<Option<Id>> = Vec::new();
        let by_id = numbers(&[before]);
        there.resize(by_id.len(), None);
        for (id, number) in &by_id {
            let is_there = self.doc.section(*id).is_some();
            there[*number as usize] = is_there.then_some(*id);
        }
        let placed = change.placed.iter();
        let placed: Vec<Option<Id>> = placed
            .map(|name| names.get(&name.to_lowercase()).copied())
            .collect();

        let mut texts: Vec<(usize, String)> = Vec::new();
        for (tab, edits) in &change.texts {
            let index = self.doc.tabs.iter().position(|there| there.id == *tab);
            let index = index.ok_or("there is no such sheet")?;
            let old = before.tabs.iter().find(|there| there.id == *tab);
            let old = old.map_or(String::new(), |tab| skeleton(tab, &by_id));
            if !edits::fits(&old, edits) || texts.iter().any(|(there, _)| *there == index) {
                return Err("the text is another one".into());
            }
            texts.push((index, tidied(&edits::apply(&old, edits))));
        }
        // One that the change puts somewhere is not where it was.
        let moved: HashSet<Id> = {
            let all = texts.iter().flat_map(|(_, text)| parts(text));
            let all = all.filter_map(|part| match part {
                Part::Sign(Sign::Placed(index)) => *placed.get(index as usize)?,
                _ => None,
            });
            all.collect()
        };
        let edited: Vec<usize> = texts.iter().map(|(index, _)| *index).collect();
        let mut homes: Vec<(Id, usize)> = Vec::new();
        let doc = self.doc_mut();
        for (index, tab) in doc.tabs.iter_mut().enumerate() {
            let is_edited = edited.contains(&index);
            let mut at = 0;
            while at < tab.blocks.len() {
                match &tab.blocks[at] {
                    Block::Section(section) if is_edited || moved.contains(&section.id) => {
                        homes.push((section.id, index));
                        let id = section.id;
                        waiting.insert(id, tab.blocks.remove(at));
                        if !is_edited {
                            tab.close_gap(at);
                            tab.join_spaces(at);
                        }
                    }
                    _ => at += 1,
                }
            }
        }
        for (index, text) in texts {
            let old = before
                .tabs
                .iter()
                .find(|tab| tab.id == self.doc.tabs[index].id);
            let kept = old.map(gaps).unwrap_or_default();
            let mut blocks = Vec::new();
            for part in parts(&text) {
                let id = match part {
                    Part::Text(text) => {
                        match kept.get(text) {
                            Some(kept) => blocks.extend(kept.iter().cloned()),
                            None => self.read_text(text, &mut names, &mut fill, &mut blocks),
                        }
                        continue;
                    }
                    Part::Sign(Sign::There(number)) => {
                        let id = there.get(number as usize).copied().flatten();
                        id.filter(|id| !moved.contains(id))
                    }
                    Part::Sign(Sign::Placed(index)) => {
                        placed.get(index as usize).copied().flatten()
                    }
                };
                blocks.extend(id.and_then(|id| waiting.remove(&id)));
            }
            self.doc_mut().tabs[index].blocks = blocks;
        }
        // One that nobody put anywhere goes to the end of its sheet.
        homes.retain(|(id, _)| waiting.contains_key(id));
        for added in &change.added {
            let id = names.get(&added.name.to_lowercase());
            let id = id.filter(|id| waiting.contains_key(id));
            homes.extend(id.map(|id| (*id, edited.first().copied().unwrap_or(0))));
        }
        for (id, index) in homes {
            let tab = self.doc_mut().tabs.get_mut(index);
            let tab = tab.ok_or("there is no sheet for the section")?;
            tab.blocks.extend(waiting.remove(&id));
        }
        // What is said of their cells goes along.
        let doc = self.doc_mut();
        let mut follow: Vec<(usize, Thread)> = Vec::new();
        for index in 0..doc.tabs.len() {
            for thread in std::mem::take(&mut doc.tabs[index].threads) {
                let home = match thread.anchor {
                    Anchor::Cells(id, _) => doc.place(id).map(|(tab, _)| tab),
                    _ => None,
                };
                follow.push((home.unwrap_or(index), thread));
            }
        }
        for (index, thread) in follow {
            doc.tabs[index].threads.push(thread);
        }
        self.fill_new(fill);
        Ok(())
    }

    /// Text that was not there so before. Somebody can have written a section in it.
    fn read_text(
        &mut self,
        text: &str,
        names: &mut HashMap<String, Id>,
        fill: &mut Vec<(Id, Written)>,
        blocks: &mut Vec<Block>,
    ) {
        for part in format::Tab::parse(text).parts {
            blocks.push(match part {
                format::Part::Space(text) => Block::Space(text.into()),
                format::Part::Broken(text, problem) => Block::Broken(text.into(), problem),
                format::Part::Section(section, text) => {
                    let name = section.name().to_lowercase();
                    if names.contains_key(&name) {
                        let message = format!(
                            "there is another section called `{}`; give this one its own name",
                            section.name()
                        );
                        let problem = format::Problem { line: 1, message };
                        blocks.push(Block::Broken(text.into(), problem));
                        continue;
                    }
                    let id = self.new_sheet(section.name(), None);
                    names.insert(name, id);
                    let block = new_block(id, &section, text);
                    fill.push((id, *section));
                    block
                }
            });
        }
    }

    // Within sections ---------------------------------------------------------------------------

    /// What sections say of themselves. `before` is the state that the change is against.
    pub(super) fn apply_facts(&mut self, sections: &[SectionChange]) -> Result<()> {
        for change in sections {
            let Some(id) = self.doc.named(&change.name).map(|section| section.id) else {
                continue;
            };
            for fact in &change.facts {
                self.apply_fact(id, fact)?;
            }
            if !change.text.is_empty()
                && let Some(words) = self.section(id)?.words()
            {
                if !edits::fits(words, &change.text) {
                    return Err("the text is another one".into());
                }
                let text = edits::apply(words, &change.text);
                self.write_words(id, text)?;
            }
        }
        Ok(())
    }

    fn apply_fact(&mut self, id: Id, fact: &Fact) -> Result<()> {
        let section = self.section(id)?;
        let (is_grid, is_table) = (section.grid().is_some(), section.table().is_some());
        let is_report = !is_grid && !is_table;
        match fact {
            Fact::Unknown(words) => {
                let section = self.doc_mut().section_mut(id).expect("it is there");
                section.unknown.clone_from(words);
            }
            // It gets smaller when nothing is there any more.
            Fact::Size(rows, columns) if is_grid => {
                self.grow_clean(id, (*rows).max(1), (*columns).max(1))?;
            }
            Fact::Least(rows, columns) if is_grid => self.grid_mut(id)?.least = (*rows, *columns),
            Fact::Added(rows, columns) if is_grid => {
                let grid = self.grid_mut(id)?;
                (grid.added.0.count, grid.added.0.last) = *rows;
                (grid.added.1.count, grid.added.1.last) = *columns;
            }
            Fact::Freeze(cell) if is_grid => {
                let is_there = |(row, column): (u32, u32)| {
                    (1..=MAX_ROWS).contains(&row) && (1..=MAX_COLUMNS).contains(&column)
                };
                if !cell.is_none_or(is_there) {
                    return Err("there is no such cell".into());
                }
                self.set_freeze(id, *cell)?
            }
            Fact::Paper(paper) if is_grid => {
                let paper = Paper::parse(paper)?;
                self.set_paper(id, paper)?
            }
            Fact::Plain(plain) if is_grid => self.set_plain(id, *plain)?,
            Fact::TableLook(look) if is_table => {
                self.set_table_look(id, format::Table::read_look(look)?)?;
            }
            Fact::Look(column, patch) if is_table => {
                if let Ok(there) = self.column_at(id, *column) {
                    let mut look = there.look.clone();
                    patch.apply(&mut look);
                    self.replace_column_look(id, *column, look)?;
                }
            }
            Fact::Formula(column, formula) if is_table => {
                if self.column_at(id, *column).is_ok() {
                    self.set_column_formula(id, *column, formula.as_deref())?;
                }
            }
            Fact::Question(column, question) if is_table => {
                if self.column_at(id, *column).is_ok() {
                    if question.is_some() {
                        self.set_column_formula(id, *column, None)?;
                    }
                    let there = self.column_at(id, *column)?;
                    let (key, is_new) = (there.key, there.question.is_none());
                    if is_new && question.is_some() {
                        // Those that waited here are not known to the others.
                        self.answers_mut(id)?.retain(|(_, of), _| *of != key);
                    }
                    let question = question.clone();
                    self.change_column(id, *column, |column| column.question = question)?;
                }
            }
            Fact::Sought(question) if is_table => {
                let table = self.table_mut(id)?;
                let is_new = table.question.is_none();
                table.question.clone_from(question);
                if is_new && let Some(section) = self.doc_mut().section_mut(id) {
                    // What waited here is not known to the others.
                    section.found = None;
                }
            }
            // A report has a question or a formula, and the later one takes the place of the other.
            Fact::Sql(sql) if is_report => {
                let report = self.report_mut(id)?;
                report.sql.clone_from(sql);
                if !sql.is_empty()
                    && let Some(item) = report.formula.take()
                {
                    self.remove_item(item);
                }
            }
            Fact::Across(across) if is_report => self.report_mut(id)?.across.clone_from(across),
            Fact::Buttons(lines) if matches!(self.section(id)?.kind, Kind::Buttons(_)) => {
                self.set_buttons(id, buttons_in(lines)?)?;
            }
            Fact::Totals(totals) if is_report => self.report_mut(id)?.totals = *totals,
            Fact::Folded(paths) if is_report => self.report_mut(id)?.folded.clone_from(paths),
            Fact::Result(formula) if is_report => {
                let old = self.report_mut(id)?.formula.take();
                let item = match formula {
                    Some(formula) => {
                        let words = Words::new(&self.doc);
                        let formula = self.internal(&words, formula, At::Item(id));
                        let item = old.unwrap_or_else(|| self.add_item("0", false));
                        self.set_item(item, &formula, false);
                        Some(item)
                    }
                    None => {
                        old.into_iter().for_each(|item| self.remove_item(item));
                        None
                    }
                };
                let report = self.report_mut(id)?;
                report.formula = item;
                if item.is_some() {
                    report.sql.clear();
                }
            }
            Fact::ColumnLook(name, patch) if is_report => {
                let report = self.report_mut(id)?;
                let mut look = report.written_look(name);
                patch.apply(&mut look);
                let lower = name.to_lowercase();
                report.looks.retain(|(of, _)| of.to_lowercase() != lower);
                if !look.is_empty() {
                    report.looks.push((name.clone(), look));
                }
                report.give_looks();
            }
            Fact::Asked(question) => {
                if let Ok(report) = self.report_mut(id)
                    && let Some(note) = &mut report.note
                {
                    note.question.clone_from(question);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Names of cells. All formulas can use them, so they come before the rest.
    pub(super) fn apply_names(
        &mut self,
        change: &BookChange,
        bases: &[Option<Bases>],
    ) -> Result<()> {
        let mut all: Vec<(Id, &ListChange, Items)> = Vec::new();
        for (index, of) in change.sections.iter().enumerate() {
            let Some(section) = self.doc.named(&of.name) else {
                continue;
            };
            let names = of.lists.iter().filter(|(list, _)| *list == List::Names);
            all.extend(names.map(|(_, names)| {
                let base = bases.get(index).and_then(Option::as_ref);
                let base = base.map(|base| base.get(&List::Names).cloned().unwrap_or_default());
                let base = base.unwrap_or_else(|| section.list(List::Names));
                (section.id, names, base)
            }));
        }
        if all.is_empty() {
            return Ok(());
        }
        // One that comes again under its name is the same one, and what uses it stays with it.
        let mut same: HashMap<(Id, String), Item> = HashMap::new();
        for (id, change, base) in &all {
            let new = change.put.iter().filter(|put| put.of.is_none());
            let new = new.filter_map(|put| put.entry.as_ref()?.name.as_deref());
            let new: HashSet<String> = new.map(str::to_lowercase).collect();
            for index in &change.gone {
                let Some(item) = base.get(*index as usize) else {
                    continue;
                };
                let mut names = self.grid(*id).into_iter().flat_map(|grid| &grid.names);
                let name = names.find(|(_, there)| there == item);
                let name = name.map(|(name, _)| name.to_lowercase());
                match name.filter(|name| new.contains(name)) {
                    Some(name) => _ = same.insert((*id, name), *item),
                    None => self.drop_entry(*id, List::Names, *item)?,
                }
            }
        }
        // Formulas follow a name that is another one now, before any says something new.
        let mut new = Vec::new();
        for (id, change, base) in &all {
            for put in &change.put {
                let called = put.entry.as_ref().and_then(|entry| entry.name.as_deref());
                let item = put.of.and_then(|index| base.get(index as usize));
                if let (Some(called), Some(item)) = (called, item)
                    && check_cell_name(called).is_ok()
                    && let Ok(grid) = self.grid_mut(*id)
                    && let Some(there) = grid.names.iter_mut().find(|(_, there)| there == item)
                    && there.0 != called
                {
                    there.0 = called.into();
                    new.push(called.to_lowercase());
                }
            }
        }
        if !new.is_empty() {
            self.define_names();
            let again = self.formulas_with(&[], &new);
            self.type_again(again);
        }
        for (id, change, base) in &all {
            for put in &change.put {
                let old = put.of.map(|index| base.get(index as usize).copied());
                let is_there = |item: &Item| {
                    self.section(*id)
                        .is_ok_and(|s| s.list(List::Names).contains(item))
                };
                let old = match old {
                    Some(old) => match old.filter(is_there) {
                        Some(item) => Some(item),
                        None => continue,
                    },
                    None => {
                        let name = put.entry.as_ref().and_then(|entry| entry.name.as_deref());
                        name.and_then(|name| same.remove(&(*id, name.to_lowercase())))
                    }
                };
                if let Some(entry) = &put.entry {
                    self.put_new(*id, List::Names, old, put, entry)?;
                }
            }
        }
        Ok(())
    }

    /// An entry as a change has it, which remembers the number of a new one.
    fn put_new(
        &mut self,
        id: Id,
        list: List,
        old: Option<Item>,
        put: &Put,
        entry: &Entry,
    ) -> Result<Option<Item>> {
        let key = put.key.get().copied().filter(|_| put.of.is_none());
        let item = self.put_entry(id, list, old, key, entry)?;
        if let Some(item) = item.filter(|_| put.of.is_none()) {
            put.key.get_or(|| item);
        }
        Ok(item)
    }

    /// Rules, checks and all else of which a section has several.
    pub(super) fn apply_lists(
        &mut self,
        change: &BookChange,
        bases: &[Option<Bases>],
    ) -> Result<()> {
        // First all that go, since an entry can go from one section to another one.
        let mut all: Vec<(Id, List, &ListChange, Items)> = Vec::new();
        let mut checks: HashMap<Id, u32> = HashMap::new();
        for (index, of) in change.sections.iter().enumerate() {
            let Some(id) = self.doc.named(&of.name).map(|section| section.id) else {
                continue;
            };
            let base = bases.get(index).and_then(Option::as_ref);
            self.apply_choices(id, &of.choices)?;
            checks.insert(id, self.section(id)?.list(List::Checks).len() as u32);
            for (list, of) in of.lists.iter().filter(|(list, _)| *list != List::Names) {
                if *list == List::Scales {
                    self.order_scales(id)?;
                }
                if *list == List::Unknown {
                    self.join_unknown(id)?;
                }
                let base = base.map(|base| base.get(list).cloned().unwrap_or_default());
                let base = match base {
                    Some(base) => base,
                    None => {
                        let words = Words::new(&self.doc);
                        let mut bases = self.bases_of(&words, self.section(id)?);
                        bases.remove(list).unwrap_or_default()
                    }
                };
                for index in &of.gone {
                    if let Some(item) = base.get(*index as usize) {
                        self.drop_entry(id, *list, *item)?;
                    }
                }
                all.push((id, *list, of, base));
            }
        }
        for (id, list, of, base) in all {
            let list = &list;
            {
                let mut keys = Vec::new();
                for put in &of.put {
                    let there = self.section(id)?.list(*list);
                    let old = match put.of {
                        Some(index) => {
                            let item = base.get(index as usize).copied();
                            match item.filter(|item| there.contains(item)) {
                                Some(item) => Some(item),
                                None => {
                                    keys.push(None);
                                    continue;
                                }
                            }
                        }
                        None => None,
                    };
                    keys.push(match &put.entry {
                        Some(entry) => self.put_new(id, *list, old, put, entry)?,
                        None => old,
                    });
                }
                let there = self.section(id)?.list(*list);
                let order = of.order(&base, there, &keys);
                let section = self.doc_mut().section_mut(id).expect("it is there");
                section.order_list(*list, &order);
                if *list == List::Checks && section.table().is_some() {
                    self.redo_checks(id, checks[&id]);
                }
            }
        }
        let mut lists = change.sections.iter().flat_map(|of| &of.lists);
        if lists.any(|(list, _)| *list == List::Varies) {
            self.drop_lost_varies();
        }
        Ok(())
    }

    /// The file does not have those under others, so nobody else knows of them.
    fn drop_covered_scales(&mut self, id: Id) -> Result<()> {
        let grid = self.grid(id)?;
        let (apart, in_order) = self.seen_scales(grid);
        let seen: HashSet<Item> = apart.iter().chain(&in_order).map(|scale| scale.0).collect();
        let items = grid.scales.iter().map(|(item, _)| *item);
        let covered: Vec<Item> = items.filter(|item| !seen.contains(item)).collect();
        for item in covered {
            self.drop_entry(id, List::Scales, item)?;
        }
        Ok(())
    }

    /// What can be chosen where, as in the file: a later one covers those before.
    pub(super) fn painted_choices<'a>(&self, grid: &'a Grid) -> Vec<(Area, &'a str)> {
        let choices = grid.choices.iter();
        let choices: Vec<(Area, &str)> = choices
            .filter_map(|(item, choice)| Some((area_of(&self.item(*item))?, &**choice)))
            .collect();
        without_covered(&choices)
    }

    fn apply_choices(&mut self, id: Id, new: &[(Area, String)]) -> Result<()> {
        if new.is_empty() || self.section(id)?.grid().is_none() {
            return Ok(());
        }
        let mut choices = new.iter().map(|(_, choice)| choice);
        let wrong = choices.find(|choice| !Attribute::Choice.takes(choice));
        if let Some(choice) = wrong {
            return Err(format!("`{choice}` is no choice"));
        }
        let old = self.grid(id)?.clone();
        let mut all = self.painted_choices(&old);
        all.extend(new.iter().map(|(area, choice)| (*area, &**choice)));
        self.set_painted(id, &old, &without_covered(&all))
    }

    fn set_painted(&mut self, id: Id, old: &Grid, new: &[(Area, &str)]) -> Result<()> {
        let name = self.section(id)?.name.clone();
        let mut choices = Vec::new();
        for (area, choice) in new {
            choices.push((self.area_item(&name, *area), (*choice).to_owned()));
        }
        self.grid_mut(id)?.choices = choices;
        for (item, _) in &old.choices {
            self.remove_item(*item);
        }
        Ok(())
    }

    /// The checks of a table are in columns after its own.
    fn redo_checks(&mut self, id: Id, were: u32) {
        let Some(section) = self.doc.section(id) else {
            return;
        };
        let (rows, width) = section.size();
        let data = &mut self.worksheet_mut(id).sheet_data;
        for row in 2..=rows {
            for index in 0..were {
                data.remove_cell(row as i32, (width + 1 + index) as i32);
            }
        }
        self.calculate_records(id, None);
    }

    fn drop_entry(&mut self, id: Id, list: List, item: Item) -> Result<()> {
        if !self.section(id)?.list(list).contains(&item) {
            return Ok(());
        }
        match list {
            List::Names => {
                let mut names = self.grid(id)?.names.iter();
                let name = names.find(|(_, there)| *there == item);
                let name = name.map(|(name, _)| name.clone()).unwrap_or_default();
                self.set_name(id, &name, "")?;
            }
            List::Things => self.delete_things(id, &[item])?,
            _ => {
                let mut items = vec![item];
                let section = self.doc_mut().section_mut(id).expect("it is there");
                match &mut section.kind {
                    Kind::Grid(grid) => match list {
                        List::Rules => grid.rules.retain(|rule| {
                            if rule.of == item {
                                items.push(rule.when);
                            }
                            rule.of != item
                        }),
                        List::Scales => grid.scales.retain(|(there, _)| *there != item),
                        List::Loops => grid.loops.retain(|(there, _)| *there != item),
                        List::Unknown => grid.unknown.retain(|(there, _)| *there != item),
                        List::Checks => grid.checks.retain(|there| *there != item),
                        _ => grid.varies.retain(|(there, across, down)| {
                            if *there == item {
                                items.extend(across.iter().chain(down.iter()));
                            }
                            *there != item
                        }),
                    },
                    Kind::Table(table) if list == List::Checks => {
                        table.checks.retain(|there| *there != item);
                    }
                    _ => {
                        if let Some(rules) = section.column_rules_mut() {
                            rules.retain(|rule| rule.when != item);
                        }
                    }
                }
                items.into_iter().for_each(|item| self.remove_item(item));
            }
        }
        Ok(())
    }

    /// Gives an entry what it says. A new one gets this key, if it had it before.
    fn put_entry(
        &mut self,
        id: Id,
        list: List,
        old: Option<Item>,
        key: Option<Item>,
        entry: &Entry,
    ) -> Result<Option<Item>> {
        let section = self.section(id)?;
        let name = section.name.clone();
        let (is_grid, is_table) = (section.grid().is_some(), section.table().is_some());
        let is_charts = section.is_charts();
        let fits = match list {
            List::ColumnRules => !is_grid,
            List::Checks => is_grid || is_table,
            List::Things => is_grid || is_charts,
            _ => is_grid,
        };
        let first = entry.formulas.first().map_or("", String::as_str).trim();
        let words = Words::new(&self.doc);
        if !fits {
            return Ok(None);
        }
        let keep = |book: &mut Self, formula: &str, live: bool| match old.or(key) {
            Some(item) => {
                book.set_item(item, formula, live);
                item
            }
            None => book.add_item(formula, live),
        };
        let place = |of: Area| {
            let cells = match of {
                Area::Columns { first, last } => {
                    let (first, last) = (format::column_name(first), format::column_name(last));
                    format!("{first}:{last}")
                }
                of => of.to_string(),
            };
            fixed(&format!("{}!{cells}", quote(&name)))
        };
        if list == List::Names {
            let called = entry.name.as_deref().unwrap_or_default();
            let lower = called.to_lowercase();
            let mut names = self.grid(id)?.names.iter();
            let is_taken = names.any(|(n, item)| n.to_lowercase() == lower && Some(*item) != old);
            if check_cell_name(called).is_err() || is_taken || first.is_empty() {
                return Ok(old);
            }
            let formula = fixed(&self.internal(&words, first, At::Item(id)));
            let item = keep(self, &formula, false);
            let names = &mut self.grid_mut(id)?.names;
            match names.iter_mut().find(|(_, there)| *there == item) {
                Some(there) => there.0 = called.into(),
                None => names.push((called.into(), item)),
            }
            self.define_names();
            let again = self.formulas_with(&[], &[lower]);
            self.type_again(again);
            self.drop_lost_varies();
            return Ok(Some(item));
        }
        if list == List::Checks {
            let formula = self.internal(&words, first, At::Item(id));
            let item = keep(self, &formula, is_grid);
            let section = self.doc_mut().section_mut(id).expect("it is there");
            let checks = match &mut section.kind {
                Kind::Grid(grid) => &mut grid.checks,
                Kind::Table(table) => &mut table.checks,
                Kind::Text(_) | Kind::Report(_) | Kind::Charts(_) | Kind::Buttons(_) => {
                    return Ok(None);
                }
            };
            if !checks.contains(&item) {
                checks.push(item);
            }
            return Ok(Some(item));
        }
        if list == List::ColumnRules {
            let formula = self.internal(&words, first, At::Item(id));
            let when = keep(self, &formula, false);
            let rule = Rule {
                of: entry.name.clone(),
                look: entry.look.look(),
                when,
            };
            let section = self.doc_mut().section_mut(id).expect("it is there");
            let rules = section.column_rules_mut().expect("it is no grid");
            match rules.iter_mut().find(|there| there.when == when) {
                Some(there) => *there = rule,
                None => rules.push(rule),
            }
            return Ok(Some(when));
        }
        if list == List::Things {
            let lines: Vec<&str> = entry.words.iter().flat_map(|text| text.lines()).collect();
            let Some((thing, _)) = slide_format::read_thing(&lines, 0) else {
                return Ok(old);
            };
            let Some(placed) = self.place_thing(id, thing, old.or(key)) else {
                return Ok(old);
            };
            let item = placed.at;
            let things = self.section(id)?.things();
            let there = things.iter().position(|there| there.at == item);
            match there {
                Some(index) => {
                    let earlier = things[index].items().collect::<Vec<_>>();
                    for old in earlier.into_iter().filter(|old| *old != item) {
                        self.remove_item(old);
                    }
                    self.things_mut(id)?[index] = placed;
                }
                None => self.things_mut(id)?.push(placed),
            }
            return Ok(Some(item));
        }
        let Some(of) = entry.of else {
            return Ok(old);
        };
        let item = keep(self, &place(of), false);
        match list {
            List::Rules => {
                let when = self.rule_item(id, first);
                let look = entry.look.look();
                let rules = &mut self.grid_mut(id)?.rules;
                let rule = Rule {
                    of: item,
                    look,
                    when,
                };
                match rules.iter_mut().find(|there| there.of == item) {
                    Some(there) => {
                        let old = std::mem::replace(there, rule).when;
                        self.remove_item(old);
                    }
                    None => rules.push(rule),
                }
            }
            List::Varies => {
                let mut input = |index: usize| {
                    let text = entry.formulas.get(index).filter(|text| !text.is_empty())?;
                    Some(self.input_item(text, id))
                };
                let new = (item, input(0), input(1));
                let varies = &mut self.grid_mut(id)?.varies;
                match varies.iter_mut().find(|(there, _, _)| *there == item) {
                    Some(there) => {
                        let (_, across, down) = std::mem::replace(there, new);
                        for old in across.into_iter().chain(down) {
                            self.remove_item(old);
                        }
                    }
                    None => varies.push(new),
                }
            }
            List::Loops => {
                let start = entry.words.first().and_then(|start| start.parse().ok());
                put_in(&mut self.grid_mut(id)?.loops, item, start);
            }
            List::Scales => {
                let scale = entry.words.first().cloned().unwrap_or_default();
                if !Attribute::Scale.takes(&scale) {
                    return Err(format!("`{scale}` are no colours by value"));
                }
                put_in(&mut self.grid_mut(id)?.scales, item, scale);
            }
            _ => put_in(&mut self.grid_mut(id)?.unknown, item, entry.words.clone()),
        }
        Ok(Some(item))
    }

    // Lines and cells -----------------------------------------------------------------------------

    /// Cells that are joined, and the looks of whole rows and columns.
    pub(super) fn apply_lines(&mut self, sections: &[SectionChange]) -> Result<()> {
        for change in sections {
            let Some(section) = self.doc.named(&change.name) else {
                continue;
            };
            let id = section.id;
            if section.grid().is_none() {
                continue;
            }
            for (cells, is_joined) in &change.merges {
                if !is_joined {
                    let merges = &mut self.worksheet_mut(id).merged_cells;
                    merges.retain(|merge| {
                        (merge.row, merge.column) != (cells.row as i32, cells.column as i32)
                            || merge.last_row() as u32 != cells.last_row
                            || merge.last_column() as u32 != cells.last_column
                    });
                }
            }
            for (cells, _) in change.merges.iter().filter(|(_, is_joined)| *is_joined) {
                self.join_cells(id, *cells)?;
            }
            if change.lines.is_empty() {
                continue;
            }
            self.drop_same_looks(id);
            for (area, patch) in &change.lines {
                match *area {
                    Area::Rows { first, last } => {
                        for row in first..=last {
                            self.patch_line(id, true, row, patch);
                        }
                    }
                    Area::Columns { first, last } => {
                        for column in first..=last {
                            self.patch_line(id, false, column, patch);
                        }
                    }
                    Area::Cells(_) => {}
                }
            }
        }
        Ok(())
    }

    /// Only the first cell of those that are joined holds something.
    fn join_cells(&mut self, id: Id, cells: Cells) -> Result<()> {
        if cells.is_single() {
            return Ok(());
        }
        self.unmerge(id, cells)?;
        self.grow(id, cells.last_row, cells.last_column)?;
        let sheet = self.sheet(id);
        let mut first = !self.holds_something(id, cells.row, cells.column);
        for (row, column, cell) in self.cells_in(id, cells) {
            let is_first = (row, column) == (cells.row, cells.column);
            if is_first || matches!(cell, Cell::EmptyCell { .. }) {
                continue;
            }
            self.make_room(id, row, column);
            let s = cell.get_style();
            self.put(sheet, row, column, Cell::EmptyCell { s });
            if first && !cell.has_formula() && !matches!(cell, Cell::SpillCell { .. }) {
                first = false;
                let mut cell = cell;
                let at = (cells.row as i32, cells.column as i32);
                cell.set_style(self.worksheet(id).get_style(at.0, at.1));
                self.put(sheet, cells.row, cells.column, cell);
            }
        }
        self.worksheet_mut(id)
            .merged_cells
            .push(ironcalc_base::types::MergedCell {
                row: cells.row as i32,
                column: cells.column as i32,
                width: (cells.last_column - cells.column + 1) as i32,
                height: (cells.last_row - cells.row + 1) as i32,
            });
        Ok(())
    }

    fn holds_something(&self, id: Id, row: u32, column: u32) -> bool {
        let cell = self.worksheet(id).cell(row as i32, column as i32);
        cell.is_some_and(|cell| !matches!(*cell, Cell::EmptyCell { .. }))
    }

    /// An empty cell that looks as its row or its column is as if it was not there.
    fn drop_same_looks(&mut self, id: Id) {
        let sheet = self.worksheet(id);
        let size = self.doc.section(id).map_or((0, 0), Section::size);
        let lines = OfLines::new(sheet, size);
        let same = sheet.sheet_data.cells().filter(|(row, column, cell)| {
            matches!(**cell, Cell::EmptyCell { s } if s == lines.style(*row, *column))
        });
        let same: Vec<(i32, i32)> = same.map(|(row, column, _)| (row, column)).collect();
        let data = &mut self.worksheet_mut(id).sheet_data;
        for (row, column) in same {
            data.remove_cell(row, column);
        }
    }

    /// The whole look of a row or a column. Its cells that look as it does go along.
    fn patch_line(&mut self, id: Id, is_row: bool, line: u32, patch: &LookPatch) {
        let sheet = self.sheet(id) as usize;
        let (rows, columns) = self.section(id).map_or((0, 0), Section::size);
        let number = line as i32;
        let worksheet = &self.model.workbook.worksheets[sheet];
        let styles = &self.model.workbook.styles;
        let old = match is_row {
            true => {
                let index = worksheet.rows.binary_search_by_key(&number, |row| row.r);
                index.map_or_else(
                    |_| Look::default(),
                    |index| self.row_look(styles, &worksheet.rows[index]),
                )
            }
            false => {
                let mut cols = worksheet.cols.iter();
                let col = cols.find(|col| (col.min..=col.max).contains(&number));
                col.map_or_else(Look::default, |col| self.column_look(styles, col))
            }
        };
        let mut new = old.clone();
        patch.apply(&mut new);
        let (old_cells, new_cells) = (of_cells(&old), of_cells(&new));
        if old_cells != new_cells {
            // Where a row crosses a column, the cells have both.
            let worksheet = &self.model.workbook.worksheets[sheet];
            let crossing: Vec<(i32, i32)> = match is_row {
                true => {
                    let styled = worksheet.cols.iter();
                    let styled = styled.filter(|col| col.style.unwrap_or(0) != 0);
                    let styled = styled.flat_map(|col| col.min..=col.max.min(columns as i32));
                    styled.map(|column| (number, column)).collect()
                }
                false => {
                    let styled = worksheet.rows.iter();
                    let styled = styled.filter(|row| row.custom_format && row.r <= rows as i32);
                    styled.map(|row| (row.r, number)).collect()
                }
            };
            for (row, column) in crossing {
                self.make_cell(sheet, row, column);
            }
        }
        self.put_line_look(sheet, is_row, number, &new);
        if old_cells == new_cells {
            return;
        }
        let of_line = LookPatch::between(&old_cells, &new_cells);
        let cells = match is_row {
            true => Cells {
                row: line,
                column: 1,
                last_row: line,
                last_column: MAX_COLUMNS,
            },
            false => Cells {
                row: 1,
                column: line,
                last_row: MAX_ROWS,
                last_column: line,
            },
        };
        let mut known: HashMap<i32, i32> = HashMap::new();
        for (row, column, cell) in self.cells_in(id, cells) {
            let style = cell.get_style();
            let new = *known.entry(style).or_insert_with(|| {
                let look = self.look_at(style);
                let goes_along = of_line.only(|a| look.get(a) == old_cells.get(a));
                let mut new = look.clone();
                goes_along.apply(&mut new);
                self.style_index(&new)
            });
            if new != style {
                let data = &mut self.model.workbook.worksheets[sheet].sheet_data;
                if let Some(cell) = data.cell_mut(row as i32, column as i32) {
                    cell.set_style(new);
                }
            }
        }
    }

    pub(super) fn row_look(&self, styles: &Styles, row: &Row) -> Look {
        let mut look = match row.custom_format {
            true => self.look_in(styles, row.s),
            false => Look::default(),
        };
        if row.custom_height {
            let height = (row.height * ROW_HEIGHT_FACTOR).round();
            look.set(Attribute::Height, &height.to_string());
        }
        crate::book::outline(&mut look, row.outline, row.hidden);
        look
    }

    pub(super) fn column_look(&self, styles: &Styles, col: &Col) -> Look {
        let mut look = col
            .style
            .map_or_else(Look::default, |s| self.look_in(styles, s));
        if col.custom_width {
            let width = (col.width * COLUMN_WIDTH_FACTOR).round();
            look.set(Attribute::Width, &width.to_string());
        }
        crate::book::outline(&mut look, col.outline, col.hidden);
        look
    }

    fn put_line_look(&mut self, sheet: usize, is_row: bool, number: i32, look: &Look) {
        let style = self.style_index(&of_cells(look));
        let folded = look.has(Attribute::Folded);
        let hidden = folded || look.has(Attribute::Hidden);
        let level = look.number(Attribute::Level).unwrap_or(0.0) as u8;
        let outline = Outline { level, folded };
        if is_row {
            let height = look.number(Attribute::Height);
            self.set_row(sheet, number, |row| {
                row.custom_height = height.is_some();
                let height = height.map_or(ironcalc_base::DEFAULT_ROW_HEIGHT, f64::from);
                row.height = height / ROW_HEIGHT_FACTOR;
                (row.s, row.custom_format) = (style, style != 0);
                (row.hidden, row.outline) = (hidden, outline);
            });
        } else {
            let width = look.number(Attribute::Width);
            self.set_col(sheet, number, |col| {
                col.custom_width = width.is_some();
                let width = width.map_or(ironcalc_base::DEFAULT_COLUMN_WIDTH, f64::from);
                col.width = width / COLUMN_WIDTH_FACTOR;
                col.style = (style != 0).then_some(style);
                (col.hidden, col.outline) = (hidden, outline);
            });
        }
    }

    /// What cells hold, their looks and their links, and at last how large the grids are.
    pub(super) fn apply_cells(&mut self, sections: &[SectionChange]) -> Result<()> {
        let words = Words::new(&self.doc);
        for change in sections {
            let Some(id) = self.doc.named(&change.name).map(|section| section.id) else {
                continue;
            };
            if self.section(id)?.columns().is_empty() && self.section(id)?.grid().is_none() {
                continue;
            }
            for (cells, contents) in &change.cells {
                self.put_contents(&words, id, *cells, contents)?;
            }
            for (cells, patch) in &change.looks {
                self.patch_cells(id, *cells, patch)?;
            }
            if self.section(id)?.grid().is_some() {
                for (cells, link) in &change.links {
                    for (row, column) in cells.iter() {
                        self.put_link(id, row, column, link.as_deref());
                    }
                }
            }
            if change.search.is_some() || !change.found.is_empty() {
                let found = self.found_mut(id)?;
                for (row, is_there) in &change.found {
                    found.rows.retain(|there| !there.is_same(row));
                    if *is_there {
                        found.rows.push(row.clone());
                    }
                }
                if let Some(search) = &change.search {
                    found.search.clone_from(search);
                }
                found.sort();
            }
            for (cells, answer) in &change.answers {
                let Ok(key) = self.column_at(id, cells.column).map(|column| column.key) else {
                    continue;
                };
                let answers = self.answers_mut(id)?;
                match answer {
                    Some(answer) => _ = answers.insert((cells.row, key), answer.clone()),
                    None => _ = answers.remove(&(cells.row, key)),
                }
            }
        }
        for change in sections {
            let Some(section) = self.doc.named(&change.name) else {
                continue;
            };
            let (id, is_grid) = (section.id, section.grid().is_some());
            if let Some(source) = &change.source {
                let whole = crate::notes::WHOLE;
                let answers = self.answers_mut(id)?;
                match source {
                    Some(answer) => _ = answers.insert(whole, answer.clone()),
                    None => _ = answers.remove(&whole),
                }
            }
            if is_grid {
                let size = change.facts.iter().rev().find_map(|fact| match fact {
                    Fact::Size(rows, columns) => Some((*rows, *columns)),
                    _ => None,
                });
                self.fit(id, size)?;
            }
        }
        Ok(())
    }

    /// A grid has all that is in it, and gets as small as somebody left it.
    fn fit(&mut self, id: Id, size: Option<(u32, u32)>) -> Result<()> {
        // Others can have taken away where something goes.
        let placed = self.placed_size(id);
        self.grow_clean(id, placed.0, placed.1)?;
        let grid = self.grid(id)?;
        let now = (grid.rows, grid.columns);
        let Some(size) = size.filter(|size| size.0 < now.0 || size.1 < now.1) else {
            return Ok(());
        };
        self.forget_outside(id)?;
        let used = self.held_size(id, None);
        let new = (used.0.max(size.0).min(now.0), used.1.max(size.1).min(now.1));
        if new == now {
            return Ok(());
        }
        let data = &mut self.worksheet_mut(id).sheet_data;
        let cells = data.cells();
        let gone = cells.filter(|(row, column, _)| *row as u32 > new.0 || *column as u32 > new.1);
        let gone: Vec<(i32, i32)> = gone.map(|(row, column, _)| (row, column)).collect();
        for (row, column) in gone {
            data.remove_cell(row, column);
        }
        let grid = self.grid_mut(id)?;
        (grid.rows, grid.columns) = new;
        Ok(())
    }

    /// Makes a grid larger.
    fn grow_clean(&mut self, id: Id, rows: u32, columns: u32) -> Result<()> {
        let grid = self.grid(id)?;
        if rows > grid.rows || columns > grid.columns {
            self.forget_outside(id)?;
        }
        self.grow(id, rows, columns)
    }

    /// What waits outside of a grid, as the width of a column, is not in the files and so not
    /// known to the others.
    pub(super) fn forget_outside(&mut self, id: Id) -> Result<()> {
        let grid = self.grid(id)?;
        let now = (grid.rows as i32, grid.columns as i32);
        let is_inside = |row: i32, column: i32| row <= now.0 && column <= now.1;
        let sheet = self.worksheet(id);
        let cells = sheet.sheet_data.cells();
        let cells = cells.map(|(row, column, _)| (row, column));
        let outside: Vec<_> = cells.filter(|at| !is_inside(at.0, at.1)).collect();
        let is_clean = outside.is_empty()
            && sheet.rows.iter().all(|row| row.r <= now.0)
            && sheet.cols.iter().all(|col| col.max <= now.1)
            && sheet.links.keys().all(|at| is_inside(at.0, at.1));
        if is_clean {
            return Ok(());
        }
        let sheet = self.worksheet_mut(id);
        for (row, column) in outside {
            sheet.sheet_data.remove_cell(row, column);
        }
        sheet.rows.retain(|row| row.r <= now.0);
        sheet.cols.retain(|col| col.min <= now.1);
        let cols = sheet.cols.iter_mut();
        cols.for_each(|col| col.max = col.max.min(now.1));
        sheet.links.retain(|at, _| is_inside(at.0, at.1));
        Ok(())
    }

    fn put_contents(
        &mut self,
        words: &Words,
        id: Id,
        cells: Cells,
        contents: &[Content],
    ) -> Result<()> {
        let section = self.section(id)?;
        let is_grid = section.grid().is_some();
        let shown = self.shown_only(section);
        let (rows, _) = section.size();
        let typed: Vec<bool> = {
            let columns = section.columns().iter();
            columns.map(|column| !column.is_calculated()).collect()
        };
        // Whether something can be typed there: others can have made results of it.
        let is_free = |row: u32, column: u32| match is_grid {
            true => !shown.iter().any(|cells| cells.contains(row, column)),
            false => {
                let column = typed.get(column as usize - 1);
                row > 1 && row <= rows && column == Some(&true)
            }
        };
        if contents.len() != 1 && contents.len() as u64 != cells.count() {
            return Err("there is not one value for each cell".into());
        }
        if is_grid
            && contents
                .iter()
                .any(|content| !matches!(content, Content::Empty(())))
        {
            self.grow_clean(id, cells.last_row, cells.last_column)?;
        }
        if let [Content::Empty(())] = contents {
            for (row, column, _) in self.cells_in(id, cells) {
                if is_free(row, column) {
                    self.put_content(words, id, (row, column), &Content::Empty(()))?;
                }
            }
            return Ok(());
        }
        // One formula for many cells is read once.
        if let ([Content::Formula { f }], false) = (contents, cells.is_single()) {
            let sheet = self.sheet(id);
            let mut first = None;
            for (row, column) in cells.iter().filter(|(row, column)| is_free(*row, *column)) {
                let Some((row, column)) = self.make_room(id, row, column) else {
                    continue;
                };
                let at = (row as i32, column as i32);
                let Some(from) = first else {
                    let text = formula_at(f, cells, Cells::cell(row, column));
                    self.put_content(words, id, (row, column), &Content::Formula { f: text })?;
                    // One that cannot be read is only words, which do not follow the cell.
                    if self.filled_formula(id, row, column).is_some() {
                        first = Some(at);
                    }
                    continue;
                };
                let style = self.style_for(id, row, column, true);
                self.model.copy_formula(sheet, from, at, style)?;
            }
            return Ok(());
        }
        for (index, (row, column)) in cells.iter().enumerate() {
            if is_free(row, column) {
                let content = contents.get(index).unwrap_or(&contents[0]);
                self.put_content(words, id, (row, column), content)?;
            }
        }
        Ok(())
    }

    /// The style that a cell has, or gets with something in it. An empty one of a table looks as
    /// its column does.
    fn style_for(&mut self, id: Id, row: u32, column: u32, is_filled: bool) -> i32 {
        let style = self.worksheet(id).get_style(row as i32, column as i32);
        let table = self.doc.section(id).and_then(Section::table);
        let Some(look) = table.and_then(|table| table.columns.get(column as usize - 1)) else {
            return style;
        };
        let look = look.look.clone();
        let own = self.column_style(&look);
        match is_filled {
            true => {
                let marks = match self.holds_something(id, row, column) {
                    true => self.look_at(style).marks(),
                    false => Emphasis::default(),
                };
                self.style_with_marks(own, marks)
            }
            false => own,
        }
    }

    /// Takes away the formula that fills a cell from another one. Gives where something for the
    /// cell goes, which is the first one of those that are joined, if that is free.
    fn make_room(&mut self, id: Id, row: u32, column: u32) -> Option<(u32, u32)> {
        let worksheet = self.worksheet(id);
        let (mut row, mut column) = (row, column);
        let mut merges = worksheet.merged_cells.iter();
        let merge = merges.find(|merge| merge.intersects(row as i32, column as i32, 1, 1));
        if let Some(merge) = merge
            && (merge.row, merge.column) != (row as i32, column as i32)
        {
            (row, column) = (merge.row as u32, merge.column as u32);
            if self.holds_something(id, row, column) {
                return None;
            }
        }
        let at = (row as i32, column as i32);
        let Some(cell) = self.worksheet(id).cell(at.0, at.1) else {
            return Some((row, column));
        };
        let cell = cell.into_owned();
        let is_fixed = |cell: &Cell| {
            matches!(
                cell,
                Cell::ArrayFormula {
                    kind: ArrayKind::Cse,
                    ..
                }
            )
        };
        if is_fixed(&cell) || matches!(cell, Cell::SpillCell { .. }) {
            let cells = self.worksheet(id).sheet_data.cells();
            let mut arrays = cells.filter_map(|(row, column, cell)| match *cell {
                Cell::ArrayFormula {
                    r: (width, height),
                    kind: ArrayKind::Cse,
                    ..
                } => Some(Cells {
                    row: row as u32,
                    column: column as u32,
                    last_row: (row + height.max(1) - 1) as u32,
                    last_column: (column + width.max(1) - 1) as u32,
                }),
                _ => None,
            });
            let array = arrays.find(|cells| cells.contains(row, column));
            drop(arrays);
            if let Some(array) = array {
                let sheet = self.sheet(id) as usize;
                for (row, column) in array.iter() {
                    let data = &mut self.model.workbook.worksheets[sheet].sheet_data;
                    let s = data
                        .cell(row as i32, column as i32)
                        .map(|cell| cell.get_style());
                    if let Some(s) = s {
                        data.set_cell(row as i32, column as i32, Cell::EmptyCell { s });
                    }
                }
            }
        }
        Some((row, column))
    }

    fn put_content(
        &mut self,
        words: &Words,
        id: Id,
        (row, column): (u32, u32),
        content: &Content,
    ) -> Result<()> {
        let sheet = self.sheet(id);
        let there = match self.is_there(id, row, column) || self.has_merges(id) {
            true => self.make_room(id, row, column),
            false => Some((row, column)),
        };
        let is_empty = matches!(content, Content::Empty(()));
        let Some((row, column)) = there.filter(|there| !is_empty || *there == (row, column)) else {
            return Ok(());
        };
        let at = (row as i32, column as i32);
        let style = self.style_for(id, row, column, !is_empty);
        let input = match content {
            Content::Empty(()) => Input::Empty,
            Content::Boolean(value) => Input::Boolean(*value),
            Content::Number(number) => Input::Number(*number, None),
            Content::Text(text) => Input::Text(text.clone()),
            Content::Error { error } => Input::Error(error.clone()),
            Content::Marked { marked, runs } => {
                let fits = |(start, end, _): &&(usize, usize, u8)| {
                    start <= end && marked.is_char_boundary(*start) && marked.is_char_boundary(*end)
                };
                let runs = runs.iter().filter(fits);
                let runs = runs.map(|(a, b, marks)| (*a..*b, Emphasis::from_bits(*marks)));
                match Marked::new(marked.clone(), &runs.collect::<Vec<_>>()) {
                    Some(marked) => Input::Marked(marked),
                    None => Input::Text(marked.clone()),
                }
            }
            Content::Formula { f } => {
                let formula = self.internal(words, f, At::Cell(id));
                self.model.put_formula(sheet, at.0, at.1, &formula, style)?;
                return Ok(());
            }
            Content::Array { array, size } => {
                let area = Cells {
                    row,
                    column,
                    last_row: (row + size.0.clamp(1, MAX_ROWS) - 1).min(MAX_ROWS),
                    last_column: (column + size.1.clamp(1, MAX_COLUMNS) - 1).min(MAX_COLUMNS),
                };
                if self.section(id)?.grid().is_none() {
                    return Ok(());
                }
                self.grow_clean(id, area.last_row, area.last_column)?;
                for (row, column) in area.iter() {
                    self.put_content(words, id, (row, column), &Content::Empty(()))?;
                }
                let formula = self.internal(words, array, At::Cell(id));
                let (width, height) = (
                    (area.last_column - column + 1) as i32,
                    (area.last_row - row + 1) as i32,
                );
                // One that finds no room stays out.
                _ = self
                    .model
                    .put_array_formula(sheet, at.0, at.1, &formula, style, width, height);
                return Ok(());
            }
        };
        // Somebody else can have made it a column of text meanwhile, as the file will have it.
        let input = match (&input, self.column_at(id, column)) {
            (Input::Number(..) | Input::Boolean(_) | Input::Error(_), Ok(there)) => {
                match there.typed().kind() {
                    format::Kind::Text => Input::Text(input.write()),
                    _ => input,
                }
            }
            _ => input,
        };
        match self.cell_of(&input, style) {
            Some(cell) => self.put(sheet, row, column, cell),
            None => {
                self.put(sheet, row, column, Cell::EmptyCell { s: style });
                let worksheet = &mut self.model.workbook.worksheets[sheet as usize];
                if worksheet.get_row_column_style(at.0, at.1) == style {
                    worksheet.sheet_data.remove_cell(at.0, at.1);
                }
            }
        }
        Ok(())
    }

    fn is_there(&self, id: Id, row: u32, column: u32) -> bool {
        self.worksheet(id).cell(row as i32, column as i32).is_some()
    }

    fn has_merges(&self, id: Id) -> bool {
        !self.worksheet(id).merged_cells.is_empty()
    }

    fn patch_cells(&mut self, id: Id, cells: Cells, patch: &LookPatch) -> Result<()> {
        let sheet = self.sheet(id) as usize;
        let section = self.section(id)?;
        let (is_grid, (rows, columns)) = (section.grid().is_some(), section.size());
        let mut known: HashMap<i32, i32> = HashMap::new();
        for (row, column) in cells.iter() {
            let at = (row as i32, column as i32);
            let worksheet = &self.model.workbook.worksheets[sheet];
            let there = worksheet.sheet_data.cell(at.0, at.1);
            let is_there = there.is_some();
            // Only the values of a table have a look of their own.
            if !is_grid && (!is_there || row < 2 || row > rows || column > columns) {
                continue;
            }
            let style = worksheet.get_style(at.0, at.1);
            let new = *known.entry(style).or_insert_with(|| {
                let mut look = self.look_at(style);
                patch.apply(&mut look);
                self.style_index(&look)
            });
            let data = &mut self.model.workbook.worksheets[sheet].sheet_data;
            match data.cell_mut(at.0, at.1) {
                Some(cell) => cell.set_style(new),
                None if new != style => {
                    data.set_cell(at.0, at.1, Cell::EmptyCell { s: new });
                }
                None => {}
            }
        }
        Ok(())
    }

    // Comments ----------------------------------------------------------------------------------------

    pub(super) fn apply_threads(&mut self, threads: &[ThreadChange]) {
        for ThreadChange { id, what } in threads {
            let mut all = self.doc.tabs.iter().enumerate();
            let there = all.find_map(|(tab, it)| {
                let index = it.threads.iter().position(|thread| thread.id == *id)?;
                Some((tab, index))
            });
            if let OfThread::New(tab, thread) = what {
                let mut tabs = self.doc.tabs.iter();
                let tab = tabs.position(|there| there.id == *tab);
                if let (Some(tab), None) = (tab, there) {
                    let anchor = self.anchor(&thread.anchor);
                    let home = match &anchor {
                        Anchor::Cells(id, _) => self.doc.place(*id).map(|(tab, _)| tab),
                        _ => None,
                    };
                    self.doc_mut().tabs[home.unwrap_or(tab)]
                        .threads
                        .push(Thread {
                            id: id.clone(),
                            anchor,
                            resolved: thread.resolved,
                            comments: thread.comments.clone(),
                        });
                }
                continue;
            }
            let Some((tab, index)) = there else { continue };
            let anchor = match what {
                OfThread::About(anchor) => Some(self.anchor(anchor)),
                _ => None,
            };
            let threads = &mut self.doc_mut().tabs[tab].threads;
            let thread = &mut threads[index];
            match what {
                OfThread::Resolved(resolved) => thread.resolved = *resolved,
                OfThread::About(_) => thread.anchor = anchor.expect("it was just made"),
                OfThread::Comment(new) => {
                    match thread.comments.iter_mut().find(|there| there.id == new.id) {
                        Some(there) => *there = new.clone(),
                        None => thread.comments.push(new.clone()),
                    }
                }
                OfThread::CommentGone(id) => thread.comments.retain(|there| there.id != *id),
                OfThread::Gone | OfThread::New(..) => _ = threads.remove(index),
            }
            if threads
                .get(index)
                .is_some_and(|thread| thread.comments.is_empty())
            {
                threads.remove(index);
            }
        }
    }

    fn anchor(&mut self, anchor: &format::Anchor) -> Anchor {
        match anchor {
            format::Anchor::Text { text } => Anchor::Text(text.clone()),
            format::Anchor::Cells { section, cells } => {
                let found = self.doc.named(section);
                match found.map(|found| (found.id, found.name.clone())) {
                    Some((id, name)) => {
                        Anchor::Cells(id, self.area_item(&name, Area::Cells(*cells)))
                    }
                    None => Anchor::Lost(section.clone(), *cells),
                }
            }
        }
    }

    // What there is ------------------------------------------------------------------------------------

    /// The entries of the lists of a section, each with its key.
    pub(super) fn entries(
        &self,
        words: &Words,
        section: &Section,
    ) -> BTreeMap<List, Vec<(Item, Entry)>> {
        let id = section.id;
        let mut all: BTreeMap<List, Vec<(Item, Entry)>> = BTreeMap::new();
        let text = |item: Item| words.external(&self.item(item), At::Item(id));
        let mut add = |list: List, item: Item, entry: Entry| {
            all.entry(list).or_default().push((item, entry));
        };
        for rule in section.column_rules() {
            let entry = Entry {
                name: rule.of.clone(),
                formulas: vec![text(rule.when)],
                look: LookPatch::whole(&rule.look),
                ..Default::default()
            };
            add(List::ColumnRules, rule.when, entry);
        }
        if let Some(table) = section.table() {
            for item in &table.checks {
                let formulas = vec![text(*item)];
                let entry = Entry {
                    formulas,
                    ..Default::default()
                };
                add(List::Checks, *item, entry);
            }
        }
        let said = |words: Vec<String>| Entry {
            words,
            ..Default::default()
        };
        let things = self.written_things(words, section);
        for (there, thing) in section.things().iter().zip(things) {
            let text = slide_format::write_thing(&thing).join("\n");
            add(List::Things, there.at, said(vec![text]));
        }
        let Some(grid) = section.grid() else {
            return all;
        };
        for (name, item) in &grid.names {
            let entry = Entry {
                name: Some(name.clone()),
                formulas: vec![unfixed(&text(*item))],
                ..Default::default()
            };
            add(List::Names, *item, entry);
        }
        for item in &grid.checks {
            let formulas = vec![text(*item)];
            let entry = Entry {
                formulas,
                ..Default::default()
            };
            add(List::Checks, *item, entry);
        }
        // One whose cells are gone says nothing.
        let mut placed = |list: List, item: Item, entry: Entry| {
            if let Some(of) = area_of(&self.item(item)) {
                let of = Some(of);
                add(list, item, Entry { of, ..entry });
            }
        };
        for rule in &grid.rules {
            let entry = Entry {
                formulas: vec![text(rule.when)],
                look: LookPatch::whole(&rule.look),
                ..Default::default()
            };
            placed(List::Rules, rule.of, entry);
        }
        let (apart, in_order) = self.seen_scales(grid);
        for (item, _, scale) in apart.into_iter().chain(in_order) {
            placed(List::Scales, item, said(vec![scale.to_owned()]));
        }
        for (item, start) in &grid.loops {
            let start = start.iter().map(f64::to_string).collect();
            placed(List::Loops, *item, said(start));
        }
        for (item, mut look) in self.seen_unknown(grid).into_values() {
            placed(List::Unknown, item, said(look.take_unknown()));
        }
        for (item, across, down) in &grid.varies {
            let input = |item: &Option<Item>| {
                let item = item.filter(|item| self.input_cell(*item).is_some());
                item.map_or(String::new(), |item| unfixed(&text(item)))
            };
            let formulas = vec![input(across), input(down)];
            // One whose cells are both gone is not in the file, so nobody else knows of it.
            if formulas.iter().all(String::is_empty) {
                continue;
            }
            let entry = Entry {
                formulas,
                ..Default::default()
            };
            placed(List::Varies, *item, entry);
        }
        all
    }
}

/// The styles of whole rows and columns, to find them fast.
pub(super) struct OfLines {
    rows: HashMap<i32, i32>,
    cols: Vec<(i32, i32, i32)>,
}

impl OfLines {
    /// Without those outside of a section with this size.
    pub fn new(sheet: &Worksheet, size: (u32, u32)) -> Self {
        let rows = sheet.rows.iter().filter(|row| row.custom_format);
        let rows = rows.filter(|row| row.r <= size.0 as i32);
        let cols = sheet.cols.iter().filter(|col| col.min <= size.1 as i32);
        Self {
            rows: rows.map(|row| (row.r, row.s)).collect(),
            cols: cols
                .filter_map(|col| Some((col.min, col.max.min(size.1 as i32), col.style?)))
                .collect(),
        }
    }

    /// The style of a cell that has none of its own.
    pub fn style(&self, row: i32, column: i32) -> i32 {
        let of_column = || {
            let mut cols = self.cols.iter();
            let col = cols.find(|(first, last, _)| (*first..=*last).contains(&column));
            col.map_or(0, |(_, _, style)| *style)
        };
        self.rows.get(&row).copied().unwrap_or_else(of_column)
    }
}

fn put_in<T>(all: &mut Vec<(Item, T)>, item: Item, value: T) {
    match all.iter_mut().find(|(there, _)| *there == item) {
        Some(there) => there.1 = value,
        None => all.push((item, value)),
    }
}

fn new_block(id: Id, section: &Written, text: String) -> Block {
    let mut new = Section::new(id, section);
    new.written = Some(text.into());
    if let Written::Table(table) = section {
        new.miscounts.clone_from(&table.miscounts);
    }
    Block::Section(Box::new(new))
}

/// The texts between the sections of a tab, each with its blocks.
fn gaps(tab: &Tab) -> HashMap<String, Vec<Block>> {
    let mut gaps = HashMap::new();
    let stretches = tab
        .blocks
        .split(|block| matches!(block, Block::Section(_)))
        .filter(|blocks| !blocks.is_empty());
    for blocks in stretches {
        let mut text = String::new();
        for block in blocks {
            let (Block::Space(more) | Block::Broken(more, _)) = block else {
                continue;
            };
            if !text.is_empty() && !text.ends_with('\n') && !more.is_empty() {
                text += tab.newline;
            }
            text += more;
        }
        // The line before a sign has an end.
        if !text.ends_with('\n') {
            gaps.insert(format!("{text}{}", tab.newline), blocks.to_vec());
        }
        gaps.insert(text, blocks.to_vec());
    }
    gaps
}
