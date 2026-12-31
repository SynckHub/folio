//! What lies on the cells of a grid: charts, pictures, texts and lines. Their place and the cells
//! that they show follow every edit, as those of formulas do. The charts of a section of their own
//! are the same, but they stand side by side and have no place in cells.

use sheet_format::{Area, Cells, place, set_place};
use slide_format::{Kind as Of, Thing};

use crate::{
    book::{Book, Result},
    doc::{Id, Item, Section},
    formula::{Piece, pieces},
    over::beside,
    watch::GONE,
    words::{At, Words, area_of, fixed, unfixed},
};

/// One on the cells of a grid, as the book keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// The cells that it lies on, or where a line starts. It is also its key.
    pub at: Item,
    /// Where a line ends.
    pub to: Option<Item>,
    /// The places that it shows, in the order of [`Thing::rename_places`], each with the
    /// spelling that the program would give it at first. `None` for the name of a section, and
    /// for what cannot be followed.
    places: Vec<Option<(Item, String)>>,
    thing: Thing,
}

/// What a chart of a section of them does not say, since it stands beside the others.
const PLACE: [&str; 4] = ["at", "to", "inset", "turn"];

/// One on the cells of a grid, for who shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct OnCells {
    /// It stays the same as long as the thing is there.
    pub key: i32,
    pub at: Cells,
    /// Where a line ends.
    pub to: Option<Cells>,
    /// The places that it shows are written with their section.
    pub thing: Thing,
}

impl Placed {
    pub fn items(&self) -> impl Iterator<Item = Item> + '_ {
        let places = self.places.iter().flatten().map(|(item, _)| *item);
        [Some(self.at), self.to].into_iter().flatten().chain(places)
    }
}

fn on_sheet(section: &str, cells: Cells) -> String {
    let section = crate::formula::quote(section);
    fixed(&format!("{section}!{}", Area::Cells(cells)))
}

/// A thing whose places are what `spell` gives for each.
pub(crate) fn respelled(
    mut thing: Thing,
    mut spell: impl FnMut(usize, &str) -> Option<String>,
) -> Thing {
    let mut index = 0;
    thing.rename_places(&mut |place| {
        index += 1;
        spell(index - 1, place)
    });
    thing
}

/// The places are written as short as they can be in the grid, but those that are there already
/// stay as they are.
fn in_short(mut placed: Placed, written: &[String]) -> Placed {
    let places = &placed.places;
    placed.thing = respelled(placed.thing, |index, place| {
        let short = &places.get(index)?.as_ref()?.1;
        (!written.iter().any(|there| there == place)).then(|| short.clone())
    });
    placed
}

impl Book {
    /// Keeps a thing for a grid, with the key of an earlier one if it takes its place.
    pub(crate) fn place_thing(
        &mut self,
        id: Id,
        thing: Thing,
        key: Option<Item>,
    ) -> Option<Placed> {
        let section = self.doc.section(id)?;
        let name = section.name.clone();
        let (at, to) = match section.is_charts() {
            true => (Cells::cell(1, 1), None),
            false => place(&thing)?,
        };
        let mut keep = |cells: Cells, item: Option<Item>| {
            let formula = on_sheet(&name, cells);
            match item {
                Some(item) => {
                    self.set_item(item, &formula, false);
                    item
                }
                None => self.add_item(&formula, false),
            }
        };
        let at = keep(at, key);
        let to = to.map(|to| keep(to, None));
        let mut froms = Vec::new();
        respelled(thing.clone(), |_, place| {
            froms.push(place.to_owned());
            None
        });
        let words = Words::new(&self.doc);
        let places = froms.iter().map(|from| {
            let is_followed = match pieces(from)[..] {
                // Also one whose name could be a cell, such as Q1.
                _ if self.doc.named(from).is_some() => false,
                [Piece::Reference { .. } | Piece::NameOf(..) | Piece::Column { .. }] => true,
                [Piece::Name(name)] => words.name(name, id).is_some(),
                _ => false,
            };
            if !is_followed {
                return None;
            }
            let formula = fixed(&self.internal(&words, from, At::Item(id)));
            let item = self.add_item(&formula, false);
            Some((item, self.short_place(&words, item, id)))
        });
        Some(Placed {
            at,
            to,
            places: places.collect(),
            thing,
        })
    }

    /// As it is written in the grid itself.
    fn short_place(&self, words: &Words, item: Item, id: Id) -> String {
        unfixed(&words.external(&self.item(item), At::Item(id)))
    }

    pub(crate) fn place_things(&mut self, id: Id, things: &[Thing]) -> Vec<Placed> {
        let things = things.iter();
        things
            .filter_map(|thing| self.place_thing(id, thing.clone(), None))
            .collect()
    }

