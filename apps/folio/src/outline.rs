use std::{cell::RefCell, collections::BTreeMap, ops::Range};

use folio_editor::{Selection, StructureChange};
use folio_format::{
    ClauseCounter, Document, Fields, Kind, Lists, Number,
    commands::{Movement, Selection as SourceSelection, Target},
    written_numbers,
};
use gpui_kit::{base::TestTextExt, prelude::*, *};

use crate::{
    documents::{DocumentView, Mode},
    l10n::tr,
    metrics,
    palette::Palette,
    workspace::{Panel, Workspace},
};

struct OutlineDrag {
    tab: EntityId,
    revision: u64,
    start: usize,
    label: SharedString,
    preview: RefCell<Option<(Target, StructureChange)>>,
}

impl OutlineDrag {
    fn plan(&self, view: &DocumentView, target: Target, cx: &App) -> StructureChange {
        let editor = view.editor.read(cx);
        let before = editor.clause_counter();
        editor.plan_structure_change(&view.syntax.document, |doc, offset| {
            let start = offset(self.start);
            let target = match target {
                Target::Before(at) => Target::Before(offset(at)),
                Target::After(at) => Target::After(offset(at)),
                Target::LastChild(at) => Target::LastChild(offset(at)),
            };
            Movement {
                doc,
                before: &before,
            }
            .move_block_to(
                &[SourceSelection {
                    anchor: start,
                    head: start,
                }],
                target,
            )
        })
    }

    fn valid(&self, tab: &Entity<DocumentView>, cx: &App) -> bool {
        self.tab == tab.entity_id()
            && self.revision == tab.read(cx).syntax.revision
            && tab.read(cx).mode != Mode::Output
    }
}

struct DragLabel(SharedString, Palette);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(metrics::DRAG_LABEL_MAX_WIDTH)
            .truncate()
            .rounded(metrics::RADIUS)
            .px(metrics::S8)
            .py(metrics::S4)
            .bg(self.1.accent)
            .text_color(white())
            .text_size(metrics::text(cx))
            .child(self.0.clone())
    }
}

fn drop_zones(start: usize, accepts_children: bool, height: f32) -> Vec<(Range<f32>, Target)> {
    if accepts_children {
        let quarter = height / 4.;
        vec![
            (0. ..quarter, Target::Before(start)),
            (quarter..3. * quarter, Target::LastChild(start)),
            (3. * quarter..height, Target::After(start)),
        ]
    } else {
        let half = height / 2.;
        vec![
            (0. ..half, Target::Before(start)),
            (half..height, Target::After(start)),
        ]
    }
}

fn drop_zone(
    tab: &Entity<DocumentView>,
    range: Range<f32>,
    target: Target,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let preview_tab = tab.clone();
    div()
        .absolute()
        .top(px(range.start))
        .left(Pixels::ZERO)
        .right(Pixels::ZERO)
        .h(px(range.end - range.start))
        .drag_over(move |style, drag: &OutlineDrag, _, cx| {
            if !drag.valid(&preview_tab, cx) {
                return style;
            }
            let mut preview = drag.preview.borrow_mut();
            if preview.as_ref().is_none_or(|(last, _)| *last != target) {
                *preview = Some((target, drag.plan(preview_tab.read(cx), target, cx)));
            }
            if preview.as_ref().is_none_or(|(_, change)| change.is_empty()) {
                return style;
            }
            let style = style.border_color(p.accent_ink);
            match target {
                Target::Before(_) => style.border_t(metrics::S2),
                Target::After(_) => style.border_b(metrics::S2),
                Target::LastChild(_) => style.bg(p.selection).border_b(metrics::S2),
            }
        })
        .on_drop(
            cx.listener(move |workspace, drag: &OutlineDrag, window, cx| {
                if !workspace.panel_visible(Panel::Outline, cx) {
                    return;
                }
                if let Some(tab) = workspace.tabs.active()
                    && drag.valid(tab, cx)
                {
                    let change = drag
                        .preview
                        .borrow_mut()
                        .take()
                        .filter(|(last, _)| *last == target)
                        .map_or_else(|| drag.plan(tab.read(cx), target, cx), |(_, change)| change);
                    workspace.apply_numbering_change(tab.clone(), change, window, cx);
                }
            }),
        )
}

