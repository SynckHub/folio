//! What an assistant did to the list of parts of a folio. New names, places and
//! parts are there at once, and one step takes them back. What it wants to
//! delete waits for the person.
use std::{cmp::Reverse, io, path::Path, rc::Rc};

use fluent_bundle::FluentArgs;
use folio_package::Folio;
use gpui_kit::{prelude::*, *};
use shell::agent::{ChatWorkspace as _, Entry, Question, Talk};

use crate::{
    agent_chats::Subject,
    explorer::document_rows::trash_document,
    l10n::{tr, tr_args},
    workspace::Workspace,
};

/// The files and the names of the parts, in their order.
type Listed = Vec<(String, String)>;

/// What waits for the person below an answer.
pub(crate) struct Waiting {
    /// None if the person asked elsewhere. It waits in every conversation then.
    talk: Option<WeakEntity<Talk>>,
    subject: Subject,
    what: What,
}

enum What {
    Delete { file: String, name: String },
    Undo(Undo),
}

/// How the parts were before a request, and as it left them.
struct Undo {
    before: Listed,
    added: Vec<String>,
    after: Listed,
}

/// What a request did to the parts of one folio so far.
#[derive(Default)]
pub(crate) struct Arranged {
    before: Option<Listed>,
    pub added: Vec<String>,
    pub deletes: Vec<String>,
    /// What the conversation says of it.
    pub told: Vec<SharedString>,
}

pub(crate) fn about(key: &'static str, name: &str) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("name", name.to_owned());
    tr_args(key, &args)
}

fn listed(root: &Path) -> io::Result<Listed> {
    let folio = Folio::open(root)?;
    let parts = folio.parts().iter();
    Ok(parts
        .map(|part| (part.file().to_owned(), part.name().to_owned()))
        .collect())
}

impl Arranged {
    /// Keeps how the parts were before the first change.
    pub fn begin(&mut self, root: &Path) -> io::Result<()> {
        if self.before.is_none() {
            self.before = Some(listed(root)?);
        }
        Ok(())
    }
}

impl Workspace {
    /// Leaves to the person what a request wants to delete, and a way back from the rest.
    pub(crate) fn leave_parts(
        &mut self,
        talk: &WeakEntity<Talk>,
        subject: &Subject,
        arranged: Arranged,
    ) {
        let Some(now) = subject.root.as_deref().and_then(|root| listed(root).ok()) else {
            return;
        };
        let mut wait = |what| {
            self.waiting_parts.push(Waiting {
                talk: talk.upgrade().map(|talk| talk.downgrade()),
                subject: subject.clone(),
                what,
            });
        };
        if let Some(before) = arranged.before.filter(|before| *before != now) {
            wait(What::Undo(Undo {
                before,
                added: arranged.added,
                after: now.clone(),
            }));
        }
        for (file, name) in now {
            if arranged.deletes.contains(&file) {
                wait(What::Delete { file, name });
            }
        }
    }

    /// The next request of a conversation says something new about the parts.
    pub(crate) fn forget_waiting_parts(&mut self, talk: &WeakEntity<Talk>) {
        let is_here = talk.upgrade().is_some();
        self.waiting_parts.retain(|one| match &one.talk {
            Some(asked) => asked != talk && asked.upgrade().is_some(),
            None => is_here,
        });
    }

    pub(crate) fn part_questions(&self, cx: &Context<Self>) -> Vec<Question> {
        let talk = self.talk().downgrade();
        let waiting = self.waiting_parts.iter().enumerate();
        let waiting =
            waiting.filter(|(_, one)| one.talk.as_ref().is_none_or(|asked| *asked == talk));
        let questions = waiting.map(|(index, one)| {
            let workspace = cx.weak_entity();
            let decide = Rc::new(move |yes, window: &mut Window, cx: &mut App| {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.decide_part(index, yes, trash_document, window, cx);
                });
            });
            match &one.what {
                What::Delete { name, .. } => Question {
                    detail: Some(tr("explorer-remove-document-detail")),
                    ..Question::plain(
                        about("explorer-remove-document-prompt", name),
                        Some(tr("agent-keep-part")),
                        tr("explorer-remove-document"),
                        decide,
                    )
                },
                What::Undo(_) => Question::plain(
                    about("agent-parts-changed", &one.subject.name),
                    None,
                    tr("agent-undo-parts"),
                    decide,
                ),
            }
        });
        questions.collect()
    }

    pub(crate) fn decide_part(
        &mut self,
        index: usize,
        yes: bool,
        trash: fn(&Path) -> io::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.waiting_parts.len() {
            return;
        }
        let mut waiting = self.waiting_parts.remove(index);
        self.follow_topic(&mut waiting.subject, cx);
        let Some(root) = waiting.subject.root else {
            return;
        };
        let said = match waiting.what {
            What::Delete { name, .. } if !yes => about("agent-kept-part", &name),
            What::Delete { file, name } => {
                self.remove_explorer_document(&root, &file, trash, window, cx);
                let is_there = |parts: Listed| parts.iter().any(|(there, _)| *there == file);
                // The rest of what the request did can still be undone.
                for other in &mut self.waiting_parts {
                    if let What::Undo(undo) = &mut other.what
                        && other.subject.root.as_ref() == Some(&root)
                        && listed(&root).is_ok_and(|now| {
                            undo.after
                                .iter()
                                .filter(|(there, _)| *there != file)
                                .eq(&now)
                        })
                    {
                        undo.after.retain(|(there, _)| *there != file);
                        undo.before.retain(|(there, _)| *there != file);
                        undo.added.retain(|there| *there != file);
                    }
                }
                // Why it is still there is said where every error of a file is.
                match listed(&root).is_ok_and(is_there) {
                    true => about("agent-part-stays", &name),
                    false => about("agent-removed-part", &name),
                }
            }
            What::Undo(undo) => match listed(&root) {
                Ok(now) if now == undo.after => {
                    self.undo_parts(&root, &undo, trash, window, cx);
                    tr("agent-parts-undone")
                }
                Ok(_) => tr("agent-parts-changed-since"),
                Err(error) => return self.file_error(&root, error, cx),
            },
        };
        if let Some(talk) = waiting.talk.and_then(|talk| talk.upgrade()) {
            talk.update(cx, |talk, cx| talk.note(Entry::Activity(said), cx));
        }
        cx.notify();
    }

    fn undo_parts(
        &mut self,
        root: &Path,
        undo: &Undo,
        trash: fn(&Path) -> io::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What was written in them since is in the Trash.
        for file in &undo.added {
            self.remove_explorer_document(root, file, trash, window, cx);
        }
        for (file, name) in &undo.before {
            let is_other = |(there, now): &&(String, String)| there == file && now != name;
            if undo.after.iter().any(|part| is_other(&part)) {
                self.rename_part(root, file, name, window, cx);
            }
        }
        let place = |file: &str| undo.before.iter().position(|(there, _)| there == file);
        let ordered = Folio::open(root).and_then(|mut folio| {
            let mut parts = folio.parts().to_vec();
            parts.sort_by_key(|part| Reverse(place(part.file()).map(Reverse)));
            if parts != folio.parts() {
                folio.write_parts(&parts)?;
                self.changed_folio(root, &folio, window, cx);
            }
            Ok(())
        });
        if let Err(error) = ordered {
            self.file_error(root, error, cx);
        }
    }
}