    /// As the file has it. What nobody changed keeps its spelling.
    fn written_thing(&self, words: &Words, id: Id, placed: &Placed) -> Thing {
        let mut thing = respelled(placed.thing.clone(), |index, old| {
            let (item, was) = placed.places.get(index)?.as_ref()?;
            let now = self.short_place(words, *item, id);
            match now.contains(GONE) {
                true => Some(format!("{old}{GONE}")),
                false => (now != *was).then_some(now),
            }
        });
        let cells = |item: Item| match area_of(&self.item(item)) {
            Some(Area::Cells(cells)) => Some(cells),
            _ => None,
        };
        if place(&thing).is_some()
            && let Some(at) = cells(placed.at)
        {
            set_place(&mut thing, at, placed.to.and_then(cells));
        }
        thing
    }

    pub(crate) fn written_things(&self, words: &Words, section: &Section) -> Vec<Thing> {
        let things = section.things().iter();
        things
            .map(|placed| self.written_thing(words, section.id, placed))
            .collect()
    }

    /// What lies on the cells of a grid, from the back to the front, or the charts of a section
    /// of them, each where it stands.
    pub fn things(&self, id: Id) -> Vec<OnCells> {
        let Some(section) = self.doc.section(id).filter(|of| !of.things().is_empty()) else {
            return Vec::new();
        };
        let words = Words::new(&self.doc);
        let mut written = self.written_things(&words, section);
        if section.is_charts() {
            beside(&mut written);
        }
        let things = section.things().iter().zip(written);
        let things = things.filter_map(|(placed, thing)| {
            let (at, to) = place(&thing)?;
            let thing = respelled(thing, |index, _| {
                let (item, _) = placed.places.get(index)?.as_ref()?;
                self.full_place(&words, *item).filter(|now| now != GONE)
            });
            Some(OnCells {
                key: placed.at,
                at,
                to,
                thing,
            })
        });
        things.collect()
    }

    /// One as the file has it.
    pub fn thing(&self, id: Id, key: i32) -> Option<Thing> {
        let mut things = self.doc.section(id)?.things().iter();
        let placed = things.find(|placed| placed.at == key)?;
        Some(self.written_thing(&Words::new(&self.doc), id, placed))
    }

    /// Puts one on top of the others, and gives its key.
    pub fn add_thing(&mut self, id: Id, thing: Thing) -> Result<i32> {
        let thing = self.fitted(id, thing)?;
        let placed = self.place_thing(id, thing, None);
        let placed = in_short(placed.ok_or("it needs a place, `at=F2:L18`")?, &[]);
        let key = placed.at;
        self.things_mut(id)?.push(placed);
        Ok(key)
    }

    /// Says something else of one.
    pub fn set_thing(&mut self, id: Id, key: i32, thing: Thing) -> Result<()> {
        let mut things = self.section(id)?.things().iter();
        let earlier = things.find(|there| there.at == key);
        let earlier = earlier.ok_or("it is not there")?.clone();
        let thing = self.fitted(id, thing)?;
        let mut written = Vec::new();
        let words = Words::new(&self.doc);
        respelled(self.written_thing(&words, id, &earlier), |_, place| {
            written.push(place.to_owned());
            None
        });
        let placed = self.place_thing(id, thing, Some(key));
        let placed = in_short(placed.ok_or("it needs a place, `at=F2:L18`")?, &written);
        for item in earlier.items().filter(|item| *item != key) {
            self.remove_item(item);
        }
        let mut things = self.things_mut(id)?.iter_mut();
        if let Some(there) = things.find(|there| there.at == key) {
            *there = placed;
        }
        Ok(())
    }

    pub fn delete_things(&mut self, id: Id, keys: &[i32]) -> Result<()> {
        let things = self.section(id)?.things().iter();
        let gone = things.filter(|there| keys.contains(&there.at));
        for item in gone.flat_map(Placed::items).collect::<Vec<_>>() {
            self.remove_item(item);
        }
        let things = self.things_mut(id)?;
        things.retain(|there| !keys.contains(&there.at));
        Ok(())
    }

    /// Puts them in front of all the others, or behind them.
    pub fn order_things(&mut self, id: Id, keys: &[i32], to_front: bool) -> Result<()> {
        let things = self.things_mut(id)?;
        things.sort_by_key(|there| keys.contains(&there.at) == to_front);
        Ok(())
    }

