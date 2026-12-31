use std::{ops::Range, sync::Arc, time::Duration};

use fluent_bundle::FluentArgs;
use folio_editor::Selection;
use folio_format::{Kind, Node, VisibleText, commands::NumberingIssueKind, parse};
use gpui_kit::{prelude::*, *};
use shell::find::{Found, Wanted};

use crate::{
    documents::{DocumentView, Mode},
    l10n::{tr, tr_args},
    metrics,
    palette::Palette,
    workspace::Workspace,
};

/// What someone looks for in a document, and where it is.
pub(crate) struct Find {
    pub wanted: Wanted,
    pub matches: Arc<[Range<usize>]>,
    pub selected: usize,
    task: Option<Task<()>>,
}

impl DocumentView {
    /// Shows where something is in the document, or nothing. `reveal` goes to
    /// the first place from where one is.
    pub fn look_for(
        &mut self,
        wanted: Option<Wanted>,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.as_ref().map(|find| &find.wanted) == wanted.as_ref() {
            return;
        }
        self.find = wanted.map(|wanted| Find {
            wanted,
            matches: Arc::default(),
            selected: 0,
            task: None,
        });
        if self.find.is_some() {
            self.search(reveal, window, cx);
        } else {
            self.editor
                .update(cx, |editor, cx| editor.set_highlights(Arc::default(), cx));
            cx.notify();
        }
    }

    pub fn found(&self) -> Found {
        self.find
            .as_ref()
            .map_or_else(Found::default, |find| Found {
                current: match find.matches.is_empty() {
                    true => 0,
                    false => find.selected + 1,
                },
                total: find.matches.len(),
                searching: find.task.is_some(),
            })
    }

    pub fn search(&mut self, reveal: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        find.task = None;
        find.matches = Arc::default();
        find.selected = 0;
        self.editor
            .update(cx, |editor, cx| editor.set_highlights(Arc::default(), cx));
        let wanted = find.wanted.clone();
        let as_read = self.reads();
        let Some(find) = &mut self.find else { return };
        let snapshot = self.editor.read(cx).snapshot().clone();
        find.task = Some(cx.spawn_in(window, async move |entity, cx| {
            let executor = cx.background_executor().clone();
            if !reveal {
                executor.timer(Duration::from_millis(45)).await;
            }
            let matches = executor
                .spawn(async move { places(&wanted, &snapshot.text(), as_read) })
                .await;
            let _ = cx.update(|window, cx| {
                entity.update(cx, |view, cx| {
                    view.set_find_matches(matches, cx);
                    if reveal {
                        view.select_match(window, cx);
                    }
                    cx.notify();
                })
            });
        }));
        cx.notify();
    }

    /// Whether one sees words here, and not how they are written.
    fn reads(&self) -> bool {
        self.mode != Mode::PlainText && !self.shows_markup()
    }

    fn set_find_matches(&mut self, matches: Vec<Range<usize>>, cx: &mut Context<Self>) {
        let matches: Arc<[_]> = matches.into();
        let Some(find) = &mut self.find else { return };
        find.task = None;
        let start = self.editor.read(cx).selections()[0].range().start;
        find.selected = matches.partition_point(|range| range.start < start);
        if find.selected == matches.len() {
            find.selected = 0;
        }
        find.matches = matches.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_highlights(matches, cx));
    }

    fn finish_find_search(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else { return };
        if find.task.is_some() {
            let text = self.editor.read(cx).snapshot().text();
            let matches = places(&find.wanted, &text, self.reads());
            self.set_find_matches(matches, cx);
            cx.notify();
        }
    }

    pub fn next_match(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_find_search(cx);
        let Some(find) = &mut self.find else { return };
        let count = find.matches.len();
        if count != 0 {
            let selection = self.editor.read(cx).selections()[0].range();
            let edge = if forward {
                selection.end
            } else {
                selection.start
            };
            let at = find.matches.partition_point(|range| range.start < edge);
            find.selected = (at + if forward { 0 } else { count - 1 }) % count;
            self.select_match(window, cx);
        }
    }

    fn select_match(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find
            && let Some(range) = find.matches.get(find.selected)
        {
            self.editor.update(cx, |editor, cx| {
                editor.jump_to(
                    Selection {
                        anchor: range.start,
                        head: range.end,
                    },
                    window,
                    cx,
                );
            });
            cx.notify();
        }
    }

    pub fn replace_matches(
        &mut self,
        all: bool,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_find_search(cx);
        let Some(find) = &self.find else { return };
        let ranges = match all {
            true => &find.matches[..],
            false => find
                .matches
                .get(find.selected..=find.selected)
                .unwrap_or_default(),
        };
        let text = self.editor.read(cx).snapshot().text();
        let matcher = find.wanted.matcher();
        let is_as_written = |range: &Range<usize>| {
            let words = &text[range.clone()];
            let found = matcher.as_ref().and_then(|matcher| matcher.find(words));
            found.is_some_and(|found| found.range() == (0..words.len()))
        };
        let has_marks = !ranges.iter().all(is_as_written);
        self.editor.update(cx, |editor, cx| {
            if has_marks {
                editor.replace_through_marks(ranges, replacement, window, cx);
            } else if all {
                editor.replace_source_ranges(ranges, replacement, window, cx);
            } else if let [range] = ranges {
                editor.replace_match(range.clone(), replacement, window, cx);
            }
        });
    }
}

