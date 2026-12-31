use std::{any::Any, io, ops::Range, path::Path, rc::Rc};

use folio_editor::StructureChange;
use folio_package::{CommentThread, Folio, FolioDocument, PackageError};
use gpui_kit::*;

use super::Workspace;
use crate::{comments::edit_anchors, documents::DocumentView, l10n::tr, tracking::author_here};

struct LinkedEdit {
    open: Vec<EntityId>,
    closed: Vec<ClosedMemberEdit>,
}

pub(super) struct ClosedMemberEdit {
    id: String,
    before: String,
    after: String,
    comments_before: Vec<CommentThread>,
    comments_after: Vec<CommentThread>,
}

impl ClosedMemberEdit {
    pub fn new(
        folio: &Folio,
        entry: &FolioDocument,
        source: &str,
        edits: &[(Range<usize>, String)],
    ) -> io::Result<Self> {
        if folio.document_bytes(entry.file())? != source.as_bytes()
            || !folio.documents().contains(entry)
        {
            return Err(PackageError::StaleArchive.into());
        }
        let mut after = source.to_owned();
        for (range, replacement) in edits.iter().rev() {
            after.replace_range(range.clone(), replacement);
        }
        let comments_before = folio.comments(entry.id())?;
        let comments_after = edit_anchors(comments_before.clone(), &after, edits, |thread| {
            thread.anchor.resolve(source)
        });
        Ok(Self {
            id: entry.id().to_owned(),
            before: source.to_owned(),
            after,
            comments_before,
            comments_after,
        })
    }

    fn write(folio: &mut Folio, edits: &[Self], redo: bool, author: &str) -> io::Result<()> {
        folio.set_author(author);
        let documents = folio.documents().to_vec();
        let mut texts = Vec::new();
        let mut comments = Vec::new();
        for edit in edits {
            let entry = documents
                .iter()
                .find(|entry| entry.id() == edit.id)
                .ok_or(PackageError::StaleArchive)?;
            let (before, after, comments_before, comments_after) = if redo {
                (
                    &edit.before,
                    &edit.after,
                    &edit.comments_before,
                    &edit.comments_after,
                )
            } else {
                (
                    &edit.after,
                    &edit.before,
                    &edit.comments_after,
                    &edit.comments_before,
                )
            };
            if folio.document_bytes(entry.file())? != before.as_bytes()
                || folio.comments(entry.id())? != *comments_before
            {
                return Err(PackageError::StaleArchive.into());
            }
            texts.push((entry.file(), after.as_bytes()));
            if comments_before != comments_after {
                comments.push((entry.id(), comments_after.as_slice()));
            }
        }
        folio.write_documents_with_comments(&documents, &texts, None, &comments)
    }
}

impl Workspace {
    /// Check all participants before writing the archive or changing any buffer.
    pub(super) fn apply_member_edits(
        &mut self,
        open: Vec<(Entity<DocumentView>, StructureChange)>,
        closed: Option<(&Path, Folio, Vec<ClosedMemberEdit>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open: Vec<_> = open
            .into_iter()
            .filter(|(_, change)| !change.is_empty())
            .collect();
        if open.is_empty() && closed.is_none() {
            return;
        }
        for (tab, change) in &open {
            if let Some(reason) = tab.read(cx).editor.read(cx).structure_refusal(change) {
                tab.read(cx).editor.clone().update(cx, |_, cx| {
                    cx.emit(folio_editor::EditorEvent::TableRefused(reason));
                });
                return;
            }
        }
        let archive = if let Some((root, mut folio, edits)) = closed {
            if let Err(error) = ClosedMemberEdit::write(&mut folio, &edits, true, &author_here(cx))
            {
                self.file_error(root, error, cx);
                return;
            }
            Some((root, edits))
        } else {
            None
        };
        let (root, closed) =
            archive.map_or((None, Vec::new()), |(root, edits)| (Some(root), edits));
        let group = (open.len() > 1 || !closed.is_empty()).then(|| {
            Rc::new(LinkedEdit {
                open: open.iter().map(|(tab, _)| tab.entity_id()).collect(),
                closed,
            }) as Rc<dyn Any>
        });
        for (tab, change) in open {
            tab.read(cx).editor.clone().update(cx, |editor, cx| {
                editor.apply_structure_change(change, window, cx);
                if let Some(group) = &group {
                    editor.link_last_edit(group.clone());
                }
            });
        }
        if let Some(root) = root {
            self.sync_folio(root, window, cx);
            self.search_files(window, cx);
        }
    }

    pub(super) fn member_history(
        &mut self,
        origin: EntityId,
        token: &Rc<dyn Any>,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = token.downcast_ref::<LinkedEdit>() else {
            return;
        };
        let Some(root) = self
            .tabs
            .get(origin)
            .and_then(|tab| tab.read(cx).folio_path())
        else {
            self.linked_history_unavailable(cx);
            return;
        };
        let open = group
            .open
            .iter()
            .map(|id| {
                let tab = self.tabs.get(*id)?.read(cx);
                if tab.folio_path().as_ref() != Some(&root) {
                    return None;
                }
                let editor = tab.editor.clone();
                Rc::ptr_eq(&editor.read(cx).linked_history(redo)?, token).then_some(editor)
            })
            .collect::<Option<Vec<_>>>();
        let Some(open) = open else {
            self.linked_history_unavailable(cx);
            return;
        };
        if !group.closed.is_empty() {
            let result = (|| {
                let mut folio = Folio::open(&root)?;
                for tab in self.tabs.entries() {
                    let view = tab.read(cx);
                    if view.folio_path().as_ref() == Some(&root)
                        && (view.dirty || view.conflict.is_some())
                        && let Some(file) = view.document_file()
                        && folio.documents().iter().any(|entry| {
                            entry.file() == file
                                && group.closed.iter().any(|edit| edit.id == entry.id())
                        })
                    {
                        return Ok(false);
                    }
                }
                ClosedMemberEdit::write(&mut folio, &group.closed, redo, &author_here(cx))?;
                Ok(true)
            })();
            match result {
                Ok(true) => {}
                Ok(false) => {
                    self.linked_history_unavailable(cx);
                    return;
                }
                Err(error) => {
                    self.file_error(&root, error, cx);
                    return;
                }
            }
        }
        for editor in open {
            editor.update(cx, |editor, cx| editor.apply_history(redo, window, cx));
        }
        if !group.closed.is_empty() {
            self.sync_folio(&root, window, cx);
            self.search_files(window, cx);
        }
        self.status = None;
        cx.notify();
    }

    fn linked_history_unavailable(&mut self, cx: &mut Context<Self>) {
        self.status = Some(tr("linked-history-unavailable"));
        cx.notify();
    }
}
