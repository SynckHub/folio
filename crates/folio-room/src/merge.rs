//! Brings together two files that were made of the same folio, each without knowing of the other.
//!
//! It is what a room does: their change comes first, and mine is moved onto it. Before that, what
//! both changed is chosen, and what loses is taken out of its change. The sheets come together
//! first. Then all three folios show what the sheets have now, so that a price which followed from
//! somebody's formula is nobody's change of a document.

mod review;

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use folio_format::{
    Fields, field_of, parse,
    settle::{Choose, Clash, Difference, Done, Line, Side, common, lines_between, settle},
};
use folio_package::{
    Author, Comment, CommentThread, Entries, Entry, FolioDocument, PartKind, asset_references,
};
use serde_json::Value;
use sheet_core::{Changed, Spot, compare};
use sheet_format::Package;
use slide_format::Deck;

use crate::{
    Blob, Change, Follower, PartOfDeck, TextChange,
    folio::{Folio, INFO, RESULTS, State, TRACKED, TRACKED_INFO, Typed, case_key, invalid},
    json::{JsonChange, JsonEdit},
    text::between,
    threads::ThreadsChange,
};

const ASSETS: &str = "assets/";

pub struct Merged {
    pub entries: Entries,
    /// What each side did since the file that both began with.
    pub mine: Vec<Difference>,
    pub theirs: Vec<Difference>,
}

/// The states of the three folios.
struct States {
    base: State,
    mine: State,
    theirs: State,
    /// The sheets that each side had deleted, mine and theirs.
    gone: [Vec<String>; 2],
}

/// Brings two folios together, both made of `base`. `choose` says what stays where both changed the
/// same. It is asked in the same order for the same files.
pub fn merge(
    base: &Entries,
    mine: &Entries,
    theirs: &Entries,
    choose: &mut Choose<'_>,
) -> io::Result<Merged> {
    let own = differences(base, mine)?;
    let other = differences(base, theirs)?;
    let merged = |entries: &Entries| {
        let entries = entries.clone();
        (entries, own.clone(), other.clone())
    };
    let (entries, mine, theirs) = if mine == base {
        merged(theirs)
    } else if theirs == base || mine == theirs {
        merged(mine)
    } else {
        let (entries, _) = bring_together(base, mine, theirs, false, choose)?;
        (entries, own, other)
    };
    Ok(Merged {
        entries,
        mine,
        theirs,
    })
}

/// What theirs has, for somebody who keeps it or not.
pub struct Reviewed {
    pub entries: Entries,
    /// The text of each document as it is in mine. It shows what the sheets have in `entries`.
    pub before: BTreeMap<String, String>,
}

/// Brings two folios together as [`merge`] does, and asks about all that theirs has, also where
/// nobody else did anything ([`Clash::is_alone`]). Only what they wrote in a document is not
/// asked: that is what differs from `before`. A picture that nothing shows any more stays, as what
/// showed it can come back: see [`without_unused`].
pub fn review(
    base: &Entries,
    mine: &Entries,
    theirs: &Entries,
    choose: &mut Choose<'_>,
) -> io::Result<Reviewed> {
    if theirs == base || theirs == mine {
        let folio = Folio::open(mine)?;
        return Ok(Reviewed {
            entries: mine.clone(),
            before: documents_of(folio.state()),
        });
    }
    let (entries, before) = bring_together(base, mine, theirs, true, choose)?;
    Ok(Reviewed { entries, before })
}

/// The folio at the end of a review, without the pictures that nothing shows: those that only
/// theirs has, and those that one of the two took away.
pub fn without_unused(
    entries: &Entries,
    [base, mine, theirs]: [&Entries; 3],
) -> io::Result<Entries> {
    let mut folio = Folio::open(entries)?;
    let is_used = used_files(&mut folio);
    let mut entries = entries.clone();
    entries.retain(|name, _| {
        let [was, is_mine, is_theirs] = [base, mine, theirs].map(|all| all.contains_key(name));
        let is_kept = match (is_mine, is_theirs) {
            (true, true) => true,
            (false, false) => !was,
            (true, false) => !was,
            (false, true) => false,
        };
        !name.starts_with(ASSETS) || name == ASSETS || is_kept || is_used(name)
    });
    Ok(entries)
}

fn documents_of(state: &State) -> BTreeMap<String, String> {
    let texts = state.texts.iter();
    let texts = texts.filter(|(key, _)| !key.starts_with(TRACKED));
    texts
        .map(|(key, text)| (key.clone(), text.to_string()))
        .collect()
}

