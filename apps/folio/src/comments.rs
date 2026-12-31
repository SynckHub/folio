use std::{collections::HashMap, io, ops::Range};

use chrono::Utc;
use fluent_bundle::FluentArgs;
use folio_editor::{Editor, Selection};
use folio_package::{Comment, CommentAnchor, CommentThread};
use gpui_kit::{component::input::TextareaState, prelude::*, *};
use shell::comments::{Compose, Filter};

use crate::{
    commands::Command,
    documents::{DocumentResources, DocumentView, Location, Mode},
    l10n::{key, tr, tr_args},
    preferences::Settings,
    workspace::{Panel, Workspace},
};

/// Somebody changed the comments.
pub(crate) struct Commented;
impl EventEmitter<Commented> for DocumentView {}

#[derive(Default)]
pub(crate) struct Comments {
    pub saved: Vec<CommentThread>,
    pub threads: Vec<CommentThread>,
    pub unreadable: bool,
    active: Option<String>,
    pending: Option<CommentThread>,
    composer: Option<Entity<TextareaState>>,
    editing: bool,
    filter: Filter,
    expanded: Option<String>,
    scroll: ScrollHandle,
    reveal_active: bool,
}

impl Comments {
    pub fn load(
        location: Option<&Location>,
        resources: Option<&DocumentResources>,
    ) -> io::Result<Vec<CommentThread>> {
        let Some((package, file)) = resources
            .and_then(DocumentResources::folio)
            .zip(location.and_then(Location::document_file))
        else {
            return Ok(Vec::new());
        };
        let document = package
            .parts()
            .iter()
            .find(|entry| entry.file() == file)
            .ok_or(folio_package::PackageError::MissingFile(file))?;
        package.comments(document.id())
    }

    pub fn reset(
        &mut self,
        contents: io::Result<Vec<CommentThread>>,
        editor: &Entity<Editor>,
        cx: &mut App,
    ) {
        self.unreadable = contents.is_err();
        self.threads = contents.unwrap_or_default();
        self.saved.clone_from(&self.threads);
        self.active = None;
        self.pending = None;
        self.composer = None;
        self.editing = false;
        self.expanded = None;
        self.bind(editor, cx);
    }

    pub fn bind(&self, editor: &Entity<Editor>, cx: &mut App) {
        editor.update(cx, |editor, cx| {
            let bytes = editor.bytes();
            let raw = std::str::from_utf8(&bytes).unwrap();
            let offsets = editor.source_offsets(raw);
            let marks = self
                .threads
                .iter()
                .filter_map(|thread| {
                    let range = thread.anchor.resolve(raw)?;
                    let range = offsets.to_buffer(range.start)?..offsets.to_buffer(range.end)?;
                    Some(editor.comment_mark(thread.id.clone(), range, thread.resolved))
                })
                .collect();
            editor.set_comments(marks, cx);
            editor.set_active_comment(self.active.clone(), cx);
        });
    }

    /// Others commented. What somebody is writing here stays.
    pub fn follow(&mut self, threads: &[CommentThread], editor: &Entity<Editor>, cx: &mut App) {
        if self.threads == threads && !self.unreadable {
            return;
        }
        self.unreadable = false;
        self.threads = threads.to_vec();
        self.saved.clone_from(&self.threads);
        let pending = self.pending.as_ref().map(|thread| thread.id.clone());
        let place = pending.and_then(|id| {
            let range = editor.read(cx).comment_range(&id)?;
            Some((id, range))
        });
        if self.pending.is_none() && self.selected().is_none() {
            self.composer = None;
            self.editing = false;
        }
        self.bind(editor, cx);
        if let Some((id, range)) = place {
            editor.update(cx, |editor, cx| {
                let mark = editor.comment_mark(id, range, false);
                editor.add_comment(mark, cx);
            });
        }
    }

    pub fn disk_changed(&self, contents: &io::Result<Vec<CommentThread>>) -> bool {
        match contents {
            Ok(threads) => self.unreadable || threads != &self.saved,
            Err(_) => !self.unreadable,
        }
    }

    pub fn saved_hash(&self) -> String {
        if self.unreadable {
            String::new()
        } else {
            crate::recovery::hash(&serde_json::to_vec(&self.saved).expect("serializable comments"))
        }
    }

    pub fn dirty(&self) -> bool {
        self.threads != self.saved
    }

