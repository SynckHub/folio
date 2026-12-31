//! Brings together what two people made of the same sheets, each in a file of their own.
//!
//! It is as in a room, with their change first and mine after it. But here nobody came later, so
//! somebody can choose where both changed the same. All of that is settled in the two changes
//! before they come together: what loses is taken out of one of them. Both are told against the
//! same state, and what they say of its lines, names and entries is found by the keys of these.

mod review;
mod typed;

use std::collections::{HashMap, HashSet, hash_map::Entry as Slot};

use folio_format::{
    edits,
    settle::{self, Choose, Clash, Side, settle},
};
use sheet_format::{
    Area, Attribute, Cells, Emphasis, Look, MAX_COLUMNS, MAX_ROWS, Part, Tab, TabFile,
};

use super::{
    BookChange, BookState, Content, Entry, Fact, List, LookPatch, OfThread, SectionChange,
    ThreadChange,
    apply::OfLines,
    lines::Way,
    make::{area_in, replaced, sheet_in, with_places},
    rebase::{Keeps, moved_to},
    respell::{Moved, without_answers},
    reversal::{keeps, leave},
    skeleton::{Sign, numbers, skeleton},
};
use crate::{
    book::{Book, Result, Step},
    buttons::button_lines,
    doc::{Anchor, Doc, Id, Kind, Section, Thread},
    formula::quote,
    rules::formula_at,
    words::Words,
};

/// The sheets from before with what both files already have alike since then, so that a row which
/// both have now is one row and not two.
pub fn common(base: &[TabFile], mine: &[TabFile], theirs: &[TabFile]) -> Vec<TabFile> {
    let of = |files: &[TabFile], id: &str| files.iter().find(|file| file.id == id).cloned();
    let mut files = base.to_vec();
    for file in &mut files {
        if let (Some(mine), Some(theirs)) = (of(mine, &file.id), of(theirs, &file.id)) {
            let text = settle::common(&file.text, &mine.text, &theirs.text, |line| {
                line.starts_with('|')
            });
            if text != file.text && broken_in(&text) <= broken_in(&file.text) {
                file.text = text;
            }
        }
    }
    let new = mine.iter().filter(|file| of(base, &file.id).is_none());
    for file in new {
        if of(theirs, &file.id).is_some_and(|there| there == *file) {
            files.push(file.clone());
        }
    }
    files
}

fn broken_in(text: &str) -> usize {
    let parts = Tab::parse(text).parts;
    let broken = parts.iter().filter(|part| matches!(part, Part::Broken(..)));
    broken.count()
}

/// The state from before, mine and theirs.
struct States<'a> {
    base: &'a Step,
    mine: &'a Step,
    theirs: &'a Step,
    /// Theirs with what was refused of it already. Places are told as they were before that, so
    /// that they are the same whatever is chosen.
    whole: &'a Step,
}

/// Something that both changed in a section, and what of theirs mine gives way to if theirs is
/// chosen.
struct Meets {
    clash: Clash,
    lost: SectionChange,
}

impl Book {
    /// Comes to what two states of this book, which were made of `base`, say together. With
    /// `is_review` it asks about all that theirs has, also where nobody else did anything.
    pub fn bring_together(
        &mut self,
        base: &BookState,
        mine: &BookState,
        theirs: &BookState,
        is_review: bool,
        choose: &mut Choose<'_>,
    ) -> Result<()> {
        self.go_back_to(mine);
        let mut own = self.difference(base);
        let mut states = States {
            base: &base.0,
            mine: &mine.0,
            theirs: &theirs.0,
            whole: &theirs.0,
        };
        let (less, replaced) = match is_review {
            true => self.refuse_new(&states, choose),
            false => Default::default(),
        };
        let theirs = less.as_ref().unwrap_or(theirs);
        states.theirs = &theirs.0;
        self.go_back_to(theirs);
        let mut other = self.difference(base);
        if other.is_empty() {
            self.go_back_to(mine);
            return Ok(());
        }
        if own.is_empty() && !is_review {
            return Ok(());
        }
        let was = other.clone();
        let mut typed = self.typed_over(&states, &own, &other, is_review);
        if is_review {
            // What both changed is mine there, so that the rest is what only they did.
            let (mut own, mut alone) = (own.clone(), other.clone());
            let mut mine = |_| Side::Mine;
            states.settle_texts([&mut own, &mut alone], false, &mut mine);
            // Seen from theirs, so that it is taken out of that.
            let turned = States {
                mine: states.theirs,
                theirs: states.mine,
                ..states
            };
            self.settle_sections(&turned, &mut alone, &mut own, None, &mut |_| Side::Theirs);
            typed::are_alone(&mut typed, &alone, states.theirs);

            self.refuse_said(&states, &alone, &typed, &mut other, choose)?;
        }
        states.settle_texts([&mut own, &mut other], is_review, choose);
        states.settle_threads(&mut own, &mut other, choose);
        self.settle_sections(&states, &mut own, &mut other, Some(is_review), choose);
        let mut keeps_mine = kept(&other, states.base, states.theirs);
        let mut keeps_theirs = kept(&own, states.base, states.mine);
        let none = HashMap::new();
        self.settle_gone(Side::Mine, &states, &none, &mut keeps_mine, choose);
        let is_mine = keeps_theirs.clone();
        let mut is_kept =
            self.settle_gone(Side::Theirs, &states, &replaced, &mut keeps_theirs, choose);
        if is_review {
            is_kept |=
                self.refuse_deletions(&states, &is_mine, &replaced, &mut keeps_theirs, choose);
            is_kept |= states.refuse_names(&keeps_mine, &mut keeps_theirs);
        }
        states.settle_names(&mut keeps_mine, choose);

        loop {
            let theirs_now = match is_kept || other != was {
                true => moved_to(states.base, &other, states.base, keeps_theirs.clone()).0,
                false => other.clone(),
            };
            // What comes from a file has checks, rules and names that are not known as those from
            // before, so that mine would not find them. It is made of those from before instead.
            self.go_back_to(base);
            self.receive(&theirs_now)?;
            self.write_as_in(theirs, None)?;
            let onto = self.step("");
            let (mine_now, _) = moved_to(states.base, &own, &onto, keeps_mine.clone());
            self.receive(&mine_now)?;
            let taken = review::sections_of(&theirs_now, &was, states.base, states.theirs);
            self.write_as_in(mine, Some(&taken))?;
            if !self.settle_typed(
                &states,
                &mut typed,
                [&mut own, &mut other],
                is_review,
                choose,
            ) {
                return Ok(());
            }
        }
    }

    // What one deleted -----------------------------------------------------------------------