fn bring_together(
    base: &Entries,
    mine: &Entries,
    theirs: &Entries,
    is_review: bool,
    choose: &mut Choose<'_>,
) -> io::Result<(Entries, BTreeMap<String, String>)> {
    let (mine, theirs) = same_new_parts(base, mine, theirs, choose)?;
    let mut folio = Folio::open(&with_common(base, &mine, &theirs)?)?;
    let start = folio.state().clone();
    let new = new_sheets(base, &mine, &theirs)?;
    if !new.is_empty() {
        let mut files = folio.tabs()?;
        files.extend(new);
        folio.book.follow_files(files).map_err(invalid)?;
        folio.state.sheets = folio.book.now();
        folio.list_sheets();
    }
    let mut states = States {
        base: folio.state().clone(),
        mine: start.clone(),
        theirs: start,
        gone: Default::default(),
    };
    for (entries, state) in [(&mine, &mut states.mine), (&theirs, &mut states.theirs)] {
        folio.go_back_to(&states.base);
        folio.take_entries(entries)?;
        *state = folio.state().clone();
    }
    states.bring_sheets_together(&mut folio, is_review, choose)?;
    let before = documents_of(&states.mine);

    folio.go_back_to(&states.mine);
    let mut own = folio.difference(&states.base, &Typed::new());
    folio.go_back_to(&states.theirs);
    let mut other = folio.difference(&states.base, &Typed::new());
    let was = other.clone();
    if is_review {
        states.refuse(&own, &mut other, choose);
        states.refuse_decks(&own, &mut other, choose);
    }
    states.settle(&mut own, &mut other, is_review, choose);

    if other != was {
        folio.go_back_to(&states.base);
        folio.set_author(latest_author(&states.theirs));
        folio.receive(&other);
    }
    let now = folio.state().clone();
    let own = folio.rebase(&states.base, &other, &own, &now);
    folio.set_author(latest_author(&states.mine));
    folio.receive(&own);
    states.keep_used_files(&mut folio, is_review);
    Ok((folio.entries(true)?, before))
}

// Before they come together ----------------------------------------------------------------------

fn text_of(entries: &Entries, name: &str) -> Option<String> {
    match entries.get(name)? {
        Entry::File(bytes) => String::from_utf8(bytes.to_vec()).ok(),
        Entry::Directory => None,
    }
}

fn parts_of(entries: &Entries) -> io::Result<Vec<FolioDocument>> {
    folio_package::Container::parts(entries)
}

fn find<'a>(parts: &'a [FolioDocument], id: &str) -> Option<&'a FolioDocument> {
    parts.iter().find(|part| part.id() == id)
}

/// The folio from before with what both have alike since then in sheets and slides, so that a row
/// or a slide which both have now is there once.
fn with_common(base: &Entries, mine: &Entries, theirs: &Entries) -> io::Result<Entries> {
    let mut entries = base.clone();
    let (own, other) = (parts_of(mine)?, parts_of(theirs)?);
    let mut put = |file: &str, text: String| {
        entries.insert(file.to_owned(), Entry::File(text.into_bytes().into()));
    };
    for part in parts_of(base)? {
        let (Some(own), Some(other)) = (find(&own, part.id()), find(&other, part.id())) else {
            continue;
        };
        let texts = (
            text_of(base, part.file()),
            text_of(mine, own.file()),
            text_of(theirs, other.file()),
        );
        let (Some(was), Some(a), Some(b)) = texts else {
            continue;
        };
        if part.kind() == PartKind::Slides {
            let text = common(&was, &a, &b, |_| false);
            let wrong = |text: &str| Deck::parse(text).check().len();
            if text != was && wrong(&text) <= wrong(&was) {
                put(part.file(), text);
            }
        }
    }
    let tabs = |entries: &Entries| Package::from_entries(entries).map(|package| package.tabs);
    let was = tabs(base)?;
    let files = sheet_core::common(&was, &tabs(mine)?, &tabs(theirs)?);
    for (file, was) in files.into_iter().zip(&was) {
        if file.text != was.text {
            put(&file.file, file.text);
        }
    }
    Ok(entries)
}

/// The sheets that both have and that were not there before. They are the same in both.
fn new_sheets(
    base: &Entries,
    mine: &Entries,
    theirs: &Entries,
) -> io::Result<Vec<sheet_format::TabFile>> {
    let (known, other) = (parts_of(base)?, parts_of(theirs)?);
    let mut tabs = Package::from_entries(mine)?.tabs;
    tabs.retain(|tab| find(&known, &tab.id).is_none() && find(&other, &tab.id).is_some());
    Ok(tabs)
}

