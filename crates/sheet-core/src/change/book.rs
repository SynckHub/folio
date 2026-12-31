//! What an application does with changes.

use std::sync::Arc;

use super::{BookChange, BookState, respell::Moved};
use crate::{
    book::{Book, Moment, Result},
    doc::Doc,
    watch::Watched,
    words::At,
};

impl Book {
    /// The state as it is now.
    pub fn now(&self) -> BookState {
        BookState(self.step(""))
    }

    /// Whether it is as it was then, and nothing was done since.
    pub fn is_at(&self, state: &BookState) -> bool {
        self.state == state.0.state
    }

    /// Goes back to a state of this book. The steps to undo stay as they are, and so do the
    /// places that are watched.
    pub fn go_back_to(&mut self, state: &BookState) {
        let of = Arc::clone(&self.doc);
        let keys = |doc: &Doc| -> Vec<u64> { doc.watches.iter().map(|(key, _)| *key).collect() };
        let (now, then) = (keys(&of), keys(state.doc()));
        if now == then {
            self.go_to(state.0.clone());
            return;
        }
        let since = of.watches.iter().filter(|(key, _)| !then.contains(key));
        let since = since.map(|(key, watched)| {
            let place = match watched {
                Watched::Item(_) => self.watched(*key),
                Watched::Section(_) => None,
            };
            (*key, *watched, place)
        });
        let since: Vec<(u64, Watched, Option<String>)> = since.collect();
        self.go_to(state.0.clone());
        for key in then.iter().filter(|key| !now.contains(key)) {
            self.unwatch(*key);
        }
        let moved = Moved::new((*of).clone(), (*self.doc).clone());
        for (key, watched, place) in since {
            match (watched, place) {
                (Watched::Section(_), _) => self.doc_mut().watches.push((key, watched)),
                (Watched::Item(_), Some(place)) => {
                    let place = moved.formula(&place, At::Cell(0));
                    self.watch_as(key, &place);
                }
                (Watched::Item(_), None) => {}
            }
        }
    }

    /// What was done from a state until now, against that state.
    pub fn difference(&mut self, before: &BookState) -> BookChange {
        self.settle();
        let now = self.step("");
        self.between(&before.0, &now)
    }

    /// Takes what somebody else did. The book has exactly the state that the change is against,
    /// or nothing happens. It is no step to undo.
    pub fn receive(&mut self, change: &BookChange) -> Result<()> {
        if change.is_empty() {
            return Ok(());
        }
        if change.is_too_large() {
            return Err("the change is about too many cells".into());
        }
        self.settle();
        let before = self.step("");
        self.take_in(change)?;
        self.end_steps(&before);
        Ok(())
    }

    /// The same, as a part of what is done here.
    pub(crate) fn take_in(&mut self, change: &BookChange) -> Result<()> {
        if change.is_empty() {
            return Ok(());
        }
        self.settle();
        let before = self.step("");
        let typing = self.typing;
        self.base = Some(before.clone());
        let counters = self.doc.counters.clone();
        self.receives = true;
        let result = self.apply(&change.of(&counters));
        self.receives = false;
        let base = self.base.take().unwrap_or_else(|| before.clone());
        if result.is_err() {
            self.go_to(before);
            self.typing = typing;
            return result;
        }
        self.finish(&base);
        self.states += 1;
        self.state = self.states;
        // Someone goes on in their text, unless it stands elsewhere now.
        self.typing = typing.filter(|_| !change.has_structure());
        Ok(())
    }

    /// Does again what was done from a state until now, as everybody else gets it. So the one who
    /// did it has exactly what they have, and goes on from there.
    pub fn at_once(&mut self, before: &BookState, change: &BookChange) -> Result<()> {
        if change.is_plain() {
            return Ok(());
        }
        let now = self.step("");
        let typing = self.typing;
        self.go_back_to(before);
        let result = self.take_in(change);
        if result.is_err() {
            self.go_to(now);
        }
        self.typing = typing;
        result
    }

    fn apply(&mut self, change: &BookChange) -> Result<()> {
        let bases = self.bases(change);
        if change.has_structure() {
            self.apply_structure(change)?;
            self.define_names();
        }
        // What waits to be read again comes before what is new.
        let again = std::mem::take(&mut self.again);
        self.type_again(again);
        self.apply_names(change, &bases)?;
        self.apply_facts(&change.sections)?;
        self.apply_lists(change, &bases)?;
        self.apply_lines(&change.sections)?;
        self.apply_cells(&change.sections)?;
        self.apply_threads(&change.threads);
        Ok(())
    }

    /// Whether it works out results. One that does not is a copy of what others have: it takes
    /// changes and moves them, and nobody edits it.
    pub fn set_calculates(&mut self, calculates: bool) {
        let starts = calculates && !self.calculates;
        self.calculates = calculates;
        if starts {
            self.recalculate();
        }
    }

    /// Calculates as at one moment, now and from here on, or again as here and now.
    pub fn set_moment(&mut self, moment: Option<Moment>) -> Result<()> {
        if self.moment == moment {
            return Ok(());
        }
        if let Some(moment) = &moment
            && !ironcalc_base::get_all_timezones().contains(&moment.zone)
        {
            return Err(format!("no time zone is called {}", moment.zone));
        }
        self.moment = moment;
        self.recalculate();
        Ok(())
    }
}