    pub fn for_save(&self, editor: &Editor, text_changed: bool) -> Vec<CommentThread> {
        let mut threads = self.threads.clone();
        if threads.is_empty() {
            return threads;
        }
        let bytes = editor.bytes();
        let raw = std::str::from_utf8(&bytes).unwrap();
        let offsets = editor.source_offsets(raw);
        let ranges: HashMap<_, _> = editor.comment_ranges().collect();
        for thread in &mut threads {
            let Some(range) = ranges.get(thread.id.as_str()) else {
                continue;
            };
            let range = offsets.to_source(range.start)..offsets.to_source(range.end);
            if !text_changed && thread.anchor.start == range.start && thread.anchor.end == range.end
            {
                continue;
            }
            if let Some(anchor) = CommentAnchor::at(raw, range) {
                thread.anchor = anchor;
            }
        }
        threads
    }

    pub fn for_source_edit(
        &self,
        editor: &Editor,
        source: &str,
        updated: &str,
        edits: &[(Range<usize>, String)],
    ) -> Vec<CommentThread> {
        let offsets = editor.source_offsets(source);
        let ranges: HashMap<_, _> = editor.comment_ranges().collect();
        edit_anchors(self.threads.clone(), updated, edits, |thread| {
            let range = ranges.get(thread.id.as_str())?;
            Some(offsets.to_source(range.start)..offsets.to_source(range.end))
        })
    }

    pub fn for_export(&self, editor: &Editor, raw: &str) -> Vec<CommentThread> {
        if self.threads.is_empty() {
            return Vec::new();
        }
        let offsets = editor.source_offsets(raw);
        let ranges: HashMap<_, _> = editor.comment_ranges().collect();
        self.threads
            .iter()
            .filter(|thread| thread.shared && !thread.resolved)
            .filter_map(|thread| {
                let range = ranges.get(thread.id.as_str())?;
                let anchor = CommentAnchor::at(
                    raw,
                    offsets.to_source(range.start)..offsets.to_source(range.end),
                )?;
                Some(CommentThread {
                    anchor,
                    ..thread.clone()
                })
            })
            .collect()
    }

    pub fn saved(&mut self, threads: Vec<CommentThread>) {
        self.threads = threads;
        self.saved.clone_from(&self.threads);
    }

    fn sorted<'a>(&'a self, editor: &Editor) -> Vec<(&'a CommentThread, Option<Range<usize>>)> {
        let ranges: HashMap<_, _> = editor.comment_ranges().collect();
        let mut threads: Vec<_> = self
            .threads
            .iter()
            .map(|thread| (thread, ranges.get(thread.id.as_str()).cloned()))
            .collect();
        threads.sort_by_key(|(thread, range)| {
            (
                range.is_none(),
                thread.resolved,
                range
                    .as_ref()
                    .map_or(thread.anchor.start, |range| range.start),
            )
        });
        threads
    }

    pub fn has_active(&self) -> bool {
        self.selected().is_some()
    }

    fn selected(&self) -> Option<&str> {
        let active = self.active.as_deref()?;
        self.threads
            .iter()
            .any(|thread| thread.id == active)
            .then_some(active)
    }
}

/// A package-wide source edit is prepared before the archive is written.
pub(crate) fn edit_anchors(
    mut threads: Vec<CommentThread>,
    updated: &str,
    edits: &[(Range<usize>, String)],
    locate: impl Fn(&CommentThread) -> Option<Range<usize>>,
) -> Vec<CommentThread> {
    let move_offset = |offset: usize, right: bool| {
        let mut delta = 0;
        for (range, replacement) in edits {
            if offset < range.start || offset == range.start && !right {
                break;
            }
            if offset <= range.end {
                return range.start.checked_add_signed(delta).unwrap()
                    + if right { replacement.len() } else { 0 };
            }
            delta += replacement.len() as isize - range.len() as isize;
        }
        offset.checked_add_signed(delta).unwrap()
    };
    for thread in &mut threads {
        let Some(range) = locate(thread) else {
            continue;
        };
        let start = move_offset(range.start, true);
        let end = move_offset(range.end, range.is_empty());
        if (range.is_empty() || start < end)
            && let Some(anchor) = CommentAnchor::at(updated, start..end)
        {
            thread.anchor = anchor;
        }
    }
    threads
}

impl DocumentView {
    pub(crate) fn comments_enabled(&self) -> bool {
        self.folio_path().is_some()
            && !self.is_plain_file()
            && self.mode != Mode::Output
            && !self.comments.unreadable
            && self.may_comment()
    }

    fn is_mine(&self, thread: &CommentThread) -> bool {
        let first = thread.comments.first();
        first.map(|comment| comment.author.as_str()) == self.name.as_deref()
    }

    /// Whether the chosen comment is there to delete for this person.
    pub(crate) fn may_delete_comment(&self) -> bool {
        let threads = self.comments.threads.iter();
        let mut chosen =
            threads.filter(|thread| Some(thread.id.as_str()) == self.comments.selected());
        chosen.any(|thread| self.may_change_all() || self.is_mine(thread))
    }