    /// Settles what `by` deleted and the other one put something in. What stays is left in
    /// `keeps`. Says whether anything of that does. `said` are sections of which it was asked
    /// already whether they stay.
    fn settle_gone(
        &mut self,
        by: Side,
        states: &States,
        said: &HashMap<Id, bool>,
        keeps: &mut Keeps,
        choose: &mut Choose<'_>,
    ) -> bool {
        let (base, less, more) = match by {
            Side::Mine => (states.base, states.mine, states.theirs),
            Side::Theirs => (states.base, states.theirs, states.mine),
        };
        let mut is_kept = said.values().any(|stays| *stays);
        let mut ask = |part: &str, what, place, was: String, now: String| {
            let clash = Clash {
                part: part.to_owned(),
                what,
                place,
                base: Some(was),
                mine: (by == Side::Theirs).then(|| now.clone()),
                theirs: (by == Side::Mine).then_some(now),
                is_alone: false,
            };
            let stays = choose(clash) != by;
            is_kept |= stays;
            stays
        };
        let other = replaced(&base.doc, &less.doc);
        let is_gone = |id: Id| less.doc.section(id).is_none() || other.contains(&id);
        let mut known: HashSet<Id> = HashSet::new();
        for tab in &base.doc.tabs {
            let there = more.doc.tabs.iter().find(|there| there.id == tab.id);
            let is_there = less.doc.tabs.iter().any(|there| there.id == tab.id);
            let Some(there) = there.filter(|_| !is_there && keeps.tabs.contains(&tab.id)) else {
                continue;
            };
            let sections = tab.sections().chain(there.sections());
            let sections: Vec<Id> = sections.map(|section| section.id).collect();
            let stays = ask(
                &tab.id,
                "part",
                tab.name.clone(),
                tab.name.clone(),
                there.name.clone(),
            );
            if !stays {
                keeps.tabs.remove(&tab.id);
            }
            for id in sections.into_iter().filter(|id| is_gone(*id)) {
                known.insert(id);
                match stays {
                    true => keeps.sections.insert(id),
                    false => keeps.sections.remove(&id),
                };
            }
        }
        for section in base.doc.sections().filter(|section| is_gone(section.id)) {
            let id = section.id;
            let Some(there) = more.doc.section(id).filter(|_| !known.contains(&id)) else {
                continue;
            };
            let name = section.name.clone();
            let part = tab_of(&base.doc, id);
            if !keeps.sections.contains(&id) {
                continue;
            }
            let stays = said.get(&id).copied();
            if !stays
                .unwrap_or_else(|| ask(&part, "section", name.clone(), name, there.name.clone()))
            {
                keeps.sections.remove(&id);
            }
        }

        // Rows and columns, in stretches of the state from before.
        for section in base.doc.sections().filter(|section| !is_gone(section.id)) {
            let id = section.id;
            let sections = less.doc.section(id).zip(more.doc.section(id));
            let Some((without, with)) = sections else {
                continue;
            };
            for rows in [true, false] {
                let was = section.kept.of(rows);
                if was == without.kept.of(rows) {
                    continue;
                }
                let (gone, now) = (
                    Way::new(was, without.kept.of(rows)),
                    Way::new(was, with.kept.of(rows)),
                );
                let size = section.size();
                let lines = 1..=if rows { size.0 } else { size.1 };
                let lines = lines.filter(|line| gone.here(*line).is_none());
                let lines = lines.filter(|line| keeps.has_line(id, rows, was.keys(*line, 1)[0].0));
                let mut runs: Vec<(u32, u32)> = Vec::new();
                for line in lines {
                    match runs.last_mut() {
                        Some((_, last)) if *last + 1 == line => *last = line,
                        _ => runs.push((line, line)),
                    }
                }
                for (first, last) in runs {
                    let texts = [(base, None), (more, Some(&now))].map(|(step, way)| {
                        self.go_to(step.clone());
                        let lines = (first..=last)
                            .filter_map(|line| way.map_or(Some(line), |way| way.here(line)));
                        let lines = lines.map(|line| self.line_text(id, rows, line));
                        lines.collect::<Vec<_>>().join("\n")
                    });
                    let [was_text, now_text] = texts;
                    let (what, place) = match (rows, section.columns()) {
                        (true, _) => ("row", in_section(section, Area::Rows { first, last })),
                        (_, []) => ("column", in_section(section, Area::Columns { first, last })),
                        (_, columns) => {
                            let columns = &columns[first as usize - 1..last as usize];
                            let names = columns.iter().map(|column| column.name.as_str());
                            let names: Vec<&str> = names.collect();
                            (
                                "column",
                                format!("{}[{}]", quote(&section.name), names.join(", ")),
                            )
                        }
                    };
                    if !ask(&tab_of(&base.doc, id), what, place, was_text, now_text) {
                        for (key, len) in was.keys(first, last - first + 1) {
                            keeps.forget_lines(id, rows, key, len);
                        }
                    }
                }
            }
        }
        is_kept
    }

    // What sections say ----------------------------------------------------------------------