    /// Puts these before another one, or after all.
    pub fn move_things(&mut self, id: Id, keys: &[i32], before: Option<i32>) -> Result<()> {
        let things = self.things_mut(id)?;
        let (moved, mut rest): (Vec<_>, Vec<_>) = std::mem::take(things)
            .into_iter()
            .partition(|there| keys.contains(&there.at));
        let at = rest.iter().position(|there| Some(there.at) == before);
        let at = at.unwrap_or(rest.len());
        rest.splice(at..at, moved);
        *things = rest;
        Ok(())
    }

    pub(crate) fn things_mut(&mut self, id: Id) -> Result<&mut Vec<Placed>> {
        let section = self.doc_mut().section_mut(id);
        let things = section.and_then(Section::things_mut);
        things.ok_or_else(|| "it is no grid and has no charts".into())
    }

    /// One as this section can have it. A grid grows for it.
    fn fitted(&mut self, id: Id, mut thing: Thing) -> Result<Thing> {
        if !self.section(id)?.is_charts() {
            self.grow_for(id, &thing)?;
            return Ok(thing);
        }
        if !matches!(thing.kind, Of::Window(_)) {
            return Err("only charts can go there: a grid takes the others".into());
        }
        for name in PLACE {
            thing.attributes.remove(name);
        }
        Ok(thing)
    }

    /// A thing lies on cells that are there.
    fn grow_for(&mut self, id: Id, thing: &Thing) -> Result<()> {
        let (at, to) = place(thing).ok_or("it needs a place, `at=F2:L18`")?;
        let last = |of: fn(&Cells) -> u32| of(&at).max(to.as_ref().map_or(1, of));
        self.grow(
            id,
            last(|cells| cells.last_row),
            last(|cells| cells.last_column),
        )
    }

    /// The cells of the things, before some are deleted.
    pub(crate) fn hold_things(&self, id: Id) -> Vec<(Item, Cells)> {
        let section = self.doc.section(id).filter(|section| !section.is_charts());
        let things = section.into_iter().flat_map(Section::things);
        let places = things
            .flat_map(|placed| [Some(placed.at), placed.to])
            .flatten();
        places
            .filter_map(|item| match area_of(&self.item(item))? {
                Area::Cells(cells) => Some((item, cells)),
                _ => None,
            })
            .collect()
    }

    /// One whose cells were all deleted stays, on those that are there now.
    pub(crate) fn release_things(
        &mut self,
        id: Id,
        held: Vec<(Item, Cells)>,
        is_row: bool,
        first: u32,
    ) -> Result<()> {
        let name = self.section(id)?.name.clone();
        for (item, mut cells) in held {
            if area_of(&self.item(item)).is_some() {
                continue;
            }
            if is_row {
                cells.last_row -= cells.row - first;
                cells.row = first;
            } else {
                cells.last_column -= cells.column - first;
                cells.column = first;
            }
            self.set_item(item, &on_sheet(&name, cells), false);
            self.grow(id, cells.last_row, cells.last_column)?;
        }
        Ok(())
    }

    /// A section has another name, and things show all of it.
    pub(crate) fn rename_in_things(&mut self, old: &str, new: &str) {
        for section in self.doc_mut().sections_mut() {
            for placed in section.things_mut().into_iter().flatten() {
                let is_named = |place: &str| place.eq_ignore_ascii_case(old);
                let places = &placed.places;
                let thing = respelled(placed.thing.clone(), |index, place| {
                    let is_free = places.get(index).is_none_or(Option::is_none);
                    (is_free && is_named(place)).then(|| new.to_owned())
                });
                placed.thing = thing;
            }
        }
    }

    /// What is wrong with the things of a grid, with their cells.
    pub(crate) fn thing_troubles(&self, id: Id) -> Vec<(Cells, bool, String)> {
        let mut troubles = Vec::new();
        let section = self.doc.section(id).filter(|section| section.is_charts());
        for placed in section.into_iter().flat_map(Section::things) {
            let words = PLACE
                .iter()
                .filter(|name| placed.thing.attributes.has(name));
            troubles.extend(words.map(|name| {
                let message = format!("`{name}` does nothing here: the charts stand side by side");
                (Cells::cell(1, 1), false, message)
            }));
        }
        for on in self.things(id) {
            let problems = on.thing.check_on_cells().into_iter();
            troubles.extend(problems.map(|problem| (on.at, false, problem.message)));
            respelled(on.thing.clone(), |_, place| {
                if let Err(problem) = self.place_of(place) {
                    troubles.push((on.at, true, problem));
                }
                None
            });
            let inset = on.thing.attributes.inset().unwrap_or_default();
            let is_nowhere = inset[..2] == inset[2..];
            if on.thing.kind == Of::Line && on.to == Some(on.at) && is_nowhere {
                let message = "the line starts and ends in the same cell".into();
                troubles.push((on.at, false, message));
            }
        }
        troubles
    }
}
