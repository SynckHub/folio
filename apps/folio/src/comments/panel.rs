use std::{collections::BTreeMap, rc::Rc};

use shell::comments::{self, CommentsPanel, Composer, Group, Kind, Target, Thread, ThreadAction};

use super::*;
use crate::palette::Palette;

impl DocumentView {
    pub(crate) fn comment_filter(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        comments::filter_button(self.comments.filter, palette, cx, move |filter, cx| {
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
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.comments_enabled() {
            return comments::empty(
                tr(if self.comments.unreadable {
                    key("comments-unreadable")
                } else {
                    key("comments-folio-only")
                }),
                palette,
            );
        }
        let reveal_active = std::mem::take(&mut self.comments.reveal_active);
        let select = cx.weak_entity();
        let change = select.clone();
        let composer = self.comments.composer.clone().and_then(|input| {
            let target = if let Some(pending) = &self.comments.pending {
                let range = self.editor.read(cx).comment_range(&pending.id);
                Target::New(match range.filter(|_| self.is_slides()) {
                    Some(range) => self.remarked_words(range.start, cx),
                    None => pending.anchor.quote.clone().into(),
                })
            } else {
                let id = self.comments.selected()?;
                if self.comments.editing {
                    Target::Edit(id)
                } else {
                    Target::Reply(id)
                }
            };
            let post = cx.weak_entity();
            let cancel = post.clone();
            Some(Composer {
                on_click_away: None,
                target,
                input,
                on_post: Rc::new(move |text, _, cx| {
                    let _ = post.update(cx, |view, cx| {
                        if let Err(error) = view.submit_comment(text, cx) {
                            view.notice = Some(comment_error(error));
                            cx.notify();
                        }
                    });
                }),
                on_cancel: Rc::new(move |_, cx| {
                    let _ = cancel.update(cx, |view, cx| view.cancel_comment(cx));
                }),
            })
        });
        CommentsPanel {
            width,
            active: self.comments.active.as_deref(),
            expanded: self.comments.expanded.as_deref(),
            groups: self.comment_groups(cx),
            composer,
            on_page_editor: None,
            scroll: &self.comments.scroll,
            reveal_active,
            filter: self.comments.filter,
            author: &self.name_here(cx),
            on_select: Rc::new(move |id, focus_editor, window, cx| {
                let _ = select.update(cx, |view, cx| {
                    if view
                        .comments
                        .threads
                        .iter()
                        .any(|thread| thread.id == id && thread.resolved)
                    {
                        view.comments.expanded =
                            (view.comments.expanded.as_deref() != Some(id)).then(|| id.to_owned());
                        cx.notify();
                    }
                    view.select_comment(id.to_owned(), focus_editor, window, cx);
                });
            }),
            on_change: Rc::new(move |id, action, window, cx| {
                let _ = change.update(cx, |view, cx| match action {
                    ThreadAction::Reply | ThreadAction::Edit => {
                        view.compose_in_thread(id, action == ThreadAction::Edit, window, cx)
                    }
                    ThreadAction::Resolve => view.change_comment(id, Change::Resolve, cx),
                    ThreadAction::Delete => view.change_comment(id, Change::Delete, cx),
                    ThreadAction::Share => view.change_comment(id, Change::Share, cx),
                });
            }),
        }
        .render(palette, cx)
    }

    pub(super) fn comment_groups(&self, cx: &App) -> Vec<Group<'_>> {
        let source = &self.syntax.document;
        let values = self.field_values(cx);
        let headings: BTreeMap<_, _> = source
            .headings()
            .map(|heading| (heading.node.span().start, heading.node))
            .collect();
        let mut groups = BTreeMap::new();
        for (thread, range) in self.comments.sorted(self.editor.read(cx)) {
            let Some((root, replies)) = thread.comments.split_first() else {
                continue;
            };
            let slide = range.as_ref().and_then(|range| self.slide_of(range.start));
            let (section, heading) = match &range {
                Some(_) if slide.is_some() => (slide, None),
                Some(range) => {
                    let heading = headings.range(..=range.start).next_back();
                    (
                        heading.map(|(&start, _)| start),
                        heading.map(|(_, node)| *node),
                    )
                }
                None => (Some(usize::MAX), None),
            };
            let group = groups.entry(section).or_insert_with(|| Group {
                id: section.map_or_else(|| ElementId::from("document"), ElementId::from),
                label: match heading {
                    _ if slide.is_some() => self.slide_name(slide.unwrap_or_default(), cx),
                    Some(heading) => heading.title_text(&values, None).into(),
                    None if range.is_none() => tr("comment-detached"),
                    None => tr("comments-document-section"),
                },
                threads: Vec::new(),
            });
            let mut actions = vec![
                ThreadAction::Resolve,
                ThreadAction::Delete,
                ThreadAction::Share,
            ];
            // Only who edits the folio changes what others said.
            if !self.may_change_all() {
                let is_own = self.is_mine(thread);
                actions.retain(|action| match action {
                    ThreadAction::Share => false,
                    ThreadAction::Delete => is_own,
                    _ => true,
                });
                if !thread.resolved {
                    actions.insert(0, ThreadAction::Reply);
                    if is_own {
                        actions.insert(1, ThreadAction::Edit);
                    }
                }
            } else if !thread.resolved {
                actions.splice(0..0, [ThreadAction::Reply, ThreadAction::Edit]);
            }
            group.threads.push(Thread {
                id: thread.id.clone(),
                kind: Kind::Note,
                root: comments::Comment {
                    author: &root.author,
                    text: &root.text,
                },
                created: comments::CommentTime::rfc3339(&root.created),
                replies: replies
                    .iter()
                    .map(|reply| comments::Comment {
                        author: &reply.author,
                        text: &reply.text,
                    })
                    .collect(),
                quote: range.is_none().then(|| thread.anchor.quote.clone().into()),
                attached: range.is_some(),
                resolved: thread.resolved,
                shared: Some(thread.shared),
                share_label: (!thread.shared).then(|| tr("comment-share-in-word")),
                actions,
            });
        }
        groups.into_values().collect()
    }
}
