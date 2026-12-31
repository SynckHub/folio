//! What the arrow in a tab lists: the rows that the Explorer has for the folio of the tab.
use std::rc::Rc;

use shell::title_bar::{CloseContents, OpenContents};

use super::*;

struct TabContents {
    workspace: Entity<Workspace>,
    root: PathBuf,
    contents: Contents,
    stamp: Option<Stamp>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The row that the keyboard is on.
    row: Option<RowKey>,
    close: CloseContents,
    _changes: Subscription,
}

impl Workspace {
    /// The list of everything that the folio of a tab has, where one also adds to it.
    pub(crate) fn tab_contents(
        &self,
        tab: TabId,
        cx: &Context<Self>,
    ) -> Option<shell::title_bar::Contents> {
        let root = self.root_of(tab.part(), cx)?;
        let workspace = cx.weak_entity();
        Some(Rc::new(move |close, _, cx| {
            let workspace = workspace.upgrade()?;
            // The Explorer knows it only while it is open.
            let contents = Contents::load(&root).ok()?;
            let list = cx.new(|cx| TabContents {
                stamp: Stamp::read(&root).ok(),
                _changes: cx.observe(&workspace, |list: &mut TabContents, _, cx| {
                    list.refresh();
                    cx.notify();
                }),
                workspace,
                root: root.clone(),
                contents,
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                row: None,
                close,
            });
            Some(OpenContents {
                focus: list.read(cx).focus.clone(),
                list: list.into(),
            })
        }))
    }
}

impl TabContents {
    /// Reads the folio again if something came or went.
    fn refresh(&mut self) {
        let stamp = Stamp::read(&self.root).ok();
        if stamp != self.stamp
            && let Ok(contents) = Contents::load(&self.root)
        {
            self.contents = contents;
            self.stamp = stamp;
        }
    }