    /// Without `is_review` it only finds out what theirs alone did.
    fn settle_sections(
        &mut self,
        states: &States,
        own: &mut BookChange,
        other: &mut BookChange,
        is_review: Option<bool>,
        choose: &mut Choose<'_>,
    ) {
        let docs = [states.base, states.mine, states.theirs].map(|step| {
            let mut doc = (*step.doc).clone();
            without_answers(&mut doc);
            doc
        });
        let [base, mine, theirs] = docs;
        let skipped = [&states.mine.doc, &states.theirs.doc].map(|doc| replaced(&base, doc));
        let from_theirs = Moved::new(theirs.clone(), mine.clone());
        let to_theirs = Moved::new(mine.clone(), theirs);
        let to_base = Moved::new(mine.clone(), base);
        let still = Moved::new(mine.clone(), mine);
        for one in &mut own.sections {
            let there = states.mine.doc.named(&one.name).map(|section| section.id);
            let id = there.filter(|id| skipped.iter().all(|all| !all.contains(id)));
            let both = id.and_then(|id| {
                let name = &states.theirs.doc.section(id)?.name;
                states.base.doc.section(id)?;
                let mut there = other.sections.iter_mut();
                Some((id, there.find(|there| there.name == *name)?))
            });
            let Some((id, there)) = both else {
                continue;
            };
            self.settle_entries(states, id, one, there, &from_theirs, choose);
            // What theirs says, in the words and the places of mine.
            let bare = SectionChange {
                lists: Vec::new(),
                text: Vec::new(),
                ..there.clone()
            };
            let steps = (states.theirs, states.mine);
            let Some(moved) = from_theirs.section_change(steps, &bare, None) else {
                continue;
            };
            let mut lost = SectionChange::default();
            for meets in self.meeting(states, id, one, &moved, &to_theirs, &to_base) {
                let mut clash = Clash {
                    part: tab_of(&states.base.doc, id),
                    ..meets.clash
                };
                // Who does not calculate a column can have typed in it.
                if let [Fact::Formula(column, _) | Fact::Question(column, _)] = meets.lost.facts[..]
                    && let Some(section) = states.mine.doc.section(id)
                {
                    let key = section.columns()[column as usize - 1].key;
                    for (text, step, change) in [
                        (&mut clash.mine, states.mine, &*one),
                        (&mut clash.theirs, states.theirs, &*there),
                    ] {
                        let steps = (states.base, step);
                        *text = self.text_with_typed(text.take(), steps, change, key);
                    }
                }
                let side = choose(clash);
                // Cells that stay apart hold what they held.
                if let (Some(is_review), [(cells, _)]) = (is_review, &meets.lost.merges[..]) {
                    let joined = |change: &SectionChange| -> Vec<Cells> {
                        let all = change.merges.iter().filter(|(_, is_joined)| *is_joined);
                        all.map(|(cells, _)| *cells).collect()
                    };
                    if side == Side::Theirs {
                        for own in joined(one).iter().filter(|own| own.intersects(cells)) {
                            self.unjoin(states, one, (id, *own), states.mine, true);
                        }
                    } else {
                        let all = joined(there).into_iter();
                        for other in all.filter(|c| from_theirs.stretch(id, *c) == Some(*cells)) {
                            self.unjoin(states, there, (id, other), states.theirs, !is_review);
                        }
                    }
                }
                if side == Side::Theirs {
                    lost.add(meets.lost);
                    continue;
                }
                // Their formula would take the values of the column away before mine comes.
                for lost in &meets.lost.facts {
                    if let Fact::Formula(column, Some(_)) = lost {
                        there.facts.retain(|fact| match fact {
                            Fact::Formula(of, _) | Fact::Question(of, _) => {
                                from_theirs.column(id, *of) != Some(*column)
                            }
                            _ => true,
                        });
                    }
                }
            }
            leave(one, &lost, id, &still, (states.mine, states.mine));
        }
        for change in [own, other] {
            for section in &mut change.sections {
                section.lists.retain(|(_, list)| !list.is_empty());
            }
            change.sections.retain(|section| !section.is_empty());
        }
    }

    /// All that both say something else of in a section, where `theirs` is in the words of mine.
    fn meeting(
        &mut self,
        states: &States,
        id: Id,
        mine: &SectionChange,
        theirs: &SectionChange,
        to_theirs: &Moved,
        to_base: &Moved,
    ) -> Vec<Meets> {
        let section = states.mine.doc.section(id).expect("it is there");
        let mut all = Vec::new();

        // The cells. Their texts come all at once from each state.
        let mut cells: Vec<(u32, u32)> = Vec::new();
        for (own, contents) in &mine.cells {
            for (other, there) in theirs.cells.iter().filter(|(c, _)| c.intersects(own)) {
                let both = common_cells(*own, *other);
                cells.extend(both.iter().filter(|at| {
                    content_at(*own, contents, *at) != content_at(*other, there, *at)
                }));
            }
        }
        cells.sort_unstable();
        cells.dedup();
        let mut texts: Vec<Vec<Option<String>>> = Vec::new();
        for (step, moved) in [
            (states.base, Some(to_base)),
            (states.mine, None),
            (states.theirs, Some(to_theirs)),
        ] {
            if cells.is_empty() {
                break;
            }
            self.go_to(step.clone());
            let text = |(row, column): &(u32, u32)| {
                let (row, column) = match moved {
                    Some(moved) => (moved.row(id, *row)?, moved.column(id, *column)?),
                    None => (*row, *column),
                };
                Some(self.text_to_edit(id, row, column)).filter(|text| !text.is_empty())
            };
            texts.push(cells.iter().map(text).collect());
        }
        for (index, (row, column)) in cells.iter().enumerate() {
            let cell = Cells::cell(*row, *column);
            let mut text = texts.iter_mut().map(|texts| texts[index].take());
            all.push(Meets {
                clash: Clash {
                    what: "cell",
                    place: in_section(section, Area::Cells(cell)),
                    base: text.next().flatten(),
                    mine: text.next().flatten(),
                    theirs: text.next().flatten(),
                    ..Clash::default()
                },
                lost: SectionChange {
                    cells: vec![(cell, vec![Content::Empty(())])],
                    answers: vec![(cell, None)],
                    ..Default::default()
                },
            });
        }

        let base = states.base;
        for (what, one) in facts_that_meet(mine, theirs) {
            let was = self.fact_before(base, id, &one.0, to_base);
            let [mine, theirs] = [&one.0, &one.1].map(fact_text);
            let clash = Clash {
                what,
                place: fact_place(section, &one.0),
                base: was,
                mine,
                theirs,
                ..Clash::default()
            };
            all.push(Meets {
                clash,
                lost: SectionChange {
                    facts: vec![one.1],
                    ..Default::default()
                },
            });
        }
        self.looks_that_meet(base, section, mine, theirs, to_base, &mut all);

        for (own, is_joined) in &mine.merges {
            for (other, there) in &theirs.merges {
                if !own.intersects(other) || (own, is_joined) == (other, there) {
                    continue;
                }
                let text = |cells: &Cells, is_joined: bool| is_joined.then(|| cells.to_string());
                let was = !is_joined || !there;
                all.push(Meets {
                    clash: Clash {
                        what: "merge",
                        place: in_section(section, Area::Cells(*own)),
                        base: was.then(|| if *is_joined { other } else { own }.to_string()),
                        mine: text(own, *is_joined),
                        theirs: text(other, *there),
                        ..Clash::default()
                    },
                    lost: SectionChange {
                        merges: vec![(*other, *there)],
                        ..Default::default()
                    },
                });
            }
        }
        let on_sheet = |area: &Area| area.within(MAX_ROWS, MAX_COLUMNS);
        for (own, choice) in &mine.choices {
            for (other, there) in &theirs.choices {
                let both = on_sheet(own).zip(on_sheet(other));
                if choice == there || !both.is_some_and(|(a, b)| a.intersects(&b)) {
                    continue;
                }
                let text = |choice: &String| (choice != "none").then(|| choice.clone());
                all.push(Meets {
                    clash: Clash {
                        what: "choice",
                        place: in_section(section, *own),
                        mine: text(choice),
                        theirs: text(there),
                        ..Clash::default()
                    },
                    lost: SectionChange {
                        choices: vec![(*other, there.clone())],
                        ..Default::default()
                    },
                });
            }
        }
        for (own, link) in &mine.links {
            for (other, there) in theirs.links.iter().filter(|(c, _)| c.intersects(own)) {
                if link == there {
                    continue;
                }
                let both = common_cells(*own, *other);
                self.go_to(base.clone());
                let was = to_base
                    .row(id, both.row)
                    .zip(to_base.column(id, both.column));
                all.push(Meets {
                    clash: Clash {
                        what: "link",
                        place: in_section(section, Area::Cells(both)),
                        base: was.and_then(|(row, column)| self.own_link(id, row, column)),
                        mine: link.clone(),
                        theirs: there.clone(),
                        ..Clash::default()
                    },
                    lost: SectionChange {
                        links: vec![(both, None)],
                        ..Default::default()
                    },
                });
            }
        }
        all
    }