/// A new part that both have by the same identity came from the same place. If it is not the same
/// in both any more, one of them is taken.
fn same_new_parts(
    base: &Entries,
    mine: &Entries,
    theirs: &Entries,
    choose: &mut Choose<'_>,
) -> io::Result<(Entries, Entries)> {
    let (mut mine, mut theirs) = (mine.clone(), theirs.clone());
    let known = parts_of(base)?;
    let (own, other) = (parts_of(&mine)?, parts_of(&theirs)?);
    for part in own.iter().filter(|part| find(&known, part.id()).is_none()) {
        let Some(there) = find(&other, part.id()) else {
            continue;
        };
        let (a, b) = (mine.get(part.file()), theirs.get(there.file()));
        let (Some(a), Some(b)) = (a.cloned(), b.cloned()) else {
            continue;
        };
        if a == b {
            continue;
        }
        let side = choose(Clash {
            part: part.id().to_owned(),
            what: "part",
            place: part.name().to_owned(),
            base: None,
            mine: Some(part.name().to_owned()),
            theirs: Some(there.name().to_owned()),
            is_alone: false,
        });
        match side {
            Side::Mine => theirs.insert(there.file().to_owned(), a),
            Side::Theirs => mine.insert(part.file().to_owned(), b),
        };
    }
    Ok((mine, theirs))
}

fn latest_author(state: &State) -> Option<Author> {
    let authors = state.authors.values();
    let spans = authors.flat_map(|authors| authors.added().into_iter().chain(authors.removed()));
    let all = spans.map(|span| span.author);
    all.max_by_key(Author::time)
}

// What both changed ------------------------------------------------------------------------------

impl States {
    /// Leaves the same sheets in all three, and what shows something of them says what they have.
    fn bring_sheets_together(
        &mut self,
        folio: &mut Folio,
        is_review: bool,
        choose: &mut Choose<'_>,
    ) -> io::Result<()> {
        let states = [&self.base, &self.mine, &self.theirs].map(|state| state.sheets.clone());
        let [base, mine, theirs] = &states;
        let book = &mut folio.book;
        let together = book.bring_together(base, mine, theirs, is_review, choose);
        together.map_err(invalid)?;
        let sheets = folio.book.now();
        let known = self.base.parts();
        self.gone = [&self.mine, &self.theirs].map(|state| {
            let there = state.parts();
            let gone = known.iter().map(FolioDocument::id);
            let gone = gone.filter(|id| find(&there, id).is_none());
            gone.map(str::to_owned).collect()
        });
        if states
            .iter()
            .all(|state| folio.book.difference(state).is_empty())
        {
            return Ok(());
        }
        for state in [&mut self.base, &mut self.mine, &mut self.theirs] {
            folio.go_back_to(state);
            let mut follower = Follower::default();
            follower.watch(folio);
            folio.book.go_back_to(&sheets);
            folio.state.sheets = sheets.clone();
            folio.list_sheets();
            let change = follower.change(folio);
            folio.receive(&change);
            *state = folio.state().clone();
        }
        Ok(())
    }

    fn settle(
        &self,
        own: &mut Change,
        other: &mut Change,
        is_review: bool,
        choose: &mut Choose<'_>,
    ) {
        for (change, gone) in [&mut *own, &mut *other].into_iter().zip(&self.gone) {
            // A sheet that stays after all keeps its pages too.
            forget_edits(change, INFO, |edit| {
                said(edit).is_some_and(|(at, _)| at.len() > 3 && gone.contains(&at[2]))
            });
        }
        self.settle_parts(own, other, choose);
        self.settle_jsons(own, other, choose);
        self.settle_texts(own, other, is_review, choose);
        for (id, part) in &mut own.decks {
            if let (PartOfDeck::Change(own), Some(PartOfDeck::Change(other))) =
                (part, other.decks.get_mut(id))
                && let [Some(base), Some(mine), Some(theirs)] =
                    [&self.base, &self.mine, &self.theirs].map(|state| state.decks.get(id))
            {
                let mut choose = |clash| {
                    choose(Clash {
                        part: id.clone(),
                        ..clash
                    })
                };
                [*own, *other] = base.settle(mine, theirs, is_review, &mut choose);
            }
        }
        for (id, own) in &mut own.threads {
            if let Some(other) = other.threads.get_mut(id) {
                self.settle_threads(id, own, other, choose);
            }
        }
        self.settle_files(own, other, choose);
    }

