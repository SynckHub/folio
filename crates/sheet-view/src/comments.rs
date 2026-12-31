//! The comments of a book: on cells, on records and on words of a text.
use std::rc::Rc;

use fluent_bundle::FluentArgs;
use folio_editor::Selection;
use gpui_kit::{component::input::TextareaState, prelude::*, *};
use sheet_core::{About, Anchor, Block, Id, Thread};
use sheet_format::{Cells, Comment};
use shell::{
    comments::{
        self, CommentTime, CommentsPanel, Compose, Composer, Filter, Group, Kind, Target,
        ThreadAction,
    },
    metrics,
    palette::Palette,
    settings::Interface,
};

use crate::{
    book_view::{BookEvent, BookView},
    frame::GridFrame,
    l10n::{tr, tr_args},
};

/// How far the sign of a comment reaches from the corner of its cell.
const SIGN: Pixels = px(10.);

/// What the panel shows of a book.
#[derive(Default)]
pub(crate) struct Comments {
    pub active: Option<String>,
    expanded: bool,
    reveal: bool,
    filter: Filter,
    scroll: ScrollHandle,
    draft: Option<Draft>,
}

struct Draft {
    kind: DraftKind,
    input: Entity<TextareaState>,
    /// What had the caret, which gets it back.
    before: Option<FocusHandle>,
}

enum DraftKind {
    New(About, SharedString),
    Reply(String),
    Edit(String),
}

pub(crate) fn author(cx: &App) -> String {
    cx.global::<Interface>().comment_author()
}