    /// The attributes of cells, lines and columns to which both gave another value. Where it is
    /// the same for several places it is one question.
    fn looks_that_meet(
        &self,
        base: &Step,
        section: &Section,
        mine: &SectionChange,
        theirs: &SectionChange,
        to_base: &Moved,
        all: &mut Vec<Meets>,
    ) {
        struct Group {
            said: Said,
            theirs: Option<String>,
            areas: Vec<Area>,
            column: Option<String>,
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut known = HashMap::new();
        let mut add = |area: Area, column: Option<&String>, own: &LookPatch, there: &LookPatch| {
            for said in Said::all(own) {
                let mut there = Said::all(there).into_iter();
                let Some(there) = there.find(|there| there.is_about(&said)) else {
                    continue;
                };
                if there.value == said.value {
                    continue;
                }
                let is_line = !matches!(area, Area::Cells(_));
                let key = (
                    said.name.clone(),
                    said.value.clone(),
                    there.value.clone(),
                    is_line,
                    column.cloned(),
                );
                match known.entry(key) {
                    Slot::Occupied(index) => {
                        let group: &mut Group = &mut groups[*index.get()];
                        group.areas.push(area);
                    }
                    Slot::Vacant(slot) => {
                        slot.insert(groups.len());
                        groups.push(Group {
                            said,
                            theirs: there.value,
                            areas: vec![area],
                            column: column.cloned(),
                        });
                    }
                }
            }
        };
        for (own, patch) in &mine.looks {
            for (other, there) in theirs.looks.iter().filter(|(c, _)| c.intersects(own)) {
                add(Area::Cells(common_cells(*own, *other)), None, patch, there);
            }
        }
        for (own, patch) in &mine.lines {
            for (other, there) in &theirs.lines {
                if let Some(both) = common_lines(own, other) {
                    add(both, None, patch, there);
                }
            }
        }
        for own in &mine.facts {
            for other in &theirs.facts {
                match (own, other) {
                    (Fact::Look(a, own), Fact::Look(b, there)) if a == b => {
                        let area = Area::Columns {
                            first: *a,
                            last: *a,
                        };
                        add(area, None, own, there);
                    }
                    (Fact::ColumnLook(a, own), Fact::ColumnLook(b, there))
                        if a.eq_ignore_ascii_case(b) =>
                    {
                        let area = Area::Columns { first: 1, last: 1 };
                        add(area, Some(a), own, there);
                    }
                    _ => {}
                }
            }
        }
        for group in groups {
            let Group {
                said,
                theirs,
                areas,
                column,
            } = group;
            let was = match &column {
                Some(name) => {
                    let report = base.doc.section(section.id).and_then(Section::report);
                    let mut looks = report.into_iter().flat_map(|report| &report.looks);
                    let look = looks.find(|(of, _)| of.eq_ignore_ascii_case(name));
                    look.map(|(_, look)| look.clone())
                }
                None => self.look_before(base, section.id, &areas[0], to_base),
            };
            let places = areas.iter().map(|area| match (area, section.columns()) {
                (Area::Columns { first, .. }, columns @ [_, ..]) if column.is_none() => {
                    let column = columns.get(*first as usize - 1);
                    column.map_or(String::new(), |column| column.name.clone())
                }
                _ => area.to_string(),
            });
            let places = places.collect::<Vec<_>>().join(", ");
            let place = match (&column, section.columns().is_empty(), &areas[0]) {
                (Some(name), ..) => format!("{}[{name}]", section.name),
                (None, false, Area::Columns { .. }) => format!("{}[{places}]", section.name),
                _ => format!("{}!{places}", section.name),
            };
            let mut lost = SectionChange::default();
            for area in areas {
                let patch = said.only.clone();
                match (area, &column, section.columns().is_empty()) {
                    (_, Some(name), _) => lost.facts.push(Fact::ColumnLook(name.clone(), patch)),
                    (Area::Cells(cells), ..) => lost.looks.push((cells, patch)),
                    (Area::Columns { first, .. }, None, false) => {
                        lost.facts.push(Fact::Look(first, patch));
                    }
                    (area, ..) => lost.lines.push((area, patch)),
                }
            }
            all.push(Meets {
                clash: Clash {
                    what: "look",
                    place,
                    base: was.and_then(|look| said.text_in(&look)),
                    mine: said.text(said.value.as_deref()),
                    theirs: said.text(theirs.as_deref()),
                    ..Clash::default()
                },
                lost,
            });
        }
    }

    /// How something looked, by the first of its cells.
    fn look_before(&self, base: &Step, id: Id, area: &Area, to_base: &Moved) -> Option<Look> {
        let section = base.doc.section(id)?;
        let sheet = sheet_in(&base.snapshot, id)?;
        let styles = base.snapshot.styles();
        match *area {
            Area::Cells(cells) => {
                let row = to_base.row(id, cells.row)? as i32;
                let column = to_base.column(id, cells.column)? as i32;
                let cell = sheet.cell(row, column);
                let lines = OfLines::new(sheet, section.size());
                let style = cell.map_or_else(|| lines.style(row, column), |cell| cell.get_style());
                Some(self.look_in(styles, style))
            }
            Area::Rows { first, .. } => {
                let row = to_base.row(id, first)? as i32;
                let row = sheet.rows.iter().find(|there| there.r == row)?;
                Some(self.row_look(styles, row))
            }
            Area::Columns { first, .. } => {
                let column = to_base.column(id, first)?;
                if let Some(column) = section.columns().get(column as usize - 1) {
                    return Some(column.look.clone());
                }
                let mut cols = sheet.cols.iter();
                let col = cols.find(|col| (col.min..=col.max).contains(&(column as i32)))?;
                Some(self.column_look(styles, col))
            }
        }
    }

    /// What a section said before of what a fact is about.
    fn fact_before(&mut self, base: &Step, id: Id, fact: &Fact, to_base: &Moved) -> Option<String> {
        self.go_to(base.clone());
        let section = base.doc.section(id)?;
        let words = Words::new(&base.doc);
        let formula = |item| {
            let text = words.external(&self.item(item), crate::words::At::Item(id));
            format!("={text}")
        };
        match (fact, &section.kind) {
            (Fact::Formula(column, _) | Fact::Question(column, _), Kind::Table(table)) => {
                let column = to_base.column(id, *column)?;
                let column = table.columns.get(column as usize - 1)?;
                let formula = column.formula.map(formula);
                formula.or_else(|| column.question.clone())
            }
            (Fact::Freeze(_), Kind::Grid(grid)) => fact_text(&Fact::Freeze(grid.freeze)),
            (Fact::Paper(_), Kind::Grid(grid)) => fact_text(&Fact::Paper(grid.paper.write())),
            (Fact::Plain(_), Kind::Grid(grid)) => fact_text(&Fact::Plain(grid.plain)),
            (Fact::Unknown(_), _) => fact_text(&Fact::Unknown(section.unknown.clone())),
            (Fact::Sql(_) | Fact::Result(_), Kind::Report(report)) => {
                let formula = report.formula.map(formula);
                formula.or_else(|| fact_text(&Fact::Sql(report.sql.clone())))
            }
            (Fact::Across(_), Kind::Report(report)) => report.across.clone(),
            (Fact::Totals(_), Kind::Report(report)) => report.totals.line(),
            (Fact::Folded(_), Kind::Report(report)) => {
                fact_text(&Fact::Folded(report.folded.clone()))
            }
            (Fact::TableLook(_), Kind::Table(table)) => {
                fact_text(&Fact::TableLook(table.look.write()))
            }
            (Fact::Buttons(_), Kind::Buttons(columns)) => {
                fact_text(&Fact::Buttons(button_lines(columns)))
            }
            (Fact::Sought(_), Kind::Table(table)) => table.question.clone(),
            (Fact::Asked(_), Kind::Report(report)) => {
                report.note.as_ref().map(|note| note.question.clone())
            }
            _ => None,
        }
    }

    /// Settles names, rules, checks, charts and the like, which both call by their place in the
    /// state from before.
    fn settle_entries(
        &mut self,
        states: &States,
        id: Id,
        mine: &mut SectionChange,
        theirs: &mut SectionChange,
        from_theirs: &Moved,
        choose: &mut Choose<'_>,
    ) {
        let name = mine.name.clone();
        for (list, own) in &mut mine.lists {
            let there = theirs.lists.iter_mut().find(|(there, _)| there == list);
            let Some((_, other)) = there else {
                continue;
            };
            self.go_to(states.base.clone());
            let section = states.base.doc.section(id).expect("both have it");
            let words = Words::new(&states.base.doc);
            let base = self
                .entries(&words, section)
                .remove(list)
                .unwrap_or_default();
            let clash = |index: u32, own: Option<&Entry>, other: Option<&Entry>| Clash {
                part: tab_of(&states.base.doc, id),
                what: list.what(),
                place: name.clone(),
                base: base.get(index as usize).map(|(_, entry)| entry_text(entry)),
                mine: own.map(entry_text),
                theirs: other.map(entry_text),
                is_alone: false,
            };
            let said = |put: &[super::list::Put], index: u32| -> Option<Entry> {
                let put = put.iter().find(|put| put.of == Some(index))?;
                put.entry.clone()
            };
            let puts = other.put.clone();
            own.gone.retain(|index| match said(&puts, *index) {
                Some(entry) => choose(clash(*index, None, Some(&entry))) == Side::Mine,
                None => true,
            });
            let puts = own.put.clone();
            other.gone.retain(|index| match said(&puts, *index) {
                Some(entry) => choose(clash(*index, Some(&entry), None)) == Side::Theirs,
                None => true,
            });
            for put in &mut own.put {
                let (Some(index), Some(entry)) = (put.of, &put.entry) else {
                    continue;
                };
                let Some(there) = said(&other.put, index) else {
                    continue;
                };
                let moved = from_theirs.entry(id, *list, &there);
                if moved.as_ref() != Some(entry)
                    && choose(clash(index, Some(entry), Some(&there))) == Side::Theirs
                {
                    put.entry = None;
                }
            }
            // What both added alike is there once.
            let new = other.put.iter().filter(|put| put.of.is_none());
            let new = new.filter_map(|put| from_theirs.entry(id, *list, put.entry.as_ref()?));
            let new: Vec<Entry> = new.collect();
            let is_new = |put: &super::list::Put| {
                put.of.is_none() && put.entry.as_ref().is_some_and(|entry| new.contains(entry))
            };
            if own.put.iter().any(is_new) {
                let items = base.iter().map(|(item, _)| *item).collect();
                *own = own.rebase(&items, &items, |entry| {
                    (!new.contains(entry)).then(|| entry.clone())
                });
            }
            let says_nothing = |put: &super::list::Put| put.entry.is_none() && put.after.is_none();
            if own.put.iter().all(says_nothing) {
                own.put.clear();
            }
        }
    }
}

impl States<'_> {
    /// Settles the lines around the sections, and those that an AI wrote in a report.
    fn settle_texts(
        &self,
        [own, other]: [&mut BookChange; 2],
        is_review: bool,
        choose: &mut Choose<'_>,
    ) {
        let docs = [self.base, self.mine, self.theirs].map(|step| &*step.doc);
        let signs = numbers(&docs);
        for tab in &self.base.doc.tabs {
            let has = |change: &BookChange| change.texts.iter().any(|(of, _)| *of == tab.id);
            if !has(other) || !is_review && !has(own) {
                continue;
            }
            // That mine deleted all of it is one question, which comes with what is gone.
            if self.mine.doc.tabs.iter().all(|there| there.id != tab.id) {
                continue;
            }
            let texts = docs.map(|doc| {
                let there = doc.tabs.iter().find(|there| there.id == tab.id);
                there.map_or(String::new(), |there| skeleton(there, &signs))
            });
            let [base, mine, theirs] = &texts;
            let mut ask = |line: settle::Line| {
                // Sections that are new, gone or somewhere else are asked with the sections, and
                // that one is in another sheet is not asked.
                let has_sign = |text: &Option<String>| {
                    let mut letters = text.iter().flat_map(|text| text.chars());
                    letters.any(|letter| Sign::read(letter).is_some())
                };
                let mut line = line;
                if line.is_alone && has_sign(&line.mine) {
                    // Words that stand where a section stood.
                    (line.base, line.mine) = (None, None);
                    if line.theirs.is_none() {
                        return Side::Theirs;
                    }
                }
                if line.is_alone && has_sign(&line.theirs) {
                    return Side::Theirs;
                }
                choose(Clash {
                    part: tab.id.clone(),
                    what: line.what(),
                    place: tab.name.clone(),
                    base: line.base,
                    mine: line.mine,
                    theirs: line.theirs,
                    is_alone: line.is_alone,
                })
            };
            let was = [mine, theirs];
            let Some((mine, theirs)) = settle(base, mine, theirs, is_review, &mut ask) else {
                continue;
            };
            let sides = [(&mut *own, &mine, docs[1]), (&mut *other, &theirs, docs[2])];
            for ((change, text, doc), was) in sides.into_iter().zip(was) {
                // A section that took the place of another one does not show in it.
                if text == was {
                    continue;
                }
                change.texts.retain(|(of, _)| *of != tab.id);
                put_text(change, &tab.id, (base, text), doc, &signs);
            }
        }
        for section in self.base.doc.sections() {
            let both = docs.map(|doc| doc.section(section.id));
            let [Some(base), Some(mine), Some(theirs)] = both else {
                continue;
            };
            let texts = [base, mine, theirs].map(|section| section.words());
            let [Some(was), Some(a), Some(b)] = texts else {
                continue;
            };
            let mut ask = |line: settle::Line| {
                choose(Clash {
                    part: tab_of(&self.base.doc, section.id),
                    what: line.what(),
                    place: mine.name.clone(),
                    base: line.base,
                    mine: line.mine,
                    theirs: line.theirs,
                    is_alone: line.is_alone,
                })
            };
            if let Some((a, b)) = settle(was, a, b, is_review, &mut ask) {
                for (change, name, text) in
                    [(&mut *own, &mine.name, a), (&mut *other, &theirs.name, b)]
                {
                    let mut sections = change.sections.iter_mut();
                    if let Some(one) = sections.find(|one| one.name == *name) {
                        one.text = edits::difference(was, &text);
                        if one.text.is_empty() {
                            one.source = None;
                        }
                    }
                }
            }
        }
    }

