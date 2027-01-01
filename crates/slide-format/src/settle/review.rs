//! What only one of two people did in a presentation, one thing after the other, for the other one
//! who keeps it or not. What is refused is taken out of the change that it is in, before the two
//! come together.

use std::collections::{HashMap, HashSet};

use folio_format::settle::{Choose, Clash, Side};

use super::{Named, attributes, forget, names, said, together, written};
use crate::{Attributes, Deck, DeckChange, Id, change::Set};

/// What was there, and is as it was in mine, and what they made of it.
fn asked(what: &'static str, place: &str, was: Option<String>, theirs: Option<String>) -> Clash {
    Clash {
        what,
        place: place.to_owned(),
        base: was.clone(),
        mine: was,
        theirs,
        is_alone: true,
        ..Clash::default()
    }
}

impl Deck {
    /// Asks about all that is in `alone`, which is `other` without what both changed, and takes
    /// out of `other` what is refused. The words are not asked here.
    pub(super) fn refuse(
        &self,
        theirs: &Deck,
        alone: &DeckChange,
        other: &mut DeckChange,
        choose: &mut Choose<'_>,
    ) {
        let (was, now) = (names(self), names(theirs));
        let place = |id: &Id| {
            let named = now.get(id).or(was.get(id));
            named.map_or("", |named| named.place.as_str())
        };
        let text = |of: &HashMap<Id, Named>, id: &Id| of.get(id).map(|named| named.text.clone());
        let what = |id: &Id| now.get(id).or(was.get(id)).map_or("object", |of| of.what);
        let number = |of: &HashMap<Id, Named>, id: &Id| of.get(id).map(|of| of.number.to_string());

        // What is new goes with all that they put in it.
        let mut refused: HashSet<Id> = HashSet::new();
        for put in alone.put.iter().filter(|put| put.text.is_some()) {
            let is_refused = refused.contains(&put.of) || {
                let clash = asked(what(&put.id), place(&put.id), None, text(&now, &put.id));
                choose(clash) == Side::Mine
            };
            if is_refused {
                refused.insert(put.id);
                refused.extend(&put.ids);
            }
        }
        let mut stay: HashSet<Id> = HashSet::new();
        for put in alone.put.iter().filter(|put| put.text.is_none()) {
            if refused.contains(&put.of) {
                continue;
            }
            let (from, to) = (number(&was, &put.id), number(&now, &put.id));
            if choose(asked("order", place(&put.id), from, to)) == Side::Mine {
                stay.insert(put.id);
            }
        }
        other.put.retain(|put| {
            let is_new = put.text.is_some() && refused.contains(&put.id);
            !(is_new || refused.contains(&put.of) || put.text.is_none() && stay.contains(&put.id))
        });
        for gone in &alone.gone {
            let clash = asked(what(&gone.id), place(&gone.id), text(&was, &gone.id), None);
            if choose(clash) == Side::Mine {
                other.gone.retain(|there| there.id != gone.id);
            }
        }

        let [base, their] = [self, theirs].map(attributes);
        for set in &alone.set {
            self.refuse_set(set, place(&set.id), [&base, &their], other, choose);
        }
        let is_empty =
            |set: &Set| set.words.is_empty() && set.less.is_empty() && set.head.is_none();
        other.set.retain(|set| !is_empty(set));
        other.forget_groups();
    }

    fn refuse_set(
        &self,
        set: &Set,
        place: &str,
        [base, theirs]: [&HashMap<Id, &Attributes>; 2],
        other: &mut DeckChange,
        choose: &mut Choose<'_>,
    ) {
        let words = said(set);
        let said: HashSet<&str> = words.keys().map(String::as_str).collect();
        for (what, names) in together(&said) {
            let strs: Vec<&str> = names.iter().map(String::as_str).collect();
            let value = |of: &HashMap<Id, &Attributes>| written(of.get(&set.id), &strs);
            if choose(asked(what, place, value(base), value(theirs))) == Side::Mine {
                forget(other, set.id, &names);
            }
        }
        if let Some(head) = &set.head {
            let clash = asked("object", place, Some(place.to_owned()), Some(head.clone()));
            if choose(clash) == Side::Mine {
                let sets = other.set.iter_mut().filter(|there| there.id == set.id);
                sets.for_each(|there| there.head = None);
            }
        }
    }
}