    pub(crate) fn comment_selection_changed(&mut self, cx: &mut Context<Self>) -> bool {
        // There, it is the one on what is chosen on the slide.
        if self.shows_slides() {
            return false;
        }
        let id = self
            .editor
            .read(cx)
            .comment_at_selection()
            .map(str::to_owned);
        if self.comments.active != id {
            self.activate_comment(id.clone(), cx);
        }
        id.is_some()
    }

    pub(crate) fn is_open_comment(&self, id: &str) -> bool {
        let mut threads = self.comments.threads.iter().chain(&self.comments.pending);
        threads.any(|thread| thread.id == id && !thread.resolved)
    }

    pub(crate) fn active_comment(&self) -> Option<&String> {
        self.comments.active.as_ref()
    }

    pub(crate) fn activate_comment(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.comments.active != id {
            if self.comments.pending.is_none() {
                self.comments.composer = None;
                self.comments.editing = false;
            }
            self.comments.active = id.clone();
            self.comments.reveal_active = id.is_some();
            self.editor
                .update(cx, |editor, cx| editor.set_active_comment(id, cx));
            cx.notify();
        }
    }

    /// The name that comments get, which the room of a folio says for everybody in it.
    pub(crate) fn name_here(&self, cx: &App) -> String {
        match &self.name {
            Some(name) => name.to_string(),
            None => cx.global::<Settings>().interface.comment_author(),
        }
    }

    pub(crate) fn new_comment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<bool> {
        if self.comments.pending.is_some() {
            self.comment_input(window, cx)
                .focus_handle(cx)
                .focus(window, cx);
            return Ok(true);
        }
        let range = match self.shows_slides() {
            true => Some(self.remarked(window, cx)).filter(|range| !range.is_empty()),
            false => self.editor.read(cx).comment_selection(),
        };
        let Some(range) = range else {
            return Ok(false);
        };
        let editor = self.editor.read(cx);
        let bytes = editor.bytes();
        let raw = std::str::from_utf8(&bytes).unwrap();
        let offsets = editor.source_offsets(raw);
        let anchor = CommentAnchor::at(
            raw,
            offsets.to_source(range.start)..offsets.to_source(range.end),
        )
        .unwrap();
        let author = self.name_here(cx);
        let pending = CommentThread::new(anchor, Comment::new(author, String::new())?)?;
        let mark = editor.comment_mark(pending.id.clone(), range, false);
        self.comments.composer = None;
        self.activate_comment(Some(pending.id.clone()), cx);
        self.comments.pending = Some(pending);
        self.editor
            .update(cx, |editor, cx| editor.add_comment(mark, cx));
        self.comment_input(window, cx)
            .focus_handle(cx)
            .focus(window, cx);
        Ok(true)
    }