    fn settle_threads(
        &self,
        own: &mut BookChange,
        other: &mut BookChange,
        choose: &mut Choose<'_>,
    ) {
        let ids = own.threads.iter().map(|thread| thread.id.clone());
        let mut ids: Vec<String> = ids.collect();
        ids.dedup();
        for id in ids {
            let (Some(base), true) = (
                thread_in(&self.base.doc, &id),
                other.threads.iter().any(|thread| thread.id == id),
            ) else {
                continue;
            };
            let on_cells = match &base.1.anchor {
                Anchor::Cells(of, item) => {
                    let section = self.base.doc.section(*of);
                    section.zip(area_in(&self.base.snapshot, *item))
                }
                _ => None,
            };
            let place = match on_cells {
                Some((section, area)) => in_section(section, area),
                None => {
                    let mut tabs = self.base.doc.tabs.iter();
                    let tab = tabs.find(|tab| tab.id == base.0);
                    tab.map_or(String::new(), |tab| tab.name.clone())
                }
            };
            let clash = |was: String, mine: Option<String>, theirs: Option<String>| Clash {
                part: base.0.to_owned(),
                what: "comment",
                place: place.clone(),
                base: Some(was),
                mine,
                theirs,
                ..Clash::default()
            };
            let said = |doc: &Doc| {
                let thread = thread_in(doc, &id)?.1;
                let texts = thread.comments.iter().map(|comment| comment.text.as_str());
                Some(texts.collect::<Vec<_>>().join("\n"))
            };
            let is_it = |thread: &ThreadChange| thread.id == id;
            let is_gone = |change: &BookChange| {
                let mut threads = change.threads.iter().filter(|thread| is_it(thread));
                threads.any(|thread| thread.what == OfThread::Gone)
            };
            if is_gone(own) || is_gone(other) {
                if is_gone(own) && is_gone(other) {
                    continue;
                }
                let texts = (said(&self.mine.doc), said(&self.theirs.doc));
                let was = said(&self.base.doc).unwrap_or_default();
                let loser = match choose(clash(was, texts.0, texts.1)) {
                    Side::Mine => &mut *other,
                    Side::Theirs => &mut *own,
                };
                loser.threads.retain(|thread| !is_it(thread));
                continue;
            }
            for comment in &base.1.comments {
                let of = |change: &BookChange| {
                    let mut threads = change.threads.iter().filter(|thread| is_it(thread));
                    threads.find_map(|thread| match &thread.what {
                        OfThread::Comment(one) if one.id == comment.id => {
                            Some(Some(one.text.clone()))
                        }
                        OfThread::CommentGone(one) if *one == comment.id => Some(None),
                        _ => None,
                    })
                };
                let (Some(mine), Some(theirs)) = (of(own), of(other)) else {
                    continue;
                };
                if mine == theirs {
                    continue;
                }
                let loser = match choose(clash(comment.text.clone(), mine, theirs)) {
                    Side::Mine => &mut *other,
                    Side::Theirs => &mut *own,
                };
                loser.threads.retain(|thread| {
                    let is_one = match &thread.what {
                        OfThread::Comment(one) => one.id == comment.id,
                        OfThread::CommentGone(one) => *one == comment.id,
                        _ => false,
                    };
                    !(is_it(thread) && is_one)
                });
            }
        }
    }

