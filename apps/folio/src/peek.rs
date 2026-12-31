//! The tab to look at things in. What one opens in the Explorer, from a
//! search or by a reference takes the place of the last thing that was only
//! looked at. A tab stays once its document is changed, or when somebody
//! double-clicks it or moves it.

use folio_editor::Selection;
use gpui_kit::{Context, Window};

use crate::{
    documents::Location,
    navigation::Visit,
    tabs::TabId,
    workspace::{CloseTarget, Workspace},
};

impl Workspace {
    /// Opens something to look at it, in the place of the last one.
    pub(crate) fn browse(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        // What is half written in it counts as a change.
        if let Some(TabId::Document(id) | TabId::Sheet(id, _)) = self.tabs.peek()
            && self.commit_tab_draft(id, window, cx)
        {
            self.tabs.keep();
        }
        let last = self.tabs.peek();
        let before: Vec<_> = self.tabs.order().collect();
        open(self, window, cx);
        let Some(shown) = self.peek_at_new(&before) else {
            return;
        };
        if let Some(last) = last
            && self.can_leave(last, cx)
        {
            self.tabs.move_to(shown, last);
            self.leave(last, window, cx);
        }
    }

    /// The tab in front is only looked at, if it was not there before.
    pub(crate) fn peek_at_new(&mut self, before: &[TabId]) -> Option<TabId> {
        let shown = self.tabs.active_tab()?;
        if before.contains(&shown) || self.tabs.is_unavailable_tab(shown) {
            return None;
        }
        self.tabs.set_peek(shown);
        Some(shown)
    }

    /// Whether nothing is lost with a tab, and nothing else needs it.
    fn can_leave(&self, tab: TabId, cx: &gpui_kit::App) -> bool {
        if !self.tabs.order().any(|open| open == tab) {
            return false;
        }
        let id = match tab {
            TabId::Document(id) => {
                let has_more = self.tabs.order().filter(|open| open.document() == Some(id));
                if has_more.count() > 1 || self.tabs.is_unavailable(id) {
                    return false;
                }
                id
            }
            TabId::Sheet(id, sheet) if self.tabs.sheets_of(id).all(|open| open == sheet) => id,
            // With the last tab of a folio that has only sheets, its fields go too.
            _ => match self.tabs.is_last_of(tab) {
                Some(id) => id,
                None => return true,
            },
        };
        let is_reviewed = self
            .root_of(id, cx)
            .is_some_and(|root| self.file_review(&root).is_some());
        !is_reviewed
            && !self.is_last_of_new(id, cx)
            && self.unsaved_for(&CloseTarget::Tab(id), cx).is_none()
    }

    /// Closes a tab that was only looked at. Back opens it again.
    fn leave(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let left = match tab {
            TabId::Document(id) => self.tabs.get(id).and_then(|tab| {
                let view = tab.read(cx);
                Some(Visit::Left {
                    location: view.location.clone()?,
                    mode: view.mode,
                    selection: view.editor.read(cx).selections().first().copied(),
                })
            }),
            TabId::Sheet(id, sheet) => self.book(id).and_then(|book| {
                let (_, file) = book.sheet(sheet, cx)?;
                Some(Visit::Left {
                    location: Location::folio_document(book.root().to_owned(), &file),
                    mode: crate::documents::Mode::RichText,
                    selection: None,
                })
            }),
            _ => None,
        };
        if let Some(left) = left {
            self.history.replace(Some(tab), &left);
        }
        match tab {
            TabId::Document(id) => self.forget_tab(id, window, cx),
            TabId::Sheet(id, sheet) if self.tabs.sheets_of(id).any(|open| open != sheet) => {
                self.tabs.close_sheet(id, sheet);
            }
            TabId::Sheet(id, _) => self.forget_tab(id, window, cx),
            _ => match self.tabs.is_last_of(tab) {
                Some(id) => self.forget_tab(id, window, cx),
                None => self.tabs.close_auxiliary(tab),
            },
        }
        cx.notify();
    }

    /// Goes back to something that was left.
    pub(crate) fn return_to_left(
        &mut self,
        visit: &Visit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Visit::Left {
            location,
            mode,
            selection,
        } = visit.clone()
        else {
            return;
        };
        self.browse(window, cx, |workspace, window, cx| {
            // It is a place of the history already, and not a new one.
            let history = std::mem::take(&mut workspace.history);
            workspace.show_location(&location, window, cx);
            if let Some(tab) = workspace.document_tab().cloned()
                && let Some(selection) = selection
                && tab.read(cx).location.as_ref() == Some(&location)
                && !tab.read(cx).is_slides()
            {
                let text = tab.read(cx).editor.read(cx).snapshot().text();
                let within = |offset| text.floor_char_boundary(offset);
                let selection = Selection {
                    anchor: within(selection.anchor),
                    head: within(selection.head),
                };
                workspace.jump_to_tab(tab.entity_id(), mode, selection, window, cx);
            }
            workspace.history = history;
            if let Some(visit) = workspace.active_visit(cx) {
                workspace.history.arrive(visit);
            }
        });
    }

    /// Shows a document or a sheet by where it is.
    pub(crate) fn show_location(
        &mut self,
        location: &Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (location.package_path(), location.document_file()) {
            (Some(root), Some(file)) => {
                self.show_part(root, &file, window, cx);
            }
            _ => self.open_path(location.path().to_owned(), window, cx),
        }
    }

    /// The tab in front stays, whatever is opened next.
    pub(crate) fn keep_tab(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self.tabs.peek() == Some(tab) {
            self.tabs.keep();
            cx.notify();
        }
    }
}
