//! The sheets of a folio in a room.

use std::path::Path;

use folio_room::{At, Beside, Change, Person, Place, Role};
use gpui_kit::*;
use sheet_format::{Cells, Package};
use sheet_view::{Fixed, Other};

use super::{people::Colors, refusal};
use crate::{books::OpenBook, workspace::Workspace};

/// The view of the sheets, and how far it and the room have come together.
pub(super) struct Shared {
    view: EntityId,
    beside: Beside,
}

impl Workspace {
    /// The sheets in the window become those that the room has now.
    pub(crate) fn share_sheets(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.book_at(root).map(|book| book.view.clone()) else {
            return;
        };
        let Some(room) = self.room_mut(root) else {
            return;
        };
        let Some(tabs) = room.session.folio().map(|folio| folio.tabs()) else {
            return;
        };
        let tabs = match tabs {
            Ok(tabs) => tabs,
            Err(error) => return self.file_error(root, error, cx),
        };
        if tabs.is_empty() {
            return self.forget_book(view.entity_id(), window, cx);
        }
        let taken = view.update(cx, |view, cx| {
            view.receive(window, cx, |book| match book.files() {
                Ok(files) if files == tabs => Ok(()),
                _ => book.receive_files(tabs),
            })?;
            Ok::<_, String>(Beside::new(&view.book))
        });
        match taken {
            Ok(beside) => {
                let shared = Shared {
                    view: view.entity_id(),
                    beside,
                };
                self.room_mut(root).expect("it is there").sheets = Some(shared);
            }
            Err(error) => self.status = Some(error.into()),
        }
        self.have_sheets(root, cx);
        self.follow_role_in_sheets(root, cx);
    }

    /// The room has what the window has, so nothing waits to be saved.
    fn have_sheets(&mut self, root: &Path, cx: &mut Context<Self>) {
        let id = self.book_at(root).map(OpenBook::id);
        if let Some(book) = id.and_then(|id| self.book_mut(id)) {
            book.note_saved(cx);
        }
    }

    /// The room gets what was done in the sheets since the last time.
    pub(crate) fn tell_sheets(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.book_at(root).map(|book| book.view.clone()) else {
            return;
        };
        let Some(room) = self.room_mut(root) else {
            return;
        };
        let role = room.role();
        let shared = room.sheets.take();
        let Some(mut shared) = shared.filter(|shared| shared.view == view.entity_id()) else {
            return self.share_sheets(root, window, cx);
        };
        if !shared.beside.is_ahead(&view.read(cx).book) {
            room.sheets = Some(shared);
            return;
        }
        let told = view.update(cx, |view, cx| {
            let told = room
                .session
                .edit(|own| shared.beside.tell(&mut view.book, own, role));
            if told != Some(true) {
                view.receive(window, cx, |book| shared.beside.go_back(book));
            }
            told == Some(true)
        });
        room.note(false);
        room.sheets = Some(shared);
        if !told {
            self.status = Some(refusal(role));
            cx.notify();
        }
        self.have_sheets(root, cx);
    }

    /// The sheets get what others did.
    pub(super) fn show_changes_in_sheets(
        &mut self,
        root: &Path,
        changes: &[Change],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if changes.iter().all(|change| change.sheets.is_empty()) {
            return;
        }
        let Some(view) = self.book_at(root).map(|book| book.view.clone()) else {
            return;
        };
        let shared = self.room_mut(root).and_then(|room| room.sheets.take());
        let Some(mut shared) = shared.filter(|shared| shared.view == view.entity_id()) else {
            return self.share_sheets(root, window, cx);
        };
        let is_done = view.update(cx, |view, cx| {
            view.receive(window, cx, |book| {
                let mut changes = changes.iter();
                changes.all(|change| shared.beside.hear(book, change))
            })
        });
        if !is_done || view.read(cx).sheets().is_empty() {
            return self.share_sheets(root, window, cx);
        }
        self.room_mut(root).expect("it is there").sheets = Some(shared);
        self.have_sheets(root, cx);
    }

    pub(super) fn follow_role_in_sheets(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(role) = self.role_in(root) else {
            return;
        };
        let fixed = (role < Role::Edit).then(|| Fixed {
            why: refusal(role),
            comments: role >= Role::Comment,
        });
        if let Some(book) = self.book_at(root) {
            let view = book.view.clone();
            view.update(cx, |view, cx| view.set_fixed(fixed, cx));
        }
    }

    /// The file of the room has other parts or pictures now, which the sheets show too.
    pub(crate) fn follow_package_in_sheets(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(id) = self.book_at(root).map(OpenBook::id) else {
            return;
        };
        match Package::open(root) {
            Ok(package) => self.follow_package(id, package, cx),
            Err(error) => self.file_error(root, error, cx),
        }
    }

    /// Where this person is in the sheets in front.
    pub(super) fn place_in_sheets(&self, book: &OpenBook, cx: &App) -> Option<Place> {
        let (_, sheet) = self.tabs.active_sheet()?;
        let (_, file) = book.sheet(sheet, cx)?;
        let part = self.id_of_part(book.root(), &file)?;
        let chosen = book.view.read(cx).chosen_cells();
        let at = chosen.map(|(section, cells)| At::Cells {
            section,
            cells: cells.to_string(),
        });
        Some(Place { part, at })
    }

    fn id_of_part(&self, root: &Path, file: &str) -> Option<String> {
        let parts = self.room(root)?.session.state()?.parts();
        let part = parts.iter().find(|part| part.file() == file)?;
        Some(part.id().to_owned())
    }

    pub(super) fn show_people_in_sheets(
        &mut self,
        root: &Path,
        people: &[Person],
        colors: &Colors,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.book_at(root).map(|book| book.view.clone()) else {
            return;
        };
        let others = people.iter().filter_map(|person| {
            let Some(At::Cells { section, cells }) = &person.place.as_ref()?.at else {
                return None;
            };
            Some(Other {
                id: person.site.into(),
                name: person.name.clone().into(),
                color: colors.of(person.site),
                section: section.clone(),
                cells: Cells::parse(cells)?,
            })
        });
        let others = others.collect();
        view.update(cx, |view, cx| view.set_others(others, cx));
    }

    pub(super) fn go_to_person_in_sheets(
        &mut self,
        section: &str,
        cells: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(view), Some(cells)) = (self.active_view().cloned(), Cells::parse(cells)) else {
            return;
        };
        view.update(cx, |view, cx| view.go_to_other(section, cells, window, cx));
    }
}