impl BookView {
    /// Starts a comment on what is selected: words, or cells.
    pub(crate) fn new_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // In the text of an AI it is about all of it.
        let words = self.focused_words(window, cx);
        let kind = if words.is_some_and(|id| !self.is_note(id)) {
            self.words_here(window, cx).map(|(tab, anchor)| {
                let label = tr("comment-on-text");
                DraftKind::New(About::Text(tab, anchor), label)
            })
        } else {
            self.range().map(|(id, cells)| {
                let mut args = FluentArgs::new();
                args.set("place", self.place_label().to_string());
                DraftKind::New(About::Cells(id, cells), tr_args("comment-on-place", &args))
            })
        };
        match kind {
            Some(kind) => {
                self.comments.active = None;
                self.compose(kind, "", window, cx);
            }
            None => {
                self.notice = Some(tr("comment-needs-place"));
                cx.notify();
            }
        }
    }

    fn compose(
        &mut self,
        kind: DraftKind,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = match kind {
            DraftKind::New(..) => Compose::New,
            DraftKind::Reply(_) => Compose::Reply,
            DraftKind::Edit(_) => Compose::Edit,
        };
        let before = match self.comments.draft.take() {
            Some(draft) => draft.before,
            None => window.focused(cx),
        };
        let input = comments::composer(mode, window, cx);
        input.update(cx, |input, cx| input.set_value(text, window, cx));
        input.focus_handle(cx).focus(window, cx);
        self.comments.draft = Some(Draft {
            kind,
            input,
            before,
        });
        cx.notify();
    }

    fn post_comment(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.trim();
        let Some(draft) = self.comments.draft.take_if(|_| !text.is_empty()) else {
            return;
        };
        let comment = match Comment::new(author(cx), text.to_owned()) {
            Ok(comment) => comment,
            Err(error) => {
                self.notice = Some(error.to_string().into());
                self.comments.draft = Some(draft);
                cx.notify();
                return;
            }
        };
        let done = match draft.kind {
            DraftKind::New(about, _) => {
                self.edit("step-comment", cx, |book| book.add_thread(about, comment))
            }
            DraftKind::Reply(thread) => self.edit("step-comment", cx, |book| {
                book.reply(&thread, comment)?;
                Ok(thread)
            }),
            DraftKind::Edit(thread) => self.edit("step-comment", cx, |book| {
                let first = book.thread(&thread).ok_or("it is not there")?;
                let id = first.comments[0].id.clone();
                book.change_comment(&thread, &id, text)?;
                Ok(thread)
            }),
        };
        if let Some(thread) = done {
            self.comments.active = Some(thread);
            self.comments.expanded = true;
            self.comments.reveal = true;
        }
        draft
            .before
            .as_ref()
            .unwrap_or(&self.focus)
            .focus(window, cx);
        cx.notify();
    }

    fn change_thread(
        &mut self,
        id: &str,
        action: ThreadAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.book.thread(id) else {
            return;
        };
        let (first, resolved) = (thread.comments[0].clone(), thread.resolved);
        self.comments.active = Some(id.to_owned());
        self.comments.expanded = true;
        match action {
            ThreadAction::Reply => self.compose(DraftKind::Reply(id.into()), "", window, cx),
            ThreadAction::Edit => {
                self.compose(DraftKind::Edit(id.into()), &first.text, window, cx);
            }
            ThreadAction::Resolve => {
                self.edit("step-comment", cx, |book| book.resolve(id, !resolved));
            }
            ThreadAction::Delete => {
                self.edit("step-comment", cx, |book| {
                    book.delete_comment(id, &first.id)
                });
            }
            ThreadAction::Share => {}
        }
    }

    /// The panel follows the selection to the comment that is there.
    pub fn follow_comment(&mut self, window: &Window, cx: &App) {
        if self.comments.draft.is_some() {
            return;
        }
        let here = match self.focused_text(window, cx) {
            Some(editor) => editor.read(cx).comment_at_selection().map(str::to_owned),
            None => self
                .active()
                .and_then(|(id, row, column)| self.thread_at(id, (row, column)))
                .map(|thread| thread.id.clone()),
        };
        if let Some(here) = here
            && self.comments.active.as_ref() != Some(&here)
        {
            self.show_comment(here);
        }
    }

    pub(crate) fn show_comment(&mut self, thread: String) {
        self.comments.active = Some(thread);
        self.comments.expanded = true;
        self.comments.reveal = true;
    }

    /// The open conversation about a cell.
    pub(crate) fn thread_at(&self, id: Id, cell: (u32, u32)) -> Option<&Thread> {
        let tab = self.book.doc().place(id)?.0;
        self.book.doc().tabs[tab].threads.iter().find(|thread| {
            let there = self.book.thread_cells(thread);
            !thread.resolved
                && there.is_some_and(|(of, cells)| of == id && cells.contains(cell.0, cell.1))
        })
    }

    /// The comment whose sign in the corner of a cell is at a point.
    pub(crate) fn comment_sign(
        &self,
        frame: &GridFrame,
        cell: (u32, u32),
        at: Point<Pixels>,
    ) -> Option<String> {
        let rect = frame.rect(Cells::cell(cell.0, cell.1));
        let near = at.x > rect.right() - SIGN && at.y < rect.top() + SIGN;
        let thread = self.thread_at(frame.id(), cell).filter(|_| near)?;
        Some(thread.id.clone())
    }

    /// Why the cell under the pointer has a sign: a comment, or what is wrong.
    pub(crate) fn mark_note(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some(question) = self.hovered_question(p, cx) {
            return Some(question);
        }
        let (id, cell) = self.hovered_cell()?;
        let note = |text: SharedString| div().line_clamp(8).child(text);
        let mut notes = Vec::new();
        if let Some(thread) = self.thread_at(id, cell) {
            let first = &thread.comments[0];
            let author = div().font_weight(FontWeight::SEMIBOLD);
            let text = note(first.text.clone().into());
            notes.push(div().child(author.child(first.author.clone())).child(text));
        }
        for finding in self.findings_at(id, cell) {
            let message = crate::book_view::sentence(&finding.message);
            notes.push(note(message.into()));
        }
        notes.extend(self.path_note(id, cell).map(&note));
        notes.extend(self.answer_note((id, cell.0, cell.1)).map(&note));
        let hint = || {
            let hint = tr(match cfg!(target_os = "macos") {
                true => "link-hint-macos",
                false => "link-hint",
            });
            div().text_color(p.muted).child(hint)
        };
        if let Some(link) = self.book.link(id, cell.0, cell.1) {
            notes.push(div().child(note(link.into())).child(hint()));
        }
        if let Some((table, values)) = self.record_note(id, cell) {
            let name = div().font_weight(FontWeight::SEMIBOLD).child(table);
            let values = values.into_iter().map(|(column, value)| {
                let column = div().flex_none().text_color(p.muted).child(column);
                let value = div().flex_1().min_w_0().line_clamp(2).child(value);
                div().flex().gap(metrics::S6).child(column).child(value)
            });
            notes.push(div().child(name).children(values).child(hint()));
        }
        if notes.is_empty() {
            return None;
        }
        let rect = self.cell_rect(id, cell)?;
        let content = shell::interaction::floating_surface(p)
            .max_w(px(320.))
            .p(metrics::S8)
            .flex()
            .flex_col()
            .gap(metrics::S6)
            .text_size(metrics::text_small(cx))
            .text_color(p.ink)
            .children(notes);
        let at = point(rect.right() + metrics::S6, rect.top());
        let layer = anchored()
            .position(at)
            .snap_to_window_with_margin(metrics::S8)
            .child(content);
        Some(deferred(layer).into_any_element())
    }

    /// The whole question under the pointer on the name of its column.
    fn hovered_question(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (id, column) = self.hovered_name()?;
        let said = match self.question_of(id, column) {
            Some(question) => question.text.into(),
            None => self.relation_note(id, column)?,
        };
        let rect = self.cell_rect(id, (1, column))?;
        let content = shell::interaction::floating_surface(p)
            .max_w(px(320.))
            .p(metrics::S8)
            .text_size(metrics::text_small(cx))
            .text_color(p.ink)
            .child(said);
        let layer = anchored()
            .position(point(rect.left(), rect.bottom() + metrics::S4))
            .snap_to_window_with_margin(metrics::S8)
            .child(content);
        Some(deferred(layer).into_any_element())
    }

    /// All of them in the order of their places, each with its sheet and its cells.
    fn threads(&self) -> Vec<(usize, &Thread, Option<(Id, Cells)>)> {
        let doc = self.book.doc();
        let mut all = Vec::new();
        for (index, tab) in doc.tabs.iter().enumerate() {
            for thread in &tab.threads {
                let cells = self.book.thread_cells(thread);
                let place = match (cells, &thread.anchor) {
                    (Some((id, cells)), _) => doc
                        .place(id)
                        .map(|(_, block)| (block, cells.row, cells.column)),
                    (None, Anchor::Text(words)) => tab
                        .blocks
                        .iter()
                        .position(|block| is_in(block, &words.quote))
                        .map(|block| (block, 0, 0)),
                    _ => None,
                };
                all.push((index, place, thread, cells));
            }
        }
        all.sort_by_key(|(index, place, thread, _)| {
            (*index, place.is_none(), *place, thread.resolved)
        });
        let all = all.into_iter();
        all.map(|(index, _, thread, cells)| (index, thread, cells))
            .collect()
    }

    /// Goes to the comment after the one in front, or to the one before it.
    pub(crate) fn move_comment(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let threads = self.threads();
        let ids: Vec<_> = threads.iter().map(|(_, thread, _)| &thread.id).collect();
        let now = ids
            .iter()
            .position(|id| Some(*id) == self.comments.active.as_ref());
        let next = match (now, forward) {
            (Some(at), true) => (at + 1) % ids.len(),
            (Some(at), false) => (at + ids.len() - 1) % ids.len(),
            (None, true) => 0,
            (None, false) => ids.len().saturating_sub(1),
        };
        if let Some(id) = ids.get(next).map(|id| id.to_string()) {
            self.go_to_comment(&id, window, cx);
            self.show_comment(id);
        }
        cx.emit(BookEvent::ShowComments);
    }

    fn go_to_comment(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = self.comments.active.as_deref() == Some(id);
        self.comments.expanded = !is_same || !self.comments.expanded;
        self.comments.active = Some(id.to_owned());
        self.comments.draft = None;
        cx.notify();
        let doc = self.book.doc();
        let found = doc.tabs.iter().enumerate().find_map(|(tab, there)| {
            let thread = there.threads.iter().find(|thread| thread.id == id)?;
            Some((tab, thread.clone()))
        });
        let Some((tab, thread)) = found else {
            return;
        };
        if let Some((section, cells)) = self.book.thread_cells(&thread) {
            self.go_to(section, cells, window, cx);
        } else if let Anchor::Text(_) = thread.anchor {
            self.show_tab(tab, window, cx);
            self.sync_texts(window, cx);
            let editors = self.editors();
            let place = editors.into_iter().find_map(|editor| {
                let range = editor.read(cx).comment_range(id)?;
                Some((editor, range))
            });
            if let Some((editor, range)) = place {
                editor.update(cx, |editor, cx| {
                    let selection = Selection {
                        anchor: range.start,
                        head: range.end,
                    };
                    editor.jump_to(selection, window, cx);
                    editor.focus_handle(cx).focus(window, cx);
                });
            }
        }
    }

    pub(crate) fn comment_filter(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        comments::filter_button(self.comments.filter, p, cx, move |filter, cx| {
            let _ = view.update(cx, |view, cx| {
                view.comments.filter = filter;
                cx.notify();
            });
        })
        .into_any_element()
    }

    pub(crate) fn comments_panel(
        &mut self,
        width: f32,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let author = author(cx);
        let reveal = std::mem::take(&mut self.comments.reveal);
        let mut groups: Vec<Group> = Vec::new();
        let doc = self.book.doc();
        for (index, thread, cells) in self.threads() {
            let name: SharedString = match (&thread.anchor, cells) {
                (_, Some((id, _))) => self.section_label(id),
                (Anchor::Lost(name, _), _) => name.clone().into(),
                _ => tr("text"),
            };
            let label = if doc.tabs.len() > 1 {
                format!("{} · {name}", doc.tabs[index].name).into()
            } else {
                name
            };
            if groups.last().is_none_or(|group| group.label != label) {
                let name = SharedString::from(format!("group-{index}"));
                groups.push(Group {
                    id: (name, groups.len()).into(),
                    label,
                    threads: Vec::new(),
                });
            }
            let group = groups.last_mut().expect("there is one");
            let shown = self.shown_thread(thread, cells, &author);
            group.threads.push(shown);
        }
        let view = cx.weak_entity();
        let active = self.comments.active.as_deref();
        CommentsPanel {
            width,
            groups,
            active,
            expanded: active.filter(|_| self.comments.expanded),
            composer: self
                .comments
                .draft
                .as_ref()
                .map(|draft| draft.composer(cx.weak_entity())),
            on_page_editor: None,
            scroll: &self.comments.scroll,
            reveal_active: reveal,
            filter: self.comments.filter,
            author: &author,
            on_select: {
                let view = view.clone();
                Rc::new(move |key, _, window, cx| {
                    let _ = view.update(cx, |view, cx| view.go_to_comment(key, window, cx));
                })
            },
            on_change: Rc::new(move |key, action, window, cx| {
                let _ = view.update(cx, |view, cx| view.change_thread(key, action, window, cx));
            }),
        }
        .render(p, cx)
    }

    fn shown_thread<'a>(
        &self,
        thread: &'a Thread,
        cells: Option<(Id, Cells)>,
        author: &str,
    ) -> comments::Thread<'a> {
        let said = |comment: &'a Comment| comments::Comment {
            author: &comment.author,
            text: &comment.text,
        };
        let (root, replies) = thread.comments.split_first().expect("it has one");
        let mut actions = vec![ThreadAction::Reply, ThreadAction::Resolve];
        if root.author == author {
            actions.push(ThreadAction::Edit);
        }
        actions.push(ThreadAction::Delete);
        // Where it is, and what is there now.
        let quote = match (&thread.anchor, cells) {
            (_, Some((id, cells))) => {
                let shown = self.book.shown_text(id, cells.row, cells.column);
                let place = cells.to_string();
                match shown.is_empty() || cells.count() > 1 {
                    true => place,
                    false => format!("{place}  {shown}"),
                }
            }
            (Anchor::Lost(_, cells), _) => cells.to_string(),
            (Anchor::Text(anchor), _) => anchor.quote.clone(),
            (Anchor::Cells(..), None) => String::new(),
        };
        comments::Thread {
            id: thread.id.clone(),
            kind: Kind::Note,
            root: said(root),
            created: CommentTime::rfc3339(&root.created),
            replies: replies.iter().map(said).collect(),
            quote: (!quote.is_empty()).then(|| quote.into()),
            attached: cells.is_some() || self.has_words(thread),
            resolved: thread.resolved,
            shared: None,
            share_label: None,
            actions,
        }
    }

    /// Whether the words of a conversation are still there.
    fn has_words(&self, thread: &Thread) -> bool {
        let Anchor::Text(anchor) = &thread.anchor else {
            return false;
        };
        let tab = self
            .book
            .doc()
            .tabs
            .iter()
            .find(|tab| tab.threads.iter().any(|there| there.id == thread.id));
        tab.is_some_and(|tab| {
            let mut blocks = tab.blocks.iter();
            blocks.any(|block| is_in(block, &anchor.quote))
        })
    }

    pub(crate) fn section_label(&self, id: Id) -> SharedString {
        self.book
            .section(id)
            .map_or_else(|_| SharedString::default(), |s| s.name.clone().into())
    }
}

fn is_in(block: &Block, words: &str) -> bool {
    let text = match block {
        Block::Section(section) => section.words(),
        _ => None,
    };
    text.is_some_and(|text| text.contains(words))
}

impl Draft {
    fn composer(&self, view: WeakEntity<BookView>) -> Composer<'_> {
        Composer {
            target: match &self.kind {
                DraftKind::New(_, label) => Target::New(label.clone()),
                DraftKind::Reply(thread) => Target::Reply(thread),
                DraftKind::Edit(thread) => Target::Edit(thread),
            },
            input: self.input.clone(),
            on_post: {
                let view = view.clone();
                Rc::new(move |text, window, cx| {
                    let _ = view.update(cx, |view, cx| view.post_comment(text, window, cx));
                })
            },
            on_cancel: Rc::new(move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    let before = view.comments.draft.take().and_then(|draft| draft.before);
                    before.as_ref().unwrap_or(&view.focus).focus(window, cx);
                    cx.notify();
                });
            }),
            on_click_away: None,
        }
    }
}