    /// A part that one deleted, while the other did something in it.
    fn settle_parts(&self, own: &mut Change, other: &mut Change, choose: &mut Choose<'_>) {
        for part in self.base.parts() {
            let id = part.id();
            let is_there = |state: &State| find(&state.parts(), id).is_some();
            let (by, less, more) = match (is_there(&self.mine), is_there(&self.theirs)) {
                (false, true) => (Side::Mine, &mut *own, &mut *other),
                (true, false) => (Side::Theirs, &mut *other, &mut *own),
                _ => continue,
            };
            let is_changed = more.texts.contains_key(id)
                || more.decks.contains_key(id)
                || more.threads.contains_key(id)
                || edits_of(more, INFO).any(|edit| is_of_part(edit, id));
            if part.kind() == PartKind::Sheet || !is_changed {
                continue;
            }
            let name = |state: &State| {
                let parts = state.parts();
                find(&parts, id).map(|part| part.name().to_owned())
            };
            let side = choose(Clash {
                part: id.to_owned(),
                what: "part",
                place: part.name().to_owned(),
                base: Some(part.name().to_owned()),
                mine: name(&self.mine),
                theirs: name(&self.theirs),
                is_alone: false,
            });
            // What is deleted takes with it what was done in it.
            let loser = if side == by { more } else { less };
            forget_edits(loser, INFO, |edit| is_of_part(edit, id));
            if side == by {
                loser.texts.remove(id);
                loser.decks.remove(id);
                loser.threads.remove(id);
            }
        }
    }

    /// A file of fields that one took away, and the other one changed.
    fn settle_gone_files(&self, own: &mut Change, other: &mut Change, choose: &mut Choose<'_>) {
        let is_gone = |change: &Change, name: &String| {
            matches!(change.jsons.get(name), Some(JsonChange::Gone))
        };
        for name in jsons_of([own, other]) {
            let is_both = own.jsons.contains_key(&name) && other.jsons.contains_key(&name);
            if !is_both || is_gone(own, &name) == is_gone(other, &name) {
                continue;
            }
            let value = |state: &State| Some(value_text(state.json(&name)?.value()));
            let side = choose(Clash {
                part: String::new(),
                what: "file",
                place: name.clone(),
                base: value(&self.base),
                mine: value(&self.mine),
                theirs: value(&self.theirs),
                is_alone: false,
            });
            match side {
                Side::Mine => other.jsons.remove(&name),
                Side::Theirs => own.jsons.remove(&name),
            };
        }
    }