/// The document's headings and clauses by source start: their level, their
/// displayed text with any automatic number, and whether they take children.
pub(crate) fn entries(view: &DocumentView, cx: &App) -> BTreeMap<usize, (usize, String, bool)> {
    let document = &view.syntax.document;
    entries_with_numbering(
        document,
        &view.field_values(cx),
        view.editor.read(cx).records(),
        &mut view.editor.read(cx).clause_counter(),
    )
}

pub(crate) fn entries_with_numbering(
    document: &Document,
    values: &Fields,
    lists: &Lists,
    counter: &mut ClauseCounter,
) -> BTreeMap<usize, (usize, String, bool)> {
    let mut entries = BTreeMap::new();
    for heading in document.headings() {
        entries.insert(
            heading.node.span().start,
            (
                usize::from(heading.level),
                heading.node.title_text(values, None),
                false,
            ),
        );
    }
    let numbers = written_numbers(document, lists, counter);
    for clause in document.clauses() {
        let number = numbers.get(&clause.node.span().start).map(String::as_str);
        let level = match clause.node.kind() {
            Kind::Heading(level) => usize::from(level),
            _ => clause.level,
        };
        let number = number.filter(|_| matches!(clause.number, Number::Automatic));
        entries.insert(
            clause.node.span().start,
            (
                level,
                clause.node.title_text(values, number),
                !matches!(clause.node.kind(), Kind::Heading(_)),
            ),
        );
    }
    entries
}

impl Workspace {
    pub(crate) fn focus_outline(&self, window: &mut Window, cx: &mut App) {
        if let Some(tab) = self.tabs.active().filter(|tab| tab.read(cx).is_slides()) {
            let slide = tab.read(cx).slide_at_caret(cx);
            self.outline_scroll.scroll_to_item(slide);
        } else if let Some(tab) = self.tabs.active() {
            let view = tab.read(cx);
            let caret = view.editor.read(cx).selections()[0].head;
            let index = entries(view, cx).range(..=caret).count().saturating_sub(1);
            self.outline_scroll.scroll_to_item(index);
        }
        self.outline_focus.focus(window, cx);
    }

    fn outline_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.tabs.active() else {
            return false;
        };
        let view = tab.read(cx);
        if view.is_slides() {
            let count = view.slide_titles(cx).len();
            let current = view.slide_at_caret(cx);
            let slide = match key {
                _ if count == 0 => return false,
                "up" => current.saturating_sub(1),
                "down" => (current + 1).min(count - 1),
                "home" => 0,
                "end" => count - 1,
                "enter" => current,
                _ => return false,
            };
            self.show_slide(&tab.clone(), slide, window, cx);
            self.outline_scroll.scroll_to_item(slide);
            if key == "enter" {
                self.focus_document(window, cx);
            } else {
                self.outline_focus.focus(window, cx);
            }
            return true;
        }
        let map = entries(view, cx);
        if map.is_empty() {
            return false;
        }
        let caret = view.editor.read(cx).selections()[0].head;
        let current = map.range(..=caret).count().checked_sub(1);
        let last = map.len() - 1;
        let index = match key {
            "up" => current.map_or(0, |index| index.saturating_sub(1)),
            "down" => current.map_or(0, |index| (index + 1).min(last)),
            "home" => 0,
            "end" => last,
            "enter" => current.unwrap_or(0),
            _ => return false,
        };
        let (&start, _) = map.iter().nth(index).unwrap();
        let mode = view.text_mode;
        self.jump_to_tab(tab.entity_id(), mode, Selection::caret(start), window, cx);
        self.outline_scroll.scroll_to_item(index);
        if key == "enter" {
            self.focus_document(window, cx);
        } else {
            self.outline_focus.focus(window, cx);
        }
        cx.notify();
        true
    }
}

/// A slide on its way to another place in the outline.
struct SlideRow {
    tab: EntityId,
    index: usize,
    label: SharedString,
}

impl Workspace {
    pub(crate) fn show_slide(
        &mut self,
        tab: &Entity<DocumentView>,
        slide: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab.read(cx).shows_slides() {
            tab.update(cx, |view, cx| view.go_to_slide(slide, window, cx));
        } else {
            let view = tab.read(cx);
            let (mode, start) = (view.text_mode, view.slide_start(slide));
            self.jump_to_tab(tab.entity_id(), mode, Selection::caret(start), window, cx);
        }
        cx.notify();
    }
}