    fn comment_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let mode = if self.comments.pending.is_some() {
            Compose::New
        } else if self.comments.editing {
            Compose::Edit
        } else {
            Compose::Reply
        };
        self.comments
            .composer
            .get_or_insert_with(|| shell::comments::composer(mode, window, cx))
            .clone()
    }

    fn compose_in_thread(
        &mut self,
        id: &str,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.comments.threads.iter().find(|thread| thread.id == id) else {
            return;
        };
        if let Some(input) = &self.comments.composer {
            input.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        let initial = edit.then(|| thread.comments[0].text.clone());
        if self.comments.selected() != Some(id) {
            self.select_comment(id.to_owned(), false, window, cx);
        }
        self.comments.editing = edit;
        self.comments.reveal_active = true;
        let input = self.comment_input(window, cx);
        if let Some(initial) = initial {
            input.update(cx, |input, cx| input.set_value(&initial, window, cx));
        }
        input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(crate) fn submit_comment(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> io::Result<bool> {
        if !self.comments_enabled() || text.trim().is_empty() {
            return Ok(false);
        }
        let author = self.name_here(cx);
        if let Some(mut pending) = self.comments.pending.take() {
            pending.comments[0].author = author;
            pending.comments[0].created =
                Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            pending.comments[0].text = text.to_owned();
            let id = pending.id.clone();
            self.comments.threads.push(pending);
            self.activate_comment(Some(id), cx);
        } else if let Some(id) = self.comments.selected().map(str::to_owned)
            && let Some(thread) = self
                .comments
                .threads
                .iter_mut()
                .find(|thread| thread.id == id)
        {
            if self.comments.editing {
                thread.comments[0].text = text.to_owned();
            } else {
                thread.comments.push(Comment::new(author, text.to_owned())?);
            }
        } else {
            return Ok(false);
        }
        self.comments.composer = None;
        self.comments.editing = false;
        self.comments_changed(cx);
        Ok(true)
    }

    fn cancel_comment(&mut self, cx: &mut Context<Self>) {
        if let Some(thread) = self.comments.pending.take() {
            self.editor
                .update(cx, |editor, cx| editor.update_comment(&thread.id, None, cx));
            self.comment_selection_changed(cx);
        }
        self.comments.composer = None;
        self.comments.editing = false;
        cx.notify();
    }

    pub(crate) fn select_comment(
        &mut self,
        id: String,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_comment(Some(id.clone()), cx);
        if let Some(range) = self.editor.read(cx).comment_range(&id) {
            if self.shows_slides() {
                self.go_to_thing_at(range.start, focus_editor, window, cx);
                return;
            }
            self.editor.update(cx, |editor, cx| {
                editor.jump_to(
                    Selection {
                        anchor: range.start,
                        head: range.end,
                    },
                    window,
                    cx,
                );
                if focus_editor {
                    editor.focus_handle(cx).focus(window, cx);
                }
            });
        }
    }

    fn move_comment(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let threads = self.comments.sorted(self.editor.read(cx));
        let count = threads.len();
        if count == 0 {
            return;
        }
        let current = threads
            .iter()
            .position(|(thread, _)| Some(&thread.id) == self.comments.active.as_ref());
        let next = match (current, forward) {
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        let id = threads[next].0.id.clone();
        self.select_comment(id, true, window, cx);
    }

    fn change_comment(&mut self, id: &str, change: Change, cx: &mut Context<Self>) {
        if !self.comments_enabled() {
            return;
        }
        let Some(index) = self
            .comments
            .threads
            .iter()
            .position(|thread| thread.id == id)
        else {
            return;
        };
        if matches!(change, Change::Resolve | Change::Delete) {
            if self.comments.expanded.as_deref() == Some(id) {
                self.comments.expanded = None;
            }
            if self.comments.selected() == Some(id) && self.comments.pending.is_none() {
                self.comments.composer = None;
                self.comments.editing = false;
            }
        }
        let thread = &mut self.comments.threads[index];
        match change {
            Change::Share => thread.shared = !thread.shared,
            Change::Resolve => {
                thread.resolved = !thread.resolved;
                let resolved = thread.resolved;
                self.editor.update(cx, |editor, cx| {
                    editor.update_comment(id, Some(resolved), cx)
                });
            }
            Change::Delete => {
                self.comments.threads.remove(index);
                self.editor
                    .update(cx, |editor, cx| editor.update_comment(id, None, cx));
                self.comment_selection_changed(cx);
            }
        }
        self.comments_changed(cx);
    }

    fn comments_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_dirty(cx);
        self.schedule_recovery(cx);
        cx.emit(Commented);
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum Change {
    Resolve,
    Share,
    Delete,
}

impl Command {
    pub(crate) fn is_comment(self) -> bool {
        matches!(
            self,
            Self::NewComment
                | Self::ShowComments
                | Self::NextComment
                | Self::PreviousComment
                | Self::ResolveComment
                | Self::DeleteComment
        )
    }
}

impl Workspace {
    pub(crate) fn run_comment(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        if !tab.read(cx).comments_enabled() {
            self.status = Some(tr(if tab.read(cx).comments.unreadable {
                key("comments-unreadable")
            } else {
                key("comments-folio-only")
            }));
            return;
        }
        match command {
            Command::ShowComments => self.click_panel(Panel::Comments, window, cx),
            Command::NewComment => {
                self.show_panel(Panel::Comments, window, cx);
                match tab.update(cx, |view, cx| view.new_comment(window, cx)) {
                    Ok(true) => self.status = None,
                    Ok(false) => self.status = Some(tr("comment-select-text")),
                    Err(error) => self.status = Some(comment_error(error)),
                }
            }
            Command::NextComment | Command::PreviousComment => {
                self.show_panel(Panel::Comments, window, cx);
                tab.update(cx, |view, cx| {
                    view.move_comment(command == Command::NextComment, window, cx)
                });
            }
            Command::DeleteComment if !tab.read(cx).may_delete_comment() => {}
            Command::ResolveComment | Command::DeleteComment => {
                tab.update(cx, |view, cx| {
                    if let Some(id) = view.comments.selected().map(str::to_owned) {
                        let change = if command == Command::ResolveComment {
                            Change::Resolve
                        } else {
                            Change::Delete
                        };
                        view.change_comment(&id, change, cx);
                    }
                });
            }
            _ => unreachable!(),
        }
    }
}

fn comment_error(error: io::Error) -> SharedString {
    let mut args = FluentArgs::new();
    args.set(
        "error",
        crate::diagnostics::file_diagnostic(&error)
            .render()
            .to_string(),
    );
    tr_args("comments-error", &args)
}

mod panel;

#[cfg(test)]
mod tests;
