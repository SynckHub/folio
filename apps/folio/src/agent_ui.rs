use std::{rc::Rc, sync::Arc};

use fluent_bundle::FluentArgs;
use folio_editor::{BufferSnapshot, Editor, ReviewPreview, Selection};
use folio_format::{FieldValue, Fields};
use gpui_kit::{prelude::*, *};
use shell::agent::{
    AgentTools, Assistants, Attachment, ChatWorkspace as _, Entry, ProposedEdit, ProposedEdits,
};
use slide_format::Deck;

use crate::{
    agent::{Decided, Proposals, WorkingCopy, clause_at, clause_label},
    documents::{DocumentView, Mode},
    explorer::properties::page_label,
    l10n::{tr, tr_args},
    other_agents::OtherAgents,
    palette::{CommandFamily, Palette},
    preferences::Settings,
    workspace::{Overlay, Panel, Workspace},
};

/// What an assistant was given, and how much of its work the document shows.
pub(crate) struct Given {
    snapshot: BufferSnapshot,
    pub fields: Option<Arc<Fields>>,
    /// Its copy: the document's text and fields, with the open suggestions.
    sent: WorkingCopy,
    pub shown: WorkingCopy,
    /// There was no text to protect, so the assistant writes into the document
    /// itself.
    draft: bool,
    /// The whole folio had no text, so its page settings are nobody's yet.
    pub is_new: bool,
    /// The slides as the last change left them, and whether the person had changed some of the
    /// same lines meanwhile, which stay theirs.
    left: Option<String>,
    pub left_out: bool,
}

impl Given {
    pub(crate) fn new(editor: &Editor, sent: WorkingCopy) -> Self {
        Self {
            snapshot: editor.snapshot().clone(),
            fields: editor.package_fields().cloned(),
            draft: sent.text.trim().is_empty(),
            shown: sent.clone(),
            sent,
            is_new: false,
            left: None,
            left_out: false,
        }
    }
}

impl DocumentView {
    /// Bring the assistant's copy into the document: at once where there was no
    /// text, otherwise as proposals for the text it was given.
    pub(crate) fn show_agent_copy(
        &mut self,
        given: &mut Given,
        new: WorkingCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if new == given.shown {
            return;
        }
        let WorkingCopy {
            text: shown,
            fields: was,
        } = std::mem::replace(&mut given.shown, new);
        let new = given.shown.text.as_str();
        // Someone who writes there too has a text of their own after all.
        given.draft &= self.editor.read(cx).snapshot().text() == shown;
        let mut proposals = if given.draft {
            if shown != new {
                let kept = common_prefix(&shown, new);
                let (range, more) = (kept..shown.len(), &new[kept..]);
                self.editor.update(cx, |editor, cx| {
                    if shown == given.sent.text {
                        editor.replace_source_range(range, more, window, cx);
                    } else {
                        editor.continue_source_edit(range, more, window, cx);
                    }
                    given.snapshot = editor.snapshot().clone();
                });
            }
            Proposals::default()
        } else {
            let parse = if !self.is_document() {
                folio_format::parse_plain_text
            } else {
                folio_format::parse
            };
            let counter = self.editor.read(cx).clause_counter();
            let old = parse(&given.snapshot.text());
            Proposals::between(&given.snapshot, &old, &parse(new), &counter)
        };
        if let (Some(old), Some(new)) = (&given.fields, &given.shown.fields) {
            let mut old = (**old).clone();
            self.fill_fields(&mut old, was.as_deref(), new, given, cx);
            proposals.add_fields(&old, new);
        }
        // These take the place of the open ones, which they include.
        self.suggestions = proposals;
        self.refresh_review_marks(cx);
        cx.notify();
    }

    /// Gives the fields that had no value the one of the assistant, and `old` too: there is
    /// nothing of the person to compare it with. A page setting is for every document, so that
    /// takes a new folio, but the title and the language take nothing away. An undo of a text that
    /// the assistant writes itself leaves them, where nothing uses them.
    fn fill_fields(
        &mut self,
        old: &mut Fields,
        was: Option<&Fields>,
        new: &Fields,
        given: &Given,
        cx: &mut Context<Self>,
    ) {
        let Some(now) = self.editor.read(cx).package_fields().cloned() else {
            return;
        };
        let is_empty = |value: Option<&FieldValue>| {
            value.is_none_or(|value| {
                value.canonical().is_none() && value.formula().is_none() && value.source().is_none()
            })
        };
        let mut filled = (*now).clone();
        for (name, value) in new.iter() {
            let is_quiet = page_label(name).is_none() || matches!(name, "title" | "language");
            let is_free = is_empty(old.get(name)) && (given.is_new || is_quiet);
            // A value that the person gave it meanwhile is theirs.
            let there = now.get(name);
            let is_own = is_empty(there) || there == was.and_then(|was| was.get(name));
            if is_free && is_own {
                filled.set_field(name, value.clone()).expect("its own name");
                old.set_field(name, value.clone()).expect("its own name");
            }
        }
        if filled != *now {
            let is_draft = given.draft;
            self.editor.update(cx, |editor, cx| {
                editor.set_package_fields(Some(Arc::new(filled)), cx);
                if !is_draft {
                    editor.record_field_edit(now);
                }
            });
        }
    }