/// Where something is written in a text. For who reads it, also where marks such as those of bold
/// stand between the words, and nowhere in the groups, whose pills have no text to select.
fn places(wanted: &Wanted, text: &str, as_read: bool) -> Vec<Range<usize>> {
    let mut places = wanted.matches(text);
    if !as_read {
        return places;
    }
    let document = parse(text);
    let nodes = document.blocks().flat_map(Node::descendants);
    let groups = nodes.filter(|node| node.kind() == Kind::Attributes);
    let mut groups = groups.map(Node::span).peekable();
    places.retain(|range| {
        while groups.next_if(|span| span.end <= range.start).is_some() {}
        groups.peek().is_none_or(|span| span.start >= range.end)
    });
    let visible = VisibleText::of(&document);
    let read = wanted.matches(visible.text());
    places.extend(read.into_iter().map(|words| visible.source(words)));
    places.sort_by_key(|range| (range.start, range.end));
    let mut end = 0;
    places.retain(|range| {
        let is_free = range.start >= end;
        if is_free {
            end = range.end;
        }
        is_free
    });
    places
}

/// An unknown label needs its name, so the caller words that one.
pub(crate) fn numbering_message(kind: NumberingIssueKind) -> SharedString {
    use NumberingIssueKind::*;
    tr(match kind {
        UnsupportedNumber => "numbering-unsupported",
        SkippedNumber => "numbering-skipped",
        DuplicateNumber => "numbering-duplicate",
        OutOfSequence => "numbering-out-of-sequence",
        WrongPattern => "numbering-wrong-pattern",
        WrongPrefix => "numbering-wrong-prefix",
        StaleReference => "numbering-stale-reference",
        UnknownLabel => "reference-missing",
        UnsafeConversion => "numbering-unsafe-conversion",
    })
}

pub(crate) fn numbering_results(
    tab: &Entity<DocumentView>,
    scroll: &ScrollHandle,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let view = tab.read(cx);
    let snapshot = view.editor.read(cx).snapshot();
    let lines = &view.syntax.lines;
    let folio_issues = view
        .editor
        .read(cx)
        .folio_numbering_issues(&view.syntax.document);
    let issues = folio_issues.as_deref().unwrap_or_else(|| {
        view.syntax
            .numbering_issues(&view.field_values(cx).numbering_style())
    });
    div()
        .id("numbering-results")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(Pixels::ZERO)
        .px(metrics::S8)
        .child(
            div()
                .px(metrics::S4)
                .py(metrics::S8)
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr("check-numbering")),
        )
        .when(issues.is_empty(), |list| {
            list.child(
                div()
                    .id("numbering-no-results")
                    .test_support()
                    .px(metrics::S4)
                    .py(metrics::S8)
                    .text_color(p.muted)
                    .child(tr("numbering-no-results")),
            )
        })
        .children(issues.iter().enumerate().map(|(index, issue)| {
            let message = match issue.kind {
                NumberingIssueKind::UnknownLabel => {
                    let target: String = snapshot.text_for_range(issue.range.clone()).collect();
                    crate::diagnostics::missing_reference(target.trim_start_matches('#'))
                }
                kind => numbering_message(kind),
            };
            let mut args = FluentArgs::new();
            let row = snapshot.offset_to_point(issue.range.start).row;
            let line = match lines.place(row as usize) {
                Some(line) => {
                    args.set("line", line);
                    tr_args("numbering-result-line", &args)
                }
                None => tr("numbering-result-header"),
            };
            let tab = tab.clone();
            let row = div()
                .id(("numbering-issue", index))
                .role(Role::Button)
                .w_full()
                .cursor_pointer()
                .rounded(metrics::RADIUS)
                .border(metrics::SEPARATOR)
                .border_color(transparent_black())
                .focus_visible(|style| style.border_color(p.accent_ink))
                .px(metrics::S8)
                .py(metrics::S4)
                .hover(move |row| row.bg(p.hover))
                .child(
                    div()
                        .text_size(metrics::text_caption(cx))
                        .text_color(p.muted)
                        .child(line),
                )
                .child(div().child(message))
                .on_click(move |_, window, cx| {
                    let view = tab.read(cx);
                    let folio_issues = view
                        .editor
                        .read(cx)
                        .folio_numbering_issues(&view.syntax.document);
                    let issues = folio_issues.as_deref().unwrap_or_else(|| {
                        view.syntax
                            .numbering_issues(&view.field_values(cx).numbering_style())
                    });
                    let Some(issue) = issues.get(index) else {
                        return;
                    };
                    let selection = Selection {
                        anchor: issue.range.start,
                        head: issue.range.end,
                    };
                    let editor = view.editor.clone();
                    editor.update(cx, |editor, cx| {
                        editor.set_selections(vec![selection], window, cx);
                        editor.focus_handle(cx).focus(window, cx);
                    });
                });
            crate::scrollbar::FocusRow::new(("numbering-focus", index), row, scroll).tab_stop()
        }))
        .map(|list| crate::scrollbar::PanelList::new("numbering-scroll", list).tracked(scroll))
}