/// The titles of the slides, which tell the story of a presentation.
pub(crate) fn slides(
    tab: &Entity<DocumentView>,
    workspace: &Workspace,
    p: Palette,
    window: &Window,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let focus = &workspace.outline_focus;
    let view = tab.read(cx);
    let titles = view.slide_titles(cx);
    let current = view.slide_at_caret(cx);
    let focused = crate::chrome::shows_focus(focus, window);
    let rows = titles.into_iter().enumerate().map(|(index, title)| {
        let label = title.label;
        let is_current = index == current;
        let id = tab.entity_id();
        let drag = SlideRow {
            tab: id,
            index,
            label: label.clone(),
        };
        let zones = [false, true].map(|after| {
            let moved = tab.clone();
            div()
                .id((if after { "title-after" } else { "title-before" }, index))
                .absolute()
                .left(Pixels::ZERO)
                .right(Pixels::ZERO)
                .h_1_2()
                .map(|zone| {
                    if after {
                        zone.bottom(Pixels::ZERO)
                    } else {
                        zone.top(Pixels::ZERO)
                    }
                })
                .drag_over(move |style, drag: &SlideRow, _, _| {
                    if drag.tab != id
                        || crate::slides::target(drag.index, index, after) == drag.index
                    {
                        return style;
                    }
                    let style = style.border_color(p.accent_ink);
                    match after {
                        true => style.border_b(metrics::S2),
                        false => style.border_t(metrics::S2),
                    }
                })
                .on_drop(cx.listener(move |_, drag: &SlideRow, window, cx| {
                    let to = crate::slides::target(drag.index, index, after);
                    if drag.tab == id && to != drag.index {
                        moved.update(cx, |view, cx| {
                            let before = index + usize::from(after);
                            view.move_slides(&[drag.index], before, window, cx)
                        });
                    }
                }))
        });
        let shown = tab.clone();
        let taken = focus.clone();
        div()
            .id(("outline-slide", index))
            .role(Role::Button)
            .test_support()
            .aria_label(label.clone())
            .relative()
            .flex()
            .gap(metrics::S8)
            .w_full()
            .min_h(metrics::row(cx))
            .py(metrics::S4)
            .pl(if title.is_inside {
                metrics::INDENT
            } else {
                metrics::S4
            })
            .pr(metrics::S8)
            .rounded(metrics::RADIUS)
            .cursor_pointer()
            .hover(move |row| row.bg(p.hover))
            .border(metrics::SEPARATOR)
            .border_color(transparent_black())
            .when(is_current, |row| {
                row.bg(p.selection)
                    .when(focused, |row| row.border_color(p.accent_ink))
            })
            .text_size(metrics::text(cx))
            .child(
                div()
                    .flex_none()
                    .w(metrics::S16)
                    .text_right()
                    .text_color(p.muted)
                    .child((index + 1).to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .when(title.is_untitled, |label| label.text_color(p.muted))
                    // A title is a sentence, and the story needs all of it.
                    .child(label.clone().test_text(label)),
            )
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                taken.focus(window, cx)
            })
            .on_click(cx.listener(move |workspace, _, window, cx| {
                workspace.show_slide(&shown, index, window, cx);
            }))
            .on_drag(drag, move |drag, _, _, cx| {
                cx.new(|_| DragLabel(drag.label.clone(), p))
            })
            .children(zones)
    });
    let list = div()
        .id("document-outline")
        .track_focus(focus)
        .tab_stop(true)
        .key_context("Outline")
        .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::none()
                && workspace.outline_key(&event.keystroke.key, window, cx)
            {
                cx.stop_propagation();
                window.prevent_default();
            }
        }))
        .flex_1()
        .min_h(Pixels::ZERO)
        .px(metrics::S8)
        .children(rows);
    crate::scrollbar::PanelList::new("outline-scroll", list).tracked(&workspace.outline_scroll)
}

