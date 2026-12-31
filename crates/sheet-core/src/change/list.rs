//! Changes of a list in which each entry stays the same one when the others change: names,
//! rules, checks, charts and so on.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Entry, Items, Local};
use crate::doc::Item;

/// Entries that were there are called by their place in the list before, from 0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ListChange {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub put: Vec<Put>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Put {
    /// Which one it was, if it is not new.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
    /// What it says, if that is new.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<Entry>,
    /// Its place, if it is new or moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<After>,
    #[serde(skip)]
    pub key: Local<Item>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum After {
    /// Before all others.
    Nothing,
    Old(u32),
    /// The one that is put so many places before in the change.
    Put(u32),
}

type Entries<'a> = &'a [(Item, Entry)];

impl ListChange {
    pub fn is_empty(&self) -> bool {
        self.gone.is_empty() && self.put.is_empty()
    }

    /// `base` has the keys that places are counted in.
    pub fn between(base: &Items, old: Entries, new: Entries) -> Self {
        // Which of the old ones each new one is: by its key, or by what it says.
        let mut taken = vec![false; old.len()];
        let mut of: Vec<Option<usize>> = vec![None; new.len()];
        let same_key = |a: &(Item, Entry), b: &(Item, Entry)| a.0 == b.0;
        let same_words = |a: &(Item, Entry), b: &(Item, Entry)| a.1 == b.1;
        for is_same in [&same_key as &dyn Fn(&_, &_) -> bool, &same_words] {
            for (one, of) in new.iter().zip(&mut of) {
                if of.is_none() {
                    let mut there = (0..old.len()).filter(|index| !taken[*index]);
                    *of = there.find(|index| is_same(&old[*index], one));
                    if let Some(index) = *of {
                        taken[index] = true;
                    }
                }
            }
        }
        // One in the place of another is the other with new words.
        for index in 0..new.len() {
            if of[index].is_none() {
                let before = index.checked_sub(1).map(|before| of[before]);
                let place = match before {
                    None => 0,
                    Some(Some(before)) => before + 1,
                    Some(None) => continue,
                };
                if taken.get(place) == Some(&false) {
                    taken[place] = true;
                    of[index] = Some(place);
                }
            }
        }
        let place = |key: Item| {
            base.iter()
                .position(|there| *there == key)
                .map(|p| p as u32)
        };
        let mut change = Self::default();
        for (index, _) in taken.iter().enumerate().filter(|(_, is_taken)| !**is_taken) {
            change.gone.extend(place(old[index].0));
        }
        let stays = in_order(&of);
        let mut puts: HashMap<usize, u32> = HashMap::new();
        for (index, (key, entry)) in new.iter().enumerate() {
            let was = of[index].map(|index| &old[index]);
            let entry = was
                .is_none_or(|(_, was)| was != entry)
                .then(|| entry.clone());
            let after = (!stays[index]).then(|| match index.checked_sub(1) {
                None => After::Nothing,
                Some(before) => match puts.get(&before) {
                    Some(put) => After::Put(*put),
                    None => of[before]
                        .and_then(|before| place(old[before].0))
                        .map_or(After::Nothing, After::Old),
                },
            });
            if entry.is_some() || after.is_some() {
                puts.insert(index, change.put.len() as u32);
                change.put.push(Put {
                    of: was.and_then(|(key, _)| place(*key)),
                    entry,
                    after,
                    key: was.map_or(*key, |(key, _)| *key).into(),
                });
            }
        }
        change
    }

    /// The same for another state, whose keys are `to`. `entry` says each for that state, or
    /// nothing if it has no place there.
    pub fn rebase(
        &self,
        from: &Items,
        to: &Items,
        mut entry: impl FnMut(&Entry) -> Option<Entry>,
    ) -> Self {
        let place = |index: u32| {
            let key = from.get(index as usize)?;
            to.iter().position(|there| there == key).map(|p| p as u32)
        };
        let mut change = Self {
            gone: self.gone.iter().filter_map(|index| place(*index)).collect(),
            put: Vec::new(),
        };
        // Where each one goes, also one that is not put any more.
        let mut puts: Vec<After> = Vec::new();
        for put in &self.put {
            let after = put.after.map(|after| match after {
                After::Nothing => After::Nothing,
                After::Put(index) => {
                    let index = index as usize;
                    puts.get(index).copied().unwrap_or(After::Nothing)
                }
                After::Old(index) => {
                    let mut before = (0..=index).rev();
                    let before = before.find_map(place);
                    before.map_or(After::Nothing, After::Old)
                }
            });
            let of = put.of.map(place);
            let words = put.entry.as_ref().map(&mut entry);
            let is_there = of != Some(None) && words != Some(None);
            puts.push(match (is_there, of.flatten(), after) {
                (true, Some(old), None) => After::Old(old),
                (true, ..) => After::Put(change.put.len() as u32),
                (false, _, after) => after.unwrap_or(After::Nothing),
            });
            if is_there {
                change.put.push(Put {
                    of: of.flatten(),
                    entry: words.flatten(),
                    after,
                    key: put.key.clone(),
                });
            }
        }
        change
    }

    /// Leaves out what one entry says. `count` is how many there were before.
    pub fn refuse(&mut self, count: usize, of: Option<u32>, entry: &Entry) {
        match of {
            Some(_) => {
                let same = self.put.iter_mut().filter(|there| there.of == of);
                same.for_each(|there| there.entry = None);
            }
            None => {
                let items = (0..count as Item).collect();
                *self = self.rebase(&items, &items, |there| {
                    (there != entry).then(|| there.clone())
                });
            }
        }
        let says_nothing = |put: &Put| put.entry.is_none() && put.after.is_none();
        if self.put.iter().all(says_nothing) {
            self.put.clear();
        }
    }

    /// The keys in their new order. `items` are those that there are, and `puts` those of what
    /// was put.
    pub fn order(&self, base: &Items, items: Items, puts: &[Option<Item>]) -> Items {
        let mut order = items;
        for (put, key) in self.put.iter().zip(puts) {
            let (Some(key), Some(after)) = (key, put.after) else {
                continue;
            };
            order.retain(|there| there != key);
            let before = match after {
                After::Nothing => None,
                After::Old(index) => base.get(index as usize),
                After::Put(index) => puts.get(index as usize).and_then(Option::as_ref),
            };
            let before = before.and_then(|key| order.iter().position(|there| there == key));
            let at = match (after, before) {
                (_, Some(before)) => before + 1,
                (After::Nothing, None) => 0,
                (_, None) => order.len(),
            };
            order.insert(at, *key);
        }
        order
    }
}

/// Which entries stay in their order while the others move. A new one never does.
pub(super) fn in_order(of: &[Option<usize>]) -> Vec<bool> {
    let mut best: Vec<(u32, Option<usize>)> = Vec::with_capacity(of.len());
    for (index, was) in of.iter().enumerate() {
        let before = (0..index).filter(|before| was.is_some() && of[*before] < *was);
        let before = before.filter(|before| of[*before].is_some());
        let before = before.max_by_key(|before| best[*before].0);
        let length = before.map_or(0, |before| best[before].0);
        best.push((length + u32::from(was.is_some()), before));
    }
    let mut stays = vec![false; of.len()];
    let mut at = (0..best.len()).max_by_key(|index| best[*index].0);
    while let Some(index) = at {
        stays[index] = of[index].is_some();
        at = best[index].1;
    }
    stays
}
