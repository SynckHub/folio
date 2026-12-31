//! The sheets of a folio, which one workbook has.

use sheet_core::Book;
pub(crate) use sheet_core::{BookChange as SheetChange, BookState as SheetState};
use sheet_format::Cells;

use crate::{Change, Replica, Role};

/// Does something that was made against this very state. What cannot be done is not done, and
/// that is the same for everybody.
pub(crate) fn receive(book: &mut Book, change: &SheetChange) -> bool {
    change.is_empty() || book.receive(change).is_ok()
}

pub(crate) fn moved_cells(
    book: &Book,
    from: &SheetState,
    section: &str,
    cells: &str,
    onto: &SheetState,
) -> Option<(String, String)> {
    let (section, cells) = book.moved_cells(from, section, Cells::parse(cells)?, onto)?;
    Some((section, cells.to_string()))
}

/// Knows how far a window's workbook and that of a room have come together. Both say the same,
/// and what is new in one goes into the other.
pub struct Beside {
    state: SheetState,
}

impl Beside {
    /// The workbook says what the room says now.
    pub fn new(book: &Book) -> Self {
        Self { state: book.now() }
    }

    /// Something was done in the window since then.
    pub fn is_ahead(&self, book: &Book) -> bool {
        !book.is_at(&self.state)
    }

    /// What was done in the window goes into the room. Nothing happens if the person may not do
    /// it, and then the window has to [go back](Self::go_back).
    pub fn tell(&mut self, book: &mut Book, own: &mut Replica, role: Role) -> bool {
        let change = Change {
            sheets: book.difference(&self.state),
            ..Change::default()
        };
        if !change.is_empty() && !role.allows(&change) {
            return false;
        }
        if !change.is_empty() {
            own.change(&change);
            // It was just done here.
            _ = book.at_once(&self.state, &change.sheets);
        }
        self.state = book.now();
        true
    }

    /// Back to what the room says.
    pub fn go_back(&self, book: &mut Book) {
        book.go_back_to(&self.state);
    }

    /// The window takes what is new in the room. If that is not possible, it has to have all of
    /// the room again.
    pub fn hear(&mut self, book: &mut Book, change: &Change) -> bool {
        let is_done = receive(book, &change.sheets);
        self.state = book.now();
        is_done
    }
}