pub(crate) fn panel(
    tab: &Entity<DocumentView>,
    workspace: &Workspace,
    p: Palette,
    window: &Window,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let focus = &workspace.outline_focus;
    let view = tab.read(cx);
    let caret = view.editor.read(cx).selections()[0].head;
    let entries = entries(view, cx);
    let current = entries
        .range(..=caret)
        .next_back()
        .or_else(|| entries.first_key_value())
        .map(|(&start, _)| start);
    let focused = crate::chrome::shows_focus(focus, window);
    div()
        .id("document-outline")
        .track_focus(focus)
        .tab_stop(true)
        .key_context("Outline")
        .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::none()
                && workspace.outline_key(&event.keystroke.key, window, cx)
            {
                cx.stop_propagation();
                window.prevent_default();
            }
        }))
        .flex_1()
        .min_h(Pixels::ZERO)
        .px(metrics::S8)
        .when(entries.is_empty(), |panel| {
            panel
                .relative()
                .when(focused, |panel| {
                    panel.child(crate::chrome::focus_outline(p))
                })
                .child(
                    div()
                        .p(metrics::S8)
                        .text_color(p.muted)
                        .child(tr("no-outline")),
                )
        })
        .children(
            entries
                .into_iter()
                .map(|(start, (level, label, accepts_children))| {
                    let id = tab.entity_id();
                    let mode = view.text_mode;
                    let focus = focus.clone();
                    let label = SharedString::from(label);
                    let indent = metrics::ROW_INSET - metrics::S4
                        + metrics::INDENT * level.saturating_sub(1).min(8) as f32;
                    div()
                        .id(("outline-entry", start))
                        .role(Role::Button)
                        .test_support()
                        .aria_label(label.clone())
                        .relative()
                        .flex()
                        .items_center()
                        .w_full()
                        .h(metrics::row(cx))
                        .pl(indent)
                        .pr(metrics::S8)
                        .rounded(metrics::RADIUS)
                        .cursor_pointer()
                        .hover(move |row| row.bg(p.hover))
                        .border(metrics::SEPARATOR)
                        .border_color(transparent_black())
                        .when(current == Some(start), |row| {
                            row.bg(p.selection)
                                .when(focused, |row| row.border_color(p.accent_ink))
                        })
                        .text_size(metrics::text(cx))
                        .child(
                            div()
                                .min_w(Pixels::ZERO)
                                .truncate()
                                .child(label.clone().test_text(label.clone())),
                        )
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            focus.focus(window, cx)
                        })
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            workspace.jump_to_tab(id, mode, Selection::caret(start), window, cx);
                        }))
                        .when(view.mode != Mode::Output, |row| {
                            row.on_drag(
                                OutlineDrag {
                                    tab: tab.entity_id(),
                                    revision: view.syntax.revision,
                                    start,
                                    label,
                                    preview: RefCell::new(None),
                                },
                                move |drag, _, _, cx| cx.new(|_| DragLabel(drag.label.clone(), p)),
                            )
                            .children(
                                drop_zones(start, accepts_children, metrics::row(cx).into())
                                    .into_iter()
                                    .map(|(range, target)| drop_zone(tab, range, target, p, cx)),
                            )
                        })
                }),
        )
        .map(|list| {
            crate::scrollbar::PanelList::new("outline-scroll", list)
                .tracked(&workspace.outline_scroll)
        })
}

#[::core::prelude::v1::test]
fn drop_positions_resolve_to_the_target_row_and_zone() {
    let height = 28.;
    for (row, accepts_children, y, expected) in [
        (4, false, 0., Target::Before(4)),
        (4, false, height / 2., Target::After(4)),
        (27, true, 1., Target::Before(27)),
        (27, true, height / 2., Target::LastChild(27)),
        (27, true, height - 1., Target::After(27)),
    ] {
        let target = drop_zones(row, accepts_children, height)
            .into_iter()
            .find_map(|(range, target)| range.contains(&y).then_some(target));
        assert_eq!(target, Some(expected));
    }
}

#[::core::prelude::v1::test]
fn outline_lead_displays_filled_and_unfilled_fields() {
    let source = "1. The law of **{{governing_law}}** applies in {{venue}} and {{court}}.\n   1.1 Omitted child.\n";
    let document = folio_format::parse(source);
    let node = document
        .blocks()
        .find(|node| node.kind() == Kind::Clause)
        .unwrap();
    let values = Fields::from_json(br#"{"governing_law": "Spain", "venue": ""}"#).unwrap();
    assert_eq!(
        node.title_text(&values, None),
        "1. The law of Spain applies in [venue] and [court]."
    );
}
