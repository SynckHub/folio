//! What one does with the sheets of a book, each as one step to undo.
use gpui_kit::{Context, Window};
use sheet_core::{Block, Book};
use sheet_format::{Grid, Section, TabFile};

use crate::{
    book_view::BookView,
    l10n::{tr, tr_with},
};

/// What a new sheet has in it, as large as a window shows. It grows when one
/// writes beside it.
pub fn new_grid() -> Section {
    Section::Grid(Grid {
        name: tr("grid").to_string(),
        rows: 40,
        columns: 12,
        ..Default::default()
    })
}

/// Adds a sheet with a grid, and gives its place.
pub(crate) fn add_sheet(book: &mut Book, place: usize) -> sheet_core::Result<usize> {
    let tabs = &book.doc().tabs;
    let name = (tabs.len() + 1..)
        .map(|number| tr_with("sheet-name", "number", number))
        .find(|name| tabs.iter().all(|tab| tab.name != *name))
        .expect("a free name");
    let new = book.add_tab(place, Some(&name))?;
    book.add_section(new, 0, new_grid())?;
    Ok(new)
}

impl BookView {
    /// The sheets of another file, after those that are here. The first one is
    /// shown.
    pub fn add_files(
        &mut self,
        files: &[TabFile],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u32> {
        let first = self.edit("step-add-sheets", cx, |book| book.add_files(files))?;
        self.show_sheet(first, window, cx);
        Some(first)
    }

    fn place_of(&self, sheet: u32) -> Option<usize> {
        self.sheets().iter().position(|key| *key == sheet)
    }

    /// An empty sheet after another one, or at the end. It is shown.
    pub fn new_sheet(
        &mut self,
        after: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u32> {
        let count = self.sheets().len();
        let after = after.and_then(|sheet| self.place_of(sheet));
        let place = after.map_or(count, |after| after + 1);
        let made = self.edit("step-new-sheet", cx, |book| {
            let new = add_sheet(book, place)?;
            Ok(book.doc().tabs[new].key)
        })?;
        self.show_sheet(made, window, cx);
        Some(made)
    }

    /// A copy of a sheet after it, which is shown.
    pub fn duplicate_sheet(
        &mut self,
        sheet: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u32> {
        let place = self.place_of(sheet)?;
        let made = self.edit("step-duplicate-sheet", cx, |book| {
            let new = book.duplicate_tab(place)?;
            Ok(book.doc().tabs[new].key)
        })?;
        self.show_sheet(made, window, cx);
        Some(made)
    }

    pub fn delete_sheet(&mut self, sheet: u32, cx: &mut Context<Self>) {
        if let Some(place) = self.place_of(sheet) {
            self.edit("step-delete-sheet", cx, |book| book.delete_tab(place));
        }
    }

    /// To a place among the sheets.
    pub fn move_sheet(&mut self, sheet: u32, to: usize, cx: &mut Context<Self>) {
        if let Some(from) = self.place_of(sheet).filter(|from| *from != to) {
            self.edit("step-move-sheet", cx, |book| book.move_tab(from, to));
        }
    }

    /// Whether it has the name now.
    /// A sheet that is one table is called as the table, which follows it.
    pub fn rename_sheet(&mut self, sheet: u32, name: &str, cx: &mut Context<Self>) -> bool {
        let Some(place) = self.place_of(sheet) else {
            return false;
        };
        let done = self.edit("step-rename-sheet", cx, |book| {
            let tab = &book.doc().tabs[place];
            if tab.name == name {
                return Ok(());
            }
            let table = match &tab.blocks[..] {
                [Block::Section(only)] if only.table().is_some() && only.name == tab.name => {
                    Some(only.id)
                }
                _ => None,
            };
            book.rename_tab(place, name)?;
            if let Some(table) = table {
                // It stays as it is where the name is taken, or none for a table.
                _ = book.rename_section(table, name);
            }
            Ok(())
        });
        done.is_some()
    }
}