    /// Brings the assistant's copy of a presentation onto the slides. All of a request is one
    /// step to undo, unless the person did something meanwhile.
    pub(crate) fn take_agent_slides(
        &mut self,
        given: &mut Given,
        new: WorkingCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = std::mem::replace(&mut given.shown, new).text;
        let new = given.shown.text.as_str();
        if from == new {
            return;
        }
        let was = Deck::parse(&from);
        let read = |text: &str| {
            let mut deck = Deck::parse(text);
            deck.keep_ids(&was);
            deck
        };
        // What the person did comes after it, and stays where both changed the same.
        let join = |view: &Self, cx: &App| {
            let mine = view.editor.read(cx).snapshot().text();
            let person = was.difference(&read(&mine));
            let mut change = was.difference(&read(new));
            let gave_way = change.give_way(&person);
            let mut deck = was.clone();
            deck.apply(&change);
            deck.apply(&person);
            (mine, deck.text(), gave_way || deck.lacks(&change))
        };
        let (mut mine, mut text, mut is_left_out) = join(self, cx);
        if self.is_writing_in_change(&text) {
            self.finish_writing(window, cx);
            (mine, text, is_left_out) = join(self, cx);
        }
        let continues = given.left.as_ref() == Some(&mine);
        self.take_slides(&text, continues, window, cx);
        given.left = Some(text);
        given.left_out |= is_left_out;
    }

    /// What the conversation says of the suggestions, with the name of the
    /// document if the person asked from another part.
    pub(crate) fn suggested(&self, given: &Given, name: Option<&str>, cx: &App) -> Option<Entry> {
        let count = self.suggestions.open(self.editor.read(cx)).count();
        // Only values that were filled in, or a text that it wrote itself.
        let is_done = count == 0 && (given.draft || given.shown.text == given.sent.text);
        if given.shown == given.sent || (is_done && !self.is_slides()) {
            return None;
        }
        let mut args = FluentArgs::new();
        args.set("count", count);
        args.set("name", name.unwrap_or_default());
        if self.is_slides() {
            let key = name.map_or("agent-slides", |_| "agent-slides-in");
            return Some(Entry::Activity(tr_args(key, &args)));
        }
        let key = name.map_or("agent-suggested", |_| "agent-suggested-in");
        Some(Entry::Activity(tr_args(key, &args)))
    }

    /// Whether an assistant is working on a copy that has the open suggestions.
    fn is_held(&self) -> bool {
        self.agent_holder.strong_count() > 0
    }

    pub fn decide_agent(
        &mut self,
        id: Option<usize>,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == Mode::Output {
            return;
        }
        if self.is_held() {
            return;
        }
        let Some(Decided {
            decision,
            edits,
            fields,
        }) = self.suggestions.decision(id, accept, self.editor.read(cx))
        else {
            return;
        };
        self.suggestions.restore(&decision, true);
        let text_changed = !edits.is_empty();
        self.editor.update(cx, |editor, cx| {
            if !decision.is_empty() {
                editor.apply_review_decision(edits, Rc::new(decision), window, cx);
            }
            editor.focus_handle(cx).focus(window, cx);
        });
        self.commit_fields(fields, cx);
        if !text_changed {
            self.refresh_review_marks(cx);
        }
        cx.notify();
    }

    pub fn agent_context(&self, cx: &App) -> Option<Attachment> {
        if self.shows_slides() {
            return self.slide_context();
        }
        let editor = self.editor.read(cx);
        let selection = editor.selections()[0];
        let range = selection.range();
        if !range.is_empty() {
            let text: String = editor.snapshot().text_for_range(range).collect();
            return Some(Attachment {
                label: tr("agent-selection"),
                text: text.into(),
            });
        }
        let numbers = editor.clause_counter().numbers(&self.syntax.document);
        let number = clause_at(&numbers, selection.head)?;
        let first = number.clause.node.text().lines().next().unwrap_or("");
        Some(Attachment {
            label: clause_label(number),
            text: first.trim().to_owned().into(),
        })
    }