    /// The names and the pages of the parts, and the fields.
    fn settle_jsons(&self, own: &mut Change, other: &mut Change, choose: &mut Choose<'_>) {
        self.settle_gone_files(own, other, choose);
        for name in &jsons_of([own, other]) {
            let mut paths: Vec<Vec<String>> = Vec::new();
            for edit in edits_of(own, name) {
                for there in edits_of(other, name) {
                    let (Some((a, one)), Some((b, two))) = (said(edit), said(there)) else {
                        continue;
                    };
                    if one == two && a == b || !(a.starts_with(b) || b.starts_with(a)) {
                        continue;
                    }
                    let path = if a.len() < b.len() { a } else { b }.to_vec();
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
            }
            for path in paths {
                let last = path.last().map_or("", String::as_str);
                let is_file = name == INFO && last == "file";
                let side = match is_file {
                    // It goes with the name.
                    true => {
                        let mut name_of = path.clone();
                        *name_of.last_mut().expect("it has one") = "name".into();
                        let is_left = edits_of(own, name).any(|edit| {
                            said(edit).is_some_and(|(there, _)| there == name_of.as_slice())
                        });
                        if is_left { Side::Mine } else { Side::Theirs }
                    }
                    false => {
                        let value = |state: &State| {
                            let value = state.json(name)?.value().clone();
                            value_at(&value, &path).map(value_text)
                        };
                        let id = path.get(2).filter(|_| name == INFO && path.len() > 2);
                        let parts = self.base.parts();
                        let part = id.and_then(|id| find(&parts, id));
                        choose(Clash {
                            part: id.cloned().unwrap_or_default(),
                            what: if name == INFO { "part" } else { "field" },
                            place: match part {
                                Some(part) if last == "name" => part.name().to_owned(),
                                Some(part) => format!("{}, {last}", part.name()),
                                None => field_of(name, last),
                            },
                            base: value(&self.base),
                            mine: value(&self.mine),
                            theirs: value(&self.theirs),
                            is_alone: false,
                        })
                    }
                };
                let loser = match side {
                    Side::Mine => &mut *other,
                    Side::Theirs => &mut *own,
                };
                forget_edits(loser, name, |edit| {
                    said(edit).is_some_and(|(at, _)| at.starts_with(&path) || path.starts_with(at))
                });
            }
        }
    }

    fn settle_texts(
        &self,
        own: &mut Change,
        other: &mut Change,
        is_review: bool,
        choose: &mut Choose<'_>,
    ) {
        let states = [&self.base, &self.mine, &self.theirs];
        // Else whoever reviews them sees them in the document.
        let is_tracked = states
            .iter()
            .any(|state| state.json(TRACKED_INFO).is_some());
        let is_review = is_review && is_tracked;
        let keys: Vec<String> = other.texts.keys().cloned().collect();
        for key in keys {
            let is_edit =
                |change: &Change| matches!(change.texts.get(&key), Some(TextChange::Edit(_)));
            if !is_edit(other) || !is_review && !is_edit(own) {
                continue;
            }
            let [Some(base), Some(mine), Some(theirs)] =
                states.map(|state| state.texts.get(&key).cloned())
            else {
                continue;
            };
            let texts = [&base, &mine, &theirs].map(ToString::to_string);
            let is_earlier = key.starts_with(TRACKED);
            let mut ask = |line: Line| match is_earlier {
                // The version that changes are shown against is nobody's text.
                true => Side::Mine,
                false => choose(Clash {
                    part: key.clone(),
                    what: line.what(),
                    place: line_place(line.at),
                    base: line.base,
                    mine: line.mine,
                    theirs: line.theirs,
                    is_alone: line.is_alone,
                }),
            };
            let Some((a, b)) = settle(&texts[0], &texts[1], &texts[2], is_review, &mut ask) else {
                continue;
            };
            for (change, text) in [(&mut *own, a), (&mut *other, b)] {
                let edits = between(&base, &text.as_str().into(), Vec::new());
                match edits.is_empty() {
                    true => drop(change.texts.remove(&key)),
                    false => drop(change.texts.insert(key.clone(), TextChange::Edit(edits))),
                }
            }
        }
    }

    fn settle_threads(
        &self,
        id: &str,
        own: &mut ThreadsChange,
        other: &mut ThreadsChange,
        choose: &mut Choose<'_>,
    ) {
        let base = self.base.threads(id);
        let mut ask = |thread: &CommentThread, texts: [Option<String>; 3]| {
            let [base, mine, theirs] = texts;
            let quote = thread.anchor.quote.trim();
            choose(Clash {
                part: id.to_owned(),
                what: "comment",
                place: match quote.is_empty() {
                    true => find(&self.base.parts(), id)
                        .map_or(String::new(), |part| part.name().to_owned()),
                    false => format!("“{quote}”"),
                },
                base,
                mine,
                theirs,
                is_alone: false,
            })
        };
        let said = |state: &State, of: &str| {
            let threads = state.threads(id);
            let thread = threads.iter().find(|thread| thread.id == of)?;
            let texts = thread.comments.iter().map(|one| one.text.as_str());
            Some(texts.collect::<Vec<_>>().join("\n"))
        };
        for thread in base.iter() {
            let of = thread.id.as_str();
            let gone = [&*own, &*other].map(|change| change.gone.iter().any(|gone| gone == of));
            let index =
                [&*own, &*other].map(|change| change.threads.iter().position(|one| one.id == of));
            let is_clash = gone[0] && index[1].is_some() || gone[1] && index[0].is_some();
            if is_clash {
                let texts = [&self.base, &self.mine, &self.theirs].map(|state| said(state, of));
                let loser = match ask(thread, texts) {
                    Side::Mine => &mut *other,
                    Side::Theirs => &mut *own,
                };
                loser.gone.retain(|gone| gone != of);
                loser.threads.retain(|one| one.id != of);
                continue;
            }
            let [Some(a), Some(b)] = index else {
                continue;
            };
            let (a, b) = (&mut own.threads[a], &mut other.threads[b]);
            for comment in &thread.comments {
                let of = |comments: &[Comment], gone: &[String]| {
                    let there = comments.iter().find(|one| one.id == comment.id);
                    let is_gone = gone.contains(&comment.id);
                    match there {
                        Some(there) => Some(Some(there.text.clone())),
                        None => is_gone.then_some(None),
                    }
                };
                let both = (of(&a.comments, &a.gone), of(&b.comments, &b.gone));
                let (Some(mine), Some(theirs)) = both else {
                    continue;
                };
                if mine == theirs {
                    continue;
                }
                let loser = match ask(thread, [Some(comment.text.clone()), mine, theirs]) {
                    Side::Mine => &mut *b,
                    Side::Theirs => &mut *a,
                };
                loser.comments.retain(|one| one.id != comment.id);
                loser.gone.retain(|gone| *gone != comment.id);
            }
        }
    }

    /// Pictures and other files. Two new ones with the same name are both kept, one with another
    /// name.
    fn settle_files(&self, own: &mut Change, other: &mut Change, choose: &mut Choose<'_>) {
        let names: Vec<String> = own.blobs.keys().cloned().collect();
        for name in names {
            let (mine, Some(theirs)) = (&own.blobs[&name], other.blobs.get(&name)) else {
                continue;
            };
            let was = self.base.blobs.get(&name);
            let is_kept_twice = was.is_none() && name.starts_with(ASSETS);
            if mine == theirs || is_kept_twice || !is_own(&name) {
                continue;
            }
            let text = |blob: Option<&Blob>| blob.map(blob_text);
            let side = choose(Clash {
                part: String::new(),
                what: "file",
                place: name.clone(),
                base: text(was),
                mine: text(mine.as_ref()),
                theirs: text(theirs.as_ref()),
                is_alone: false,
            });
            match side {
                Side::Mine => other.blobs.remove(&name),
                Side::Theirs => own.blobs.remove(&name),
            };
        }
    }

    /// One can take a picture away while the other puts it somewhere else too. In a review all of
    /// them stay.
    fn keep_used_files(&self, folio: &mut Folio, is_review: bool) {
        let state = folio.state();
        let states = [&self.base, &self.mine, &self.theirs];
        let gone = states[..if is_review { 3 } else { 1 }]
            .iter()
            .flat_map(|state| &state.blobs)
            .filter(|(name, _)| name.starts_with(ASSETS) && !state.blobs.contains_key(*name));
        let mut gone: BTreeMap<String, Blob> = gone
            .map(|(name, blob)| (name.clone(), blob.clone()))
            .collect();
        if gone.is_empty() {
            return;
        }
        if !is_review {
            let is_used = used_files(folio);
            gone.retain(|name, _| is_used(name));
        }
        // A new one can have the name of one that is gone, in other capitals.
        let blobs = &mut folio.state.blobs;
        let mut names: BTreeSet<String> = blobs.keys().map(|name| case_key(name)).collect();
        gone.retain(|name, _| names.insert(case_key(name)));
        blobs.extend(gone);
    }
}

fn blob_text(blob: &Blob) -> String {
    format!("{} bytes, {}", blob.size, &blob.hash[..8])
}

/// Which pictures the documents, the slides and the sheets show.
fn used_files(folio: &mut Folio) -> impl Fn(&str) -> bool + use<> {
    let state = folio.state();
    let mut used: BTreeSet<String> = BTreeSet::new();
    for (key, text) in &state.texts {
        if !key.starts_with(TRACKED) {
            used.extend(asset_references(&parse(&text.to_string())));
        }
    }
    // A deck and a sheet say a picture by its path.
    let mut others: Vec<String> = state.decks.values().map(|deck| deck.text()).collect();
    others.extend(folio.book.files().into_iter().flatten().map(|tab| tab.text));
    move |name| used.contains(name) || others.iter().any(|text| text.contains(name))
}

/// The list of the parts, and then the settings and the files of fields that these change.
fn jsons_of(changes: [&Change; 2]) -> Vec<String> {
    let names = changes.into_iter().flat_map(|change| change.jsons.keys());
    let fields: BTreeSet<&String> = names.filter(|name| Fields::is_entry(name)).collect();
    let info = std::iter::once(INFO.to_owned());
    info.chain(fields.into_iter().cloned()).collect()
}

fn edits_of<'a>(change: &'a Change, name: &str) -> impl Iterator<Item = &'a JsonEdit> {
    let edits = match change.jsons.get(name) {
        Some(JsonChange::Do(edits)) => edits.as_slice(),
        _ => &[],
    };
    edits.iter()
}