    /// The folio itself, with the button for what it gets.
    fn render_folio(&self, p: Palette, cx: &App) -> impl IntoElement + use<> {
        let workspace = self.workspace.read(cx);
        let (key, name) = match workspace.staging_for(&self.root, cx) {
            Some(stage) => (RowKey::Untitled(self.root.clone()), stage.name()),
            None => (RowKey::File(self.root.clone()), path_stem(&self.root)),
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(metrics::row(cx))
            .pl(shell::explorer::indent(0))
            .pr(metrics::S4)
            .gap(metrics::ICON_GAP)
            .text_size(metrics::text(cx))
            .child(shell::explorer::tree_icon(COLOR_FOLIO, p.muted))
            .child(div().flex_1().min_w(Pixels::ZERO).truncate().child(name))
            .child(add_button(&key, &self.workspace.downgrade(), p, cx))
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        let workspace = self.workspace.read(cx);
        let front = workspace.location_in_front(cx);
        let file = front.as_ref().and_then(Location::document_file);
        let front = front.as_ref().and_then(Location::package_path);
        let mut rows = Vec::new();
        workspace.explorer.append_contents(
            &mut rows,
            &self.contents,
            &self.root,
            1,
            front.zip(file.as_deref()),
            &workspace.parts_now(cx),
        );
        workspace.rows_shown(rows, cx)
    }

    /// Opens a row, or folds it. Like in the Explorer, it takes the place of a tab that was
    /// only looked at, unless it is to have a new one.
    fn choose(&mut self, key: &RowKey, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows(cx).into_iter().find(|row| row.key == *key) else {
            return;
        };
        if row.expanded.is_some() {
            self.workspace.update(cx, |workspace, cx| {
                workspace.toggle_explorer_row(&row, cx);
                cx.notify();
            });
            return;
        }
        self.workspace.update(cx, |workspace, cx| {
            if new_tab {
                workspace.tabs.keep();
                workspace.open_explorer_row(&row, window, cx);
            } else {
                workspace.activate_explorer_row(&row, window, cx);
            }
            workspace.focus_document(window, cx);
            cx.notify();
        });
        (self.close)(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let new_tab = key == "enter" && modifiers == Modifiers::secondary_key(cx);
        if modifiers != Modifiers::none() && !new_tab {
            return;
        }
        if key == "escape" {
            (self.close)(window, cx);
        } else if is_row_key(key) {
            let rows = self.rows(cx);
            let at = rows
                .iter()
                .position(|row| Some(&row.key) == self.row.as_ref())
                .or_else(|| rows.iter().position(|row| row.active));
            if let Some(row) = row_from(&rows, at.or(Some(0)), key) {
                self.row = Some(row.key.clone());
                let at = rows.iter().position(|other| other.key == row.key);
                // After the row of the folio.
                self.scroll.scroll_to_item(at.map_or(0, |at| at + 1));
                cx.notify();
            } else if let Some(row) = at.map(|at| &rows[at])
                && (key == "enter" || row.folds_with(key))
            {
                self.row = Some(row.key.clone());
                self.choose(&row.key, new_tab, window, cx);
            }
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    fn render_row(
        &self,
        row: Row,
        (position, siblings): (usize, usize),
        in_support: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = row.key;
        let is_section = matches!(key, RowKey::Support(_));
        let is_here = self.row.as_ref() == Some(&key);
        // What is in Support stands in line with the rest.
        let inset = shell::explorer::indent(row.depth - usize::from(in_support));
        let ink = match &key {
            _ if row.active => p.accent_ink,
            RowKey::Properties(_) => CommandFamily::Blue.color(p),
            _ => p.muted,
        };
        let row_icon = shell::explorer::tree_icon(row.glyph, ink);
        // Its chevron is after its name.
        let (before, after) = match is_section {
            true => (None, Some(row_icon)),
            false => (Some(row_icon), None),
        };
        let group: SharedString = format!("{:?}", key.element_id()).into();
        let opens = row.expanded.is_none().then(|| {
            let key = key.clone();
            let label = tr("open-in-new-tab");
            div()
                .flex_shrink_0()
                .when(!is_here, |place| {
                    place
                        .invisible()
                        .group_hover(group.clone(), |place| place.visible())
                })
                .child(
                    row_button((key.element_id(), "new-tab"), p, cx)
                        .tab_stop(false)
                        .size(metrics::control_mini())
                        .p(Pixels::ZERO)
                        .tooltip(label.clone())
                        .accessibility_label(label)
                        .child(icon(regular::OPEN, metrics::SMALL_ICON, p.muted))
                        .on_click(cx.listener(move |list, _, window, cx| {
                            cx.stop_propagation();
                            list.choose(&key, true, window, cx);
                        })),
                )
        });
        shell::explorer::TreeRow {
            id: key.element_id(),
            label: row.label.clone(),
            inset,
            depth: row.depth,
            position,
            siblings,
            expanded: row.expanded,
            active: row.active,
            selected: is_here,
            focused: is_here,
            show_focus: true,
        }
        .render(p, cx)
        .group(group)
        .when(is_section, |row| {
            let line = div().absolute().top(Pixels::ZERO).h(metrics::SEPARATOR);
            let line = line.left(inset).right(metrics::S8).bg(p.border);
            row.child(line).text_color(p.muted)
        })
        .children(before)
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .min_w(Pixels::ZERO)
                .child(
                    div()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .child(row.label.clone()),
                )
                .children(after),
        )
        .children(opens)
        .on_click(cx.listener(move |list, _, window, cx| {
            cx.stop_propagation();
            list.choose(&key, false, window, cx);
        }))
    }
}

impl Render for TabContents {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let rows = self.rows(cx);
        let positions = shell::explorer::sibling_positions(rows.iter().map(|row| row.depth));
        let support = rows
            .iter()
            .position(|row| matches!(row.key, RowKey::Support(_)))
            .unwrap_or(rows.len());
        let rows = rows.into_iter().zip(positions).enumerate();
        let list =
            shell::explorer::explorer_list()
                .p(metrics::S4)
                .child(self.render_folio(p, cx))
                .children(rows.map(|(at, (row, position))| {
                    self.render_row(row, position, at > support, p, cx)
                }));
        div()
            .id("contents")
            .flex()
            .flex_col()
            .min_h(Pixels::ZERO)
            .role(Role::Tree)
            .aria_label(tr("tab-contents"))
            .track_focus(&self.focus)
            .key_context("TabContents")
            .on_key_down(cx.listener(Self::key))
            // Once the press was dealt with, so that the arrow can see that it was open. The menu
            // of what to add is a part of it.
            .on_mouse_down_out(cx.listener(|list, _, window, cx| {
                if list.workspace.read(cx).explorer.adding.is_none() {
                    let close = list.close.clone();
                    window.defer(cx, move |window, cx| close(window, cx));
                }
            }))
            .child(PanelList::new("tab-contents-scroll", list).tracked(&self.scroll))
    }
}