    /// Settles the names of sheets, sections and columns to which both gave another one.
    fn settle_names(&self, keeps: &mut Keeps, choose: &mut Choose<'_>) {
        let mut is_theirs = |part: &str, what, place: &str, [base, mine, theirs]: [&str; 3]| {
            let is_other = mine != base && theirs != base && mine != theirs;
            is_other
                && choose(Clash {
                    part: part.to_owned(),
                    what,
                    place: place.to_owned(),
                    base: Some(base.to_owned()),
                    mine: Some(mine.to_owned()),
                    theirs: Some(theirs.to_owned()),
                    is_alone: false,
                }) == Side::Theirs
        };
        for tab in &self.base.doc.tabs {
            let of = |step: &Step| {
                let there = step.doc.tabs.iter().find(|there| there.id == tab.id);
                there.map(|there| there.name.clone())
            };
            if let (Some(mine), Some(theirs)) = (of(self.mine), of(self.theirs))
                && is_theirs(&tab.id, "part", &tab.name, [&tab.name, &mine, &theirs])
            {
                keeps.tab_names.insert(tab.id.clone());
            }
        }
        for section in self.base.doc.sections() {
            let both = self.mine.doc.section(section.id);
            let both = both.zip(self.theirs.doc.section(section.id));
            let Some((mine, theirs)) = both else {
                continue;
            };
            let names = [&section.name, &mine.name, &theirs.name].map(String::as_str);
            let part = tab_of(&self.base.doc, section.id);
            if is_theirs(&part, "section", &section.name, names) {
                keeps.named.insert(section.id);
            }
            if section.table().is_none() {
                continue;
            }
            for column in section.columns() {
                let of = |section: &Section| {
                    let mut columns = section.columns().iter();
                    let there = columns.find(|there| there.key == column.key);
                    there.map(|there| there.name.clone())
                };
                let (Some(a), Some(b)) = (of(mine), of(theirs)) else {
                    continue;
                };
                let place = format!("{}[{}]", quote(&section.name), column.name);
                if is_theirs(&part, "column", &place, [&column.name, &a, &b]) {
                    keeps.columns.insert((section.id, column.key));
                }
            }
        }
    }
}