fn forget_edits(change: &mut Change, name: &str, is_lost: impl Fn(&JsonEdit) -> bool) {
    if let Some(JsonChange::Do(edits)) = change.jsons.get_mut(name) {
        edits.retain(|edit| !is_lost(edit));
        if edits.is_empty() {
            change.jsons.remove(name);
        }
    }
}

/// Where an edit puts a value, or takes one away.
fn said(edit: &JsonEdit) -> Option<(&[String], Option<&Value>)> {
    match edit {
        JsonEdit::Set { at, value, .. } => Some((at, Some(value))),
        JsonEdit::Remove { at } => Some((at, None)),
        JsonEdit::Order { .. } => None,
    }
}

fn is_of_part(edit: &JsonEdit, id: &str) -> bool {
    said(edit).is_some_and(|(at, _)| at.len() > 2 && at[1] == "parts" && at[2] == id)
}

fn value_at<'a>(value: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(value, |value, key| match value {
        Value::Object(members) => members.get(key),
        Value::Array(list) => list.iter().find(|one| one["id"].as_str() == Some(key)),
        _ => None,
    })
}

/// What a field or a member says, for a person.
fn value_text(value: &Value) -> String {
    let said = match value {
        Value::Object(members) => members.get("value").filter(|value| !value.is_null()),
        _ => None,
    };
    match said.unwrap_or(value) {
        Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}

/// Whether somebody put the file there. What the sheets gave the last time follows from them.
fn is_own(name: &str) -> bool {
    !name.starts_with(TRACKED) && !name.starts_with(RESULTS)
}

fn line_place(at: usize) -> String {
    format!("Line {}", at + 1)
}

// What each side did -----------------------------------------------------------------------------

/// What somebody did in a folio, part by part in the order of the later one, and first what is of
/// none of them.
fn differences(from: &Entries, to: &Entries) -> io::Result<Vec<Difference>> {
    if from == to {
        return Ok(Vec::new());
    }
    let mut folio = Folio::open(from)?;
    let old = folio.state().clone();
    folio.take_entries(to)?;
    let new = folio.state().clone();
    let mut all: Vec<Difference> = Vec::new();
    let mut add = |part: &str, what, place: &str, before: Option<String>, after: Option<String>| {
        all.push(Difference {
            part: part.to_owned(),
            what,
            place: place.to_owned(),
            done: done(&before, &after),
            before,
            after,
        });
    };

    let members = |state: &State| {
        let mut members = serde_json::Map::new();
        for (entry, json) in state
            .jsons
            .iter()
            .filter(|(name, _)| Fields::is_entry(name))
        {
            for (name, value) in json.value().as_object().into_iter().flatten() {
                members.insert(field_of(entry, name), value.clone());
            }
        }
        members
    };
    let (was, is) = (members(&old), members(&new));
    for (name, value) in &is {
        if was.get(name) != Some(value) {
            let before = was.get(name).map(value_text);
            add("", "field", name, before, Some(value_text(value)));
        }
    }
    for (name, value) in was.iter().filter(|(name, _)| !is.contains_key(*name)) {
        add("", "field", name, Some(value_text(value)), None);
    }
    for (name, blob) in new.blobs.iter().filter(|(name, _)| is_own(name)) {
        if old.blobs.get(name) != Some(blob) {
            add(
                "",
                "file",
                name,
                old.blobs.get(name).map(blob_text),
                Some(blob_text(blob)),
            );
        }
    }
    for (name, blob) in old.blobs.iter().filter(|(name, _)| is_own(name)) {
        if !new.blobs.contains_key(name) {
            add("", "file", name, Some(blob_text(blob)), None);
        }
    }

    let (was, is) = (old.parts(), new.parts());
    for part in was.iter().filter(|part| find(&is, part.id()).is_none()) {
        let name = part.name();
        add(part.id(), "part", name, Some(name.to_owned()), None);
    }
    let packages = (Package::from_entries(from)?, Package::from_entries(to)?);
    let sheets = match packages.0.tabs == packages.1.tabs {
        true => Vec::new(),
        false => compare(&packages.0, &packages.1, None),
    };
    for part in &is {
        let (id, name) = (part.id(), part.name());
        let mut add = |what, place: String, done, before, after| {
            all.push(Difference {
                part: id.to_owned(),
                what,
                place,
                done,
                before,
                after,
            });
        };
        let Some(before) = find(&was, id) else {
            add(
                "part",
                name.to_owned(),
                Done::Added,
                None,
                Some(name.to_owned()),
            );
            continue;
        };
        if before.name() != name {
            let (old, new) = (before.name().to_owned(), name.to_owned());
            add("part", name.to_owned(), Done::Changed, Some(old), Some(new));
        }
        if (before.pages(), before.cover()) != (part.pages(), part.cover()) {
            add("pages", name.to_owned(), Done::Changed, None, None);
        }
        for (before, after) in comments_between(&old, &new, id, &packages) {
            add(
                "comment",
                name.to_owned(),
                done(&before, &after),
                before,
                after,
            );
        }
        match part.kind() {
            PartKind::Document => {
                let texts = [&old, &new].map(|state| state.text(id).unwrap_or_default());
                for (done, at, before, after) in lines_between(&texts[0], &texts[1]) {
                    add("words", line_place(at), done, before, after);
                }
            }
            PartKind::Slides => {
                if let (Some(old), Some(new)) = (old.deck(id), new.deck(id)) {
                    for one in old.differences(new) {
                        add(one.what, one.place, one.done, one.before, one.after);
                    }
                }
            }
            PartKind::Sheet => {
                let tab = folio.book().doc().tabs.iter().find(|tab| tab.id == id);
                let has = |name: &str| {
                    tab.is_some_and(|tab| tab.sections().any(|section| section.name == *name))
                };
                let of = |spot: &Spot| match spot {
                    Spot::Sheet(file) | Spot::Text(file, ..) => **file == *part.file(),
                    Spot::Cells(section, _) => has(section),
                };
                for change in sheets.iter().filter(|one| !one.follows && of(&one.spot)) {
                    if let Some((what, place, before, after)) = in_sheet(name, change) {
                        add(what, place, done(&before, &after), before, after);
                    }
                }
            }
            PartKind::Other => {}
        }
    }
    Ok(all)
}

fn done(before: &Option<String>, after: &Option<String>) -> Done {
    match (before, after) {
        (None, Some(_)) => Done::Added,
        (Some(_), None) => Done::Deleted,
        _ => Done::Changed,
    }
}

/// What each thread of comments of a part says in both, where that is not the same.
fn comments_between(
    old: &State,
    new: &State,
    id: &str,
    packages: &(Package, Package),
) -> Vec<(Option<String>, Option<String>)> {
    let all = |state: &State, package: &Package| {
        let mut all: Vec<(String, String, bool)> = Vec::new();
        let words = |texts: Vec<&str>| texts.join("\n");
        for thread in state.threads(id).iter() {
            let texts = thread.comments.iter().map(|one| one.text.as_str());
            all.push((thread.id.clone(), words(texts.collect()), thread.resolved));
        }
        let tab = package.tabs.iter().find(|tab| tab.id == id);
        for thread in tab.into_iter().flat_map(|tab| &tab.comments) {
            let texts = thread.comments.iter().map(|one| one.text.as_str());
            all.push((thread.id.clone(), words(texts.collect()), thread.resolved));
        }
        all
    };
    let (was, is) = (all(old, &packages.0), all(new, &packages.1));
    let mut found = Vec::new();
    for one in &was {
        match is.iter().find(|there| there.0 == one.0) {
            Some(there) if there == one => {}
            Some(there) => found.push((Some(one.1.clone()), Some(there.1.clone()))),
            None => found.push((Some(one.1.clone()), None)),
        }
    }
    let is_new = |one: &&(String, String, bool)| was.iter().all(|there| there.0 != one.0);
    found.extend(
        is.iter()
            .filter(is_new)
            .map(|one| (None, Some(one.1.clone()))),
    );
    found
}

type InSheet = (&'static str, String, Option<String>, Option<String>);

fn in_sheet(sheet: &str, change: &sheet_core::Change) -> Option<InSheet> {
    let what = match change.part {
        // The list of parts says it.
        Changed::Sheet => return None,
        Changed::Section | Changed::Place => "section",
        Changed::Rows(_) => "row",
        Changed::Columns(_) | Changed::Column => "column",
        Changed::Cell | Changed::Result | Changed::Records => "cell",
        Changed::Formula => "formula",
        Changed::Question => "question",
        Changed::Name => "name",
        Changed::Check => "check",
        Changed::Text => "words",
        Changed::Look => "look",
        Changed::More(_) => "more",
    };
    let place = match &change.spot {
        Spot::Cells(section, cells) => format!("{}!{cells}", sheet_core::quote(section)),
        Spot::Sheet(_) | Spot::Text(..) => sheet.to_owned(),
    };
    if let Changed::More(count) = change.part {
        return Some((what, place, None, Some(count.to_string())));
    }
    let (before, after) = match &change.formulas {
        Some((before, after)) => {
            let or = |formula: &String, shown: &String| match formula.is_empty() {
                true => shown.clone(),
                false => formula.clone(),
            };
            (or(before, &change.before), or(after, &change.after))
        }
        None => (change.before.clone(), change.after.clone()),
    };
    let said = |text: String| (!text.is_empty()).then_some(text);
    Some((what, place, said(before), said(after)))
}
