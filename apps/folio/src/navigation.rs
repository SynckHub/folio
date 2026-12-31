use folio_editor::{Anchor, Selection};
use gpui_kit::{App, Entity, EntityId};

use sheet_core::Id;
use sheet_format::Cells;
use sheet_view::BookView;

use crate::{
    documents::{DocumentView, Location, Mode},
    tabs::TabId,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Visit {
    Document {
        tab: EntityId,
        mode: Mode,
        selections: Vec<Selection<Anchor>>,
    },
    Sheet {
        book: EntityId,
        sheet: u32,
        place: Option<(Id, Cells)>,
    },
    /// One that was only looked at, and is closed.
    Left {
        location: Location,
        mode: Mode,
        selection: Option<Selection>,
    },
}

impl Visit {
    pub fn current(tab: &Entity<DocumentView>, cx: &App) -> Self {
        let view = tab.read(cx);
        Self::Document {
            tab: tab.entity_id(),
            mode: view.mode,
            selections: view.editor.read(cx).anchored_selections().to_vec(),
        }
    }

    pub fn of_sheet(view: &Entity<BookView>, cx: &App) -> Self {
        let page = view.read(cx);
        Self::Sheet {
            book: view.entity_id(),
            sheet: page.sheet(),
            place: page.range(),
        }
    }
}

impl shell::navigation::Visit for Visit {
    type Tab = Option<TabId>;

    fn tab(&self) -> Option<TabId> {
        match *self {
            Self::Document { tab, .. } => Some(TabId::Document(tab)),
            Self::Sheet { book, sheet, .. } => Some(TabId::Sheet(book, sheet)),
            Self::Left { .. } => None,
        }
    }

    fn same_view(&self, other: &Self) -> bool {
        let section = |place: &Option<(Id, Cells)>| place.map(|(id, _)| id);
        self.tab() == other.tab()
            && match (self, other) {
                (Self::Document { mode: a, .. }, Self::Document { mode: b, .. }) => a == b,
                (Self::Sheet { place: a, .. }, Self::Sheet { place: b, .. }) => {
                    section(a) == section(b)
                }
                (Self::Left { location: a, .. }, Self::Left { location: b, .. }) => a == b,
                _ => false,
            }
    }
}

pub(crate) type History = shell::navigation::History<Visit>;

#[cfg(test)]
mod tests {
    use super::{EntityId, History, Mode, TabId, Visit};

    #[test]
    fn back_and_forward_restore_visits_and_new_jumps_drop_the_forward_path() {
        let visit = |tab, mode| Visit::Document {
            tab: EntityId::from(tab),
            mode,
            selections: Vec::new(),
        };
        let source = visit(1, Mode::RichText);
        let plain = visit(1, Mode::PlainText);
        let result = visit(2, Mode::RichText);
        let third = visit(3, Mode::RichText);
        let mut history = History::default();
        history.record(None, source.clone());
        history.record(Some(source.clone()), plain.clone());
        history.record(Some(plain.clone()), result.clone());
        assert!(history.navigate(false, result.clone()).as_ref() == Some(&plain));
        assert!(history.navigate(true, plain.clone()).as_ref() == Some(&result));
        assert!(history.navigate(false, result).as_ref() == Some(&plain));
        history.record(Some(plain.clone()), third.clone());
        assert!(history.navigate(true, third.clone()).is_none());
        history.remove(Some(TabId::Document(EntityId::from(1))));
        assert!(history.navigate(false, third).is_none());
    }
}