/// Has a change make this text of the one around the sections of a tab. Where there is a sign, it
/// stands for the section of `doc` with that number.
fn put_text(
    change: &mut BookChange,
    tab: &str,
    (base, text): (&str, &str),
    doc: &Doc,
    signs: &HashMap<Id, u32>,
) {
    let mut all = edits::difference(base, text);
    for (_, text) in &mut all {
        *text = with_places(text, &mut change.placed, |number| {
            let mut sections = doc.sections();
            let there = sections.find(|section| signs[&section.id] == number);
            there.map_or(String::new(), |section| section.name.clone())
        });
    }
    if !all.is_empty() {
        change.texts.push((tab.to_owned(), all));
    }
}

/// What `change`, which made `now` of `base`, put something in, or said something about.
fn kept(change: &BookChange, base: &Step, now: &Step) -> Keeps {
    let mut keeps = keeps(change, &base.doc, &now.doc);
    for thread in &change.threads {
        let there = match &thread.what {
            OfThread::Gone | OfThread::Resolved(_) | OfThread::CommentGone(_) => None,
            _ => thread_in(&now.doc, &thread.id),
        };
        let Some((tab, there)) = there else {
            continue;
        };
        keeps.tabs.insert(tab.to_owned());
        if let Anchor::Cells(id, item) = &there.anchor
            && let Some(section) = now.doc.section(*id)
        {
            keeps.sections.insert(section.id);
            let cells = area_in(&now.snapshot, *item);
            if let Some(cells) = cells.and_then(|area| area.within(MAX_ROWS, MAX_COLUMNS)) {
                keeps.put_cells(section, &cells);
            }
        }
    }
    // The later name counts, unless somebody chooses the other one.
    keeps.named.clear();
    keeps.columns.clear();
    keeps.tab_names.clear();
    keeps
}

/// A thread by its id, with the id of its tab.
fn thread_in<'a>(doc: &'a Doc, id: &str) -> Option<(&'a str, &'a Thread)> {
    let tabs = doc.tabs.iter();
    let mut threads = tabs.flat_map(|tab| tab.threads.iter().map(|one| (tab.id.as_str(), one)));
    threads.find(|(_, thread)| thread.id == id)
}

fn in_section(section: &Section, area: Area) -> String {
    format!("{}!{area}", quote(&section.name))
}

/// The id of the tab that a section is in.
fn tab_of(doc: &Doc, id: Id) -> String {
    let mut tabs = doc.tabs.iter();
    let tab = tabs.find(|tab| tab.sections().any(|section| section.id == id));
    tab.map_or(String::new(), |tab| tab.id.clone())
}

fn common_cells(a: Cells, b: Cells) -> Cells {
    Cells {
        row: a.row.max(b.row),
        column: a.column.max(b.column),
        last_row: a.last_row.min(b.last_row),
        last_column: a.last_column.min(b.last_column),
    }
}

fn common_lines(a: &Area, b: &Area) -> Option<Area> {
    let both = |a: (u32, u32), b: (u32, u32)| {
        let (first, last) = (a.0.max(b.0), a.1.min(b.1));
        (first <= last).then_some((first, last))
    };
    match (*a, *b) {
        (
            Area::Rows { first, last },
            Area::Rows {
                first: from,
                last: to,
            },
        ) => {
            let (first, last) = both((first, last), (from, to))?;
            Some(Area::Rows { first, last })
        }
        (
            Area::Columns { first, last },
            Area::Columns {
                first: from,
                last: to,
            },
        ) => {
            let (first, last) = both((first, last), (from, to))?;
            Some(Area::Columns { first, last })
        }
        _ => None,
    }
}

/// What one cell of a block gets.
fn content_at(cells: Cells, contents: &[Content], (row, column): (u32, u32)) -> Content {
    let width = (cells.last_column - cells.column + 1) as usize;
    let index = (row - cells.row) as usize * width + (column - cells.column) as usize;
    match (contents.get(index), contents) {
        (_, [Content::Formula { f }]) => Content::Formula {
            f: formula_at(f, cells, Cells::cell(row, column)),
        },
        (Some(content), _) => content.clone(),
        (None, _) => contents[0].clone(),
    }
}

/// What a section says of itself and both changed, but for looks: mine and theirs.
fn facts_that_meet(
    mine: &SectionChange,
    theirs: &SectionChange,
) -> Vec<(&'static str, (Fact, Fact))> {
    let mut all = Vec::new();
    for own in facts_said(&mine.facts) {
        let there = facts_said(&theirs.facts).find(|there| is_about_same(own, there));
        let what = match own {
            // How large it is, and what waits outside of it, follows from what is in it.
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
            Fact::Question(..) | Fact::Sought(_) | Fact::Sql(_) | Fact::Asked(_) => "question",
            Fact::Across(_) => "across",
        };
        if let Some(there) = there.filter(|there| *there != own) {
            all.push((what, (own.clone(), there.clone())));
        }
    }
    all
}

/// A formula and a question take each other's place.
fn is_about_same(one: &Fact, other: &Fact) -> bool {
    match (one, other) {
        (
            Fact::Formula(a, _) | Fact::Question(a, _),
            Fact::Formula(b, _) | Fact::Question(b, _),
        ) => a == b,
        (Fact::Sql(_) | Fact::Result(_), Fact::Sql(_) | Fact::Result(_)) => true,
        _ => std::mem::discriminant(one) == std::mem::discriminant(other),
    }
}