    fn reveal_agent_edit(&self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut pending = self.suggestions.pending();
        let item = pending.find(|(index, _)| *index == id);
        let Some(range) = item.and_then(|(_, item)| item.resolve(self.editor.read(cx))) else {
            return;
        };
        self.editor.update(cx, |editor, cx| {
            editor.jump_to(
                Selection {
                    anchor: range.start,
                    head: range.end,
                },
                window,
                cx,
            );
            editor.focus_handle(cx).focus(window, cx);
        });
    }
}

/// The length of what both texts begin with.
fn common_prefix(old: &str, new: &str) -> usize {
    let same = old
        .chars()
        .zip(new.chars())
        .take_while(|(old, new)| old == new);
    same.map(|(ch, _)| ch.len_utf8()).sum()
}

/// The text of a change on its card, formatted as in the document. `preview` is
/// there when the document has the text.
pub(crate) fn change_text(
    editor: &Editor,
    preview: Option<ReviewPreview>,
    source: &str,
    family: CommandFamily,
    cx: &App,
) -> AnyElement {
    let p = Palette::interface(cx);
    let font = font(cx.global::<Settings>().interface.interface_font.family());
    preview
        .unwrap_or_else(|| editor.detached_review_preview(source))
        .into_text(&font, family.color(p), p.dark)
        .map_or_else(
            || {
                let shown = match source.trim() {
                    "" => tr("review-whitespace"),
                    source => source.to_owned().into(),
                };
                div().child(shown).into_any_element()
            },
            IntoElement::into_any_element,
        )
}

pub(crate) struct FolioTools(pub Entity<DocumentView>);

impl AgentTools for FolioTools {
    fn proposals(&self, editable: bool, cx: &App) -> ProposedEdits {
        let view = self.0.read(cx);
        let editor = view.editor.read(cx);
        let suggestions = &view.suggestions;
        if view.is_held() {
            return ProposedEdits {
                can_accept_all: false,
                items: Vec::new(),
            };
        }
        let after = editor.proposal_previews();
        let render = |preview, source: &str, family| {
            (!source.is_empty()).then(|| change_text(editor, preview, source, family, cx))
        };
        ProposedEdits {
            can_accept_all: editable && suggestions.decision(None, true, editor).is_some(),
            items: suggestions
                .open(editor)
                .map(|(id, item)| {
                    if item.is_field() {
                        let value = |text: &SharedString, family: CommandFamily| {
                            let color = family.color(Palette::interface(cx));
                            div()
                                .text_color(color)
                                .child(text.clone())
                                .into_any_element()
                        };
                        return ProposedEdit {
                            id,
                            title: item.title.clone(),
                            before: Some(value(&item.before, CommandFamily::Red)),
                            after: Some(value(&item.after, CommandFamily::Green)),
                            valid: item.is_valid(editor),
                        };
                    }
                    let range = item.resolve(editor);
                    ProposedEdit {
                        id,
                        title: item.title.clone(),
                        before: render(
                            range
                                .clone()
                                .filter(|range| !range.is_empty())
                                .and_then(|range| editor.review_preview(range)),
                            &item.before,
                            CommandFamily::Red,
                        ),
                        after: render(
                            range.as_ref().and_then(|_| after.get(&id).cloned()),
                            &item.after,
                            CommandFamily::Green,
                        ),
                        valid: range.is_some(),
                    }
                })
                .collect(),
        }
    }

    fn reveal(&self, id: usize, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |view, cx| view.reveal_agent_edit(id, window, cx));
    }

    fn decide(&self, id: Option<usize>, accept: bool, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |view, cx| view.decide_agent(id, accept, window, cx));
    }
}

impl Workspace {
    /// Connect the assistants when their panel or their settings are open, and
    /// look again at those with a problem when the user comes back to Folio.
    pub(crate) fn look_for_assistants(&self, returning: bool, cx: &mut Context<Self>) {
        let settings = matches!(self.overlay, Some(Overlay::Settings(_)));
        if !settings && !self.panel_visible(Panel::Agent, cx) {
            return;
        }
        Assistants::look_for::<Settings>(returning, settings, cx);
        if settings {
            OtherAgents::look(returning, cx);
        }
    }

    /// Show the conversation, ready to write.
    pub(crate) fn show_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_panel(Panel::Agent, window, cx);
        match self.about(cx).is_empty() {
            true => self.panel_focus(Panel::Agent, cx).focus(window, cx),
            false => self.write_to_agent(window, cx),
        }
    }
}
