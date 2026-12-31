//! Places of the book that something outside of it shows, such as a field of a
//! document. Who names one can follow it when cells are inserted, deleted or
//! moved, and when a section, a name or a column gets another name.

use sheet_format::Area;

use crate::{
    answers::is_name,
    book::{Book, Result, is_hidden},
    doc::{Id, Item},
    formula::{Part, Piece, part, pieces, quote, unquote},
    words::{At, Words, fixed, unfixed},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Watched {
    Section(Id),
    /// What a formula would read.
    Item(Item),
}

/// What a formula says of cells that were deleted. Who writes a place down puts
/// it after the place, so that it never comes to mean the cells there now.
pub const GONE: &str = "#REF!";

impl Book {
    /// The section of a place that is written as for [`Self::watch`], and its
    /// cells, or all of them. The error is one sentence.
    pub fn place_of(&self, from: &str) -> Result<(Id, Option<Area>)> {
        let named = |name: &str| {
            let section = self.doc.named(&unquote(name));
            section.ok_or_else(|| format!("There is no section `{}`.", unquote(name)))
        };
        if let Some(section) = self.doc.named(from) {
            return Ok((section.id, None));
        }
        if from.ends_with(GONE) {
            return Err("The cells that it came from are gone.".into());
        }
        let area = |cells: &str| Area::parse(&cells.replace('$', ""));
        match pieces(from)[..] {
            [
                Piece::Reference {
                    sheet: Some(sheet),
                    cells,
                },
            ] => {
                let area = area(cells).ok_or_else(|| format!("There are no cells `{from}`."))?;
                Ok((named(sheet)?.id, Some(area)))
            }
            [Piece::NameOf(sheet, name)] => {
                let section = named(sheet)?;
                let names = self.names(section.id);
                let (_, of) = names
                    .iter()
                    .find(|(there, _)| is_name(there, name))
                    .ok_or_else(|| format!("There is no name `{name}` in `{}`.", section.name))?;
                let cells = match pieces(of)[..] {
                    [Piece::Reference { sheet, cells }] => {
                        let id =
                            sheet.map_or(Ok(section.id), |sheet| named(sheet).map(|s| s.id))?;
                        area(cells).map(|area| (id, Some(area)))
                    }
                    _ => None,
                };
                cells.ok_or_else(|| {
                    format!(
                        "The name `{name}` in `{}` does not stand for cells.",
                        section.name
                    )
                })
            }
            [
                Piece::Column {
                    table: Some(table),
                    inside,
                },
            ] if let Some(Part::Column(column)) = part(inside) => {
                let section = named(table)?;
                let mut columns = section.columns().iter();
                let index = columns
                    .position(|there| is_name(&there.name, &column))
                    .ok_or_else(|| {
                        format!("There is no column `{column}` in `{}`.", section.name)
                    })?;
                let index = index as u32 + 1;
                Ok((
                    section.id,
                    Some(Area::Columns {
                        first: index,
                        last: index,
                    }),
                ))
            }
            _ => Err(named(from).err().unwrap_or_default()),
        }
    }

    /// Follows a section, by its name, or a place in one, as a formula writes
    /// it: `Terms!B7`, `Terms!Rate` or `Payments[Total]`. It is no step to
    /// undo. Undo to a state before it loses it.
    pub fn watch(&mut self, place: &str) -> u64 {
        self.watches += 1;
        self.watch_as(self.watches, place);
        self.watches
    }

    pub(crate) fn watch_as(&mut self, key: u64, place: &str) {
        let watched = match self.doc.named(place) {
            Some(section) => Watched::Section(section.id),
            None => {
                let words = Words::new(&self.doc);
                let formula = fixed(&self.internal(&words, place, At::Cell(0)));
                Watched::Item(self.add_item(&formula, false))
            }
        };
        self.doc_mut().watches.push((key, watched));
        self.now = self.model.snapshot(Some(&self.now));
    }

    pub fn unwatch(&mut self, key: u64) {
        let found = self.doc.watches.iter().position(|(of, _)| *of == key);
        let Some(index) = found else { return };
        if let (_, Watched::Item(item)) = self.doc_mut().watches.remove(index) {
            self.remove_item(item);
            self.now = self.model.snapshot(Some(&self.now));
        }
    }

    /// How the place is written now: `#REF!` if its cells were deleted, and
    /// nothing if its section, name or column is gone.
    pub fn watched(&self, key: u64) -> Option<String> {
        let (_, watched) = self.doc.watches.iter().find(|(of, _)| *of == key)?;
        match watched {
            Watched::Section(id) => Some(self.doc.section(*id)?.name.clone()),
            Watched::Item(item) => self.full_place(&Words::new(&self.doc), *item),
        }
    }

    /// The place that an item follows, with its section.
    pub(crate) fn full_place(&self, words: &Words, item: Item) -> Option<String> {
        let formula = self.item(item);
        match pieces(&formula)[..] {
            [
                Piece::Reference {
                    sheet: Some(sheet), ..
                },
            ] => {
                self.doc.named(&unquote(sheet))?;
                Some(unfixed(&formula))
            }
            [Piece::Name(name)] => match name.strip_prefix("_n") {
                // With its section, also when no other has the name.
                Some(item) => {
                    let (id, name) = words.items.get(&item.parse().ok()?)?;
                    let section = self.doc.section(*id)?;
                    Some(format!("{}!{name}", quote(&section.name)))
                }
                None => Some(words.external(name, At::Cell(0))).filter(|name| !is_hidden(name)),
            },
            _ => formula.contains(GONE).then(|| GONE.into()),
        }
    }

    /// The items that are watched.
    pub(crate) fn watched_items(&self) -> impl Iterator<Item = Item> + '_ {
        let watches = self.doc.watches.iter();
        watches.filter_map(|(_, watched)| match watched {
            Watched::Item(item) => Some(*item),
            Watched::Section(_) => None,
        })
    }

    /// Whether an item follows cells of a section.
    pub(crate) fn is_about(&self, item: Item, section: &str) -> bool {
        matches!(
            pieces(&self.item(item))[..],
            [Piece::Reference { sheet: Some(sheet), .. }] if unquote(sheet) == section
        )
    }
}