/// Without those that only say that something is gone in the place of which something else came.
fn facts_said(facts: &[Fact]) -> impl Iterator<Item = &Fact> {
    facts.iter().filter(|fact| {
        let mut others = facts.iter().filter(|other| other != fact);
        fact_text(fact).is_some()
            || !others.any(|other| is_about_same(fact, other) && fact_text(other).is_some())
    })
}

fn fact_place(section: &Section, fact: &Fact) -> String {
    let column = match fact {
        Fact::Formula(column, _) | Fact::Question(column, _) => {
            section.columns().get(*column as usize - 1)
        }
        _ => None,
    };
    match column {
        Some(column) => format!("{}[{}]", section.name, column.name),
        None => section.name.clone(),
    }
}

fn fact_text(fact: &Fact) -> Option<String> {
    let text = match fact {
        Fact::Freeze(cell) => {
            let (row, column) = (*cell)?;
            format!("freeze={}", Cells::cell(row, column))
        }
        Fact::Plain(is_plain) => is_plain.then(|| "plain".to_owned())?,
        Fact::Paper(paper) if paper.is_empty() => return None,
        Fact::TableLook(look) if look == "{}" => return None,
        Fact::TableLook(look) => look.clone(),
        Fact::Paper(paper) => format!("print {paper}"),
        Fact::Unknown(words) => words.join(" "),
        Fact::Formula(_, formula) | Fact::Result(formula) => format!("={}", formula.as_ref()?),
        Fact::Question(_, question) | Fact::Sought(question) => question.clone()?,
        Fact::Sql(text) | Fact::Asked(text) => text.clone(),
        Fact::Across(name) => name.clone()?,
        Fact::Totals(totals) => totals.line()?,
        Fact::Buttons(lines) | Fact::Folded(lines) => lines.join("\n"),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

fn patch_text(patch: &LookPatch) -> String {
    let said = Said::all(patch).into_iter();
    let texts = said.filter_map(|said| said.text(said.value.as_deref()));
    texts.collect::<Vec<_>>().join(" ")
}

fn entry_text(entry: &Entry) -> String {
    let mut texts: Vec<String> = Vec::new();
    texts.extend(entry.name.clone());
    texts.extend(entry.of.map(|of| of.to_string()));
    texts.extend(entry.formulas.iter().map(|formula| format!("={formula}")));
    texts.extend(entry.words.iter().cloned());
    texts.push(patch_text(&entry.look));
    texts.retain(|text| !text.is_empty());
    texts.join(" ")
}

/// What a patch says of one attribute.
struct Said {
    name: String,
    is_mark: bool,
    /// Nothing if it takes it away.
    value: Option<String>,
    /// A patch that says something of this attribute alone.
    only: LookPatch,
}

impl Said {
    fn all(patch: &LookPatch) -> Vec<Self> {
        let mut all = Vec::new();
        let set = patch.set.iter().map(|(name, value)| (name, Some(value)));
        for (name, value) in set.chain(patch.gone.iter().map(|name| (name, None))) {
            all.push(Self {
                name: name.clone(),
                is_mark: false,
                value: value.cloned(),
                only: LookPatch {
                    gone: vec![name.clone()],
                    ..LookPatch::default()
                },
            });
        }
        for bit in (0..8).map(|bit| 1u8 << bit) {
            let (on, off) = (patch.on & bit != 0, patch.off & bit != 0);
            if !on && !off {
                continue;
            }
            let mut names = Attribute::of_words(Emphasis::from_bits(bit));
            all.push(Self {
                name: names.next().map_or("mark", Attribute::name).to_owned(),
                is_mark: true,
                value: on.then(|| "yes".to_owned()),
                only: LookPatch {
                    on: bit,
                    ..LookPatch::default()
                },
            });
        }
        if let Some(unknown) = &patch.unknown {
            all.push(Self {
                name: String::new(),
                is_mark: false,
                value: (!unknown.is_empty()).then(|| unknown.join(" ")),
                only: LookPatch {
                    unknown: Some(Vec::new()),
                    ..LookPatch::default()
                },
            });
        }
        all
    }

    fn is_about(&self, other: &Self) -> bool {
        (self.is_mark, &self.name) == (other.is_mark, &other.name) && self.only == other.only
    }

    fn text(&self, value: Option<&str>) -> Option<String> {
        Some(match (value?, self.name.as_str()) {
            (value, "") => value.to_owned(),
            ("yes", name) => name.to_owned(),
            (value, name) => format!("{name}={value}"),
        })
    }

    /// What a look says of the attribute.
    fn text_in(&self, look: &Look) -> Option<String> {
        if self.is_mark {
            let is_there = look.marks().bits() & self.only.on != 0;
            return self.text(is_there.then_some("yes"));
        }
        let value = Attribute::named(&self.name).and_then(|attribute| look.get(attribute));
        self.text(value)
    }
}

impl List {
    /// What one entry is called for a person.
    fn what(self) -> &'static str {
        match self {
            Self::Names => "name",
            Self::Rules | Self::ColumnRules | Self::Scales => "rule",
            Self::Loops => "loop",
            Self::Varies => "what-if",
            Self::Checks => "check",
            Self::Unknown => "words",
            Self::Things => "object",
        }
    }
}

impl SectionChange {
    fn add(&mut self, more: Self) {
        self.facts.extend(more.facts);
        self.merges.extend(more.merges);
        self.choices.extend(more.choices);
        self.lines.extend(more.lines);
        self.cells.extend(more.cells);
        self.looks.extend(more.looks);
        self.links.extend(more.links);
        self.answers.extend(more.answers);
        self.found.extend(more.found);
        self.search = more.search.or(self.search.take());
    }
}

impl Keeps {
    fn has_line(&self, id: Id, rows: bool, key: u64) -> bool {
        self.lines.iter().any(|(of, is_row, first, len)| {
            (*of, *is_row) == (id, rows) && (*first..first + u64::from(*len)).contains(&key)
        })
    }

    /// Lets some lines go that had to stay.
    fn forget_lines(&mut self, id: Id, rows: bool, key: u64, len: u32) {
        let end = key + u64::from(len);
        let mut left = Vec::new();
        for (of, is_row, first, count) in self.lines.drain(..) {
            let last = first + u64::from(count);
            if (of, is_row) != (id, rows) || last <= key || end <= first {
                left.push((of, is_row, first, count));
                continue;
            }
            if first < key {
                left.push((of, is_row, first, (key - first) as u32));
            }
            if end < last {
                left.push((of, is_row, end, (last - end) as u32));
            }
        }
        self.lines = left;
    }
}
