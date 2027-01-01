//! Tables of a document and of a slide: a new one of a chosen size, and how its cells look.

use std::{cell::Cell, rc::Rc};

use fluent_bundle::FluentArgs;
use folio_editor::TableContext;
use folio_format::{
    CellLine, CellLook, LineStyle, TextColor,
    commands::{self, CellChange, Edges},
    parse,
};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};
use slide_format::{Kind, Thing};

use crate::{
    chrome::{CommandIcon, color_item},
    commands::Command,
    document_view::DocumentView,
    l10n::{key, tr, tr_args},
    metrics,
    palette::{CommandFamily, Palette},
    slides::{self, ThingMenu},
    ui_assets::regular,
};
use shell::ribbon_keys;

/// The rows of a table without text. The first one is its header.
fn empty_rows(rows: usize, columns: usize) -> Vec<String> {
    let row = |cell: &str| format!("{}|", cell.repeat(columns));
    std::iter::once(row("|= "))
        .chain((1..rows).map(|_| row("| ")))
        .collect()
}

impl DocumentView {
    /// Inserts a table without text and goes to its first cell.
    pub(crate) fn insert_new_table(
        &mut self,
        rows: usize,
        columns: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = empty_rows(rows, columns);
        if self.shows_slides() {
            let rows: Vec<_> = rows.iter().map(String::as_str).collect();
            self.add_thing(Thing::with_lines(Kind::Table, &rows), window, cx);
            return;
        }
        if !self.is_document() {
            return;
        }
        let selection = self.format_selections(cx)[0];
        let document = self.text_target().0;
        let mut change = commands::insert_table(document, selection, &rows.join("\n"));
        let Some(start) = change.edits.first().map(|(range, _)| range.start) else {
            self.notice = Some(tr("table-in-table"));
            cx.notify();
            return;
        };
        let mut source = document.source().to_owned();
        for (range, text) in change.edits.iter().rev() {
            source.replace_range(range.clone(), text);
        }
        let after = parse(&source);
        let table = folio_format::table::tables(&after).find(|table| table.span().end > start);
        if let Some(table) = table {
            let cell = folio_format::table::first_cell(table);
            let at = folio_format::table::cell_content(cell).start;
            change.selections = vec![commands::Selection {
                anchor: at,
                head: at,
            }];
        }
        self.apply_format_change(change, window, cx);
    }

    /// Changes how the chosen cells look.
    pub(crate) fn look_of_cells(
        &mut self,
        change: CellChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shows_slides() {
            self.look_of_thing_cells(change, window, cx);
            return;
        }
        if self.editor.read(cx).cell_look().is_none() {
            return self.look_of_lines(change, window, cx);
        }
        self.editor.update(cx, |editor, cx| {
            editor.change_cells(change, window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
    }

    /// Changes how the selected lines look, or the text box or line that the caret is at.
    fn look_of_lines(&mut self, change: CellChange, window: &mut Window, cx: &mut Context<Self>) {
        let words: Vec<commands::NewWord<'_>> = match change {
            CellChange::Fill(fill) => vec![("fill", fill.map(|fill| fill.to_string()))],
            CellChange::Lines(edges, line) => {
                let line = line.flatten().map(|line| CellLine::write(Some(line)));
                let side = match edges {
                    Edges::Top => Some("top"),
                    Edges::Bottom => Some("bottom"),
                    Edges::Left => Some("left"),
                    Edges::Right => Some("right"),
                    Edges::All | Edges::Outside | Edges::Inside => None,
                };
                match side {
                    Some(side) => vec![(side, line)],
                    None => {
                        let sides = ["top", "bottom", "left", "right"].map(|side| (side, None));
                        std::iter::once(("border", line)).chain(sides).collect()
                    }
                }
            }
            CellChange::Color(_) | CellChange::Look(_) => return,
        };
        let selections = self.format_selections(cx);
        let change = commands::set_words(self.text_target().0, &selections, &words);
        self.apply_format_change(change, window, cx);
    }

    /// The colour behind the first of the chosen cells, or behind the line of the caret.
    pub(crate) fn chosen_fill(&self, cx: &App) -> Option<Option<TextColor>> {
        if let Some(look) = self.chosen_look(cx) {
            return Some(look.fill.flatten());
        }
        let at = self.format_selections(cx).first()?.head;
        let document = self.text_target().0;
        let block = document.block_at(at)?;
        let mut nodes = std::iter::once(block).chain(block.descendants());
        let line = nodes.find(|node| node.span().contains(&at) && !node.line_look().is_empty());
        Some(line.and_then(|line| line.line_look().fill))
    }

    /// How the first of the chosen cells looks, if there are any.
    pub(crate) fn chosen_look(&self, cx: &App) -> Option<CellLook> {
        if self.shows_slides() {
            let cells = self.slides.as_ref()?.chosen_cells();
            return cells.first().map(|cell| cell.look);
        }
        self.editor.read(cx).cell_look()
    }
}

/// The most rows and columns that the menu offers.
const MOST: (usize, usize) = (8, 10);

/// A grid to point at the size of a new table.
pub(crate) fn size_menu(
    menu: PopupMenu,
    p: Palette,
    choose: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
) -> PopupMenu {
    let size = Rc::new(Cell::new((0, 0)));
    let chosen = size.clone();
    let choose = Rc::new(choose);
    let of_keys = choose.clone();
    let take: Rc<dyn Fn(usize, &mut Window, &mut App)> = Rc::new(move |at, window, cx| {
        of_keys(at / MOST.1 + 1, at % MOST.1 + 1, window, cx);
    });
    let grid = PopupMenuItem::element(move |_, cx| {
        if let Some(at) = ribbon_keys::grid(MOST.1, MOST.0 * MOST.1, take.clone(), cx) {
            size.set((at / MOST.1 + 1, at % MOST.1 + 1));
        }
        let (rows, columns) = size.get();
        let label = match (rows, columns) {
            (0, _) => tr("insert-table"),
            _ => {
                let mut args = FluentArgs::new();
                args.set("rows", rows);
                args.set("columns", columns);
                tr_args("table-size", &args)
            }
        };
        let cells = (1..=MOST.0).map(|row| {
            let cells = (1..=MOST.1).map(|column| {
                let is_in = row <= rows && column <= columns;
                let size = size.clone();
                div()
                    .id(("table-size", row * 100 + column))
                    .test_support()
                    .p(metrics::SEPARATOR)
                    .on_mouse_move(move |_, window, _| {
                        if size.replace((row, column)) != (row, column) {
                            window.refresh();
                        }
                    })
                    .child(
                        div()
                            .size(metrics::S16)
                            .border(metrics::SEPARATOR)
                            .border_color(if is_in { p.accent } else { p.border })
                            .bg(if is_in {
                                p.accent.opacity(0.4)
                            } else {
                                p.paper
                            }),
                    )
            });
            div().flex().children(cells.collect::<Vec<_>>())
        });
        shell::widgets::menu_grid(cx)
            .flex()
            .flex_col()
            .gap(metrics::S4)
            .child(
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(p.ink)
                    .child(label),
            )
            .child(div().children(cells.collect::<Vec<_>>()))
    });
    menu.item(
        grid.accessibility_label(tr("insert-table"))
            .on_click(move |_, window, cx| {
                // With the keyboard no size is pointed at.
                let (rows, columns) = match chosen.get() {
                    (0, _) => (3, 3),
                    size => size,
                };
                choose(rows, columns, window, cx);
            }),
    )
}

/// The colours that the cells can have.
pub(crate) fn fill_menu(
    menu: PopupMenu,
    view: &WeakEntity<DocumentView>,
    accent: [u8; 3],
    cx: &App,
) -> PopupMenu {
    let current = view
        .upgrade()
        .and_then(|view| view.read(cx).chosen_fill(cx));
    let choices = slides::choices(ThingMenu::Fill).into_iter();
    choices.fold(menu, |menu, choice| {
        let fill = choice.value.and_then(TextColor::read);
        let item = match fill {
            Some(fill) => {
                let [r, g, b] = fill.with(accent);
                let color = rgb(u32::from_be_bytes([0, r, g, b])).into();
                color_item(choice.label, color, cx)
            }
            None => PopupMenuItem::new(choice.label),
        };
        let view = view.clone();
        let is_chosen = current == Some(fill);
        menu.item(item.checked(is_chosen).on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.look_of_cells(CellChange::Fill(fill), window, cx);
            });
        }))
    })
}

/// The lines that the cells can have.
pub(crate) fn lines_menu(
    menu: PopupMenu,
    view: &WeakEntity<DocumentView>,
    row: impl Fn(&'static str, SharedString) -> PopupMenuItem,
    cx: &App,
) -> PopupMenu {
    let line = |style: LineStyle| Some(CellLine { style, color: None });
    let thin = line(LineStyle::THIN);
    let groups: [&[_]; 3] = [
        &[
            (
                Edges::All,
                thin,
                key("slides-edges-all"),
                regular::BORDER_ALL,
                "a",
            ),
            (
                Edges::Outside,
                thin,
                key("slides-edges-outside"),
                regular::BORDER_OUTSIDE,
                "s",
            ),
            (
                Edges::Inside,
                thin,
                key("slides-edges-inside"),
                regular::BORDER_INSIDE,
                "i",
            ),
        ],
        &[
            (
                Edges::Top,
                thin,
                key("slides-edges-top"),
                regular::BORDER_TOP,
                "p",
            ),
            (
                Edges::Bottom,
                thin,
                key("slides-edges-bottom"),
                regular::BORDER_BOTTOM,
                "b",
            ),
            (
                Edges::Left,
                thin,
                key("slides-edges-left"),
                regular::BORDER_LEFT,
                "l",
            ),
            (
                Edges::Right,
                thin,
                key("slides-edges-right"),
                regular::BORDER_RIGHT,
                "r",
            ),
        ],
        &[
            (
                Edges::Outside,
                line(LineStyle::THICK),
                key("table-lines-thick"),
                regular::BORDER_OUTSIDE,
                "t",
            ),
            (
                Edges::Bottom,
                line(LineStyle::DOUBLE),
                key("table-lines-double"),
                regular::BORDER_TOP_BOTTOM_DOUBLE,
                "d",
            ),
            (
                Edges::All,
                None,
                key("table-lines-none"),
                regular::BORDER_NONE,
                "n",
            ),
        ],
    ];
    groups
        .into_iter()
        .enumerate()
        .fold(menu, |menu, (at, group)| {
            let menu = match at {
                0 => menu,
                _ => menu.separator(),
            };
            group
                .iter()
                .fold(menu, |menu, &(edges, line, label, glyph, keys)| {
                    let view = view.clone();
                    let item = row(glyph, tr(label));
                    let item = item.on_click(move |_, window, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.look_of_cells(CellChange::Lines(edges, Some(line)), window, cx);
                        });
                    });
                    menu.item(ribbon_keys::own_item(keys, item, cx))
                })
        })
}

/// The widths in percent that the menu of the columns offers.
const WIDTHS: [u8; 9] = [10, 15, 20, 25, 30, 33, 40, 50, 60];

/// How wide the chosen columns of a document's table can be.
pub(crate) fn width_menu(menu: PopupMenu, view: &WeakEntity<DocumentView>, cx: &App) -> PopupMenu {
    let editor = view.upgrade().map(|view| view.read(cx).editor.clone());
    let current = editor.and_then(|editor| editor.read(cx).column_width());
    let own = current.flatten().filter(|width| !WIDTHS.contains(width));
    let widths = std::iter::once(None).chain(own.into_iter().chain(WIDTHS).map(Some));
    widths.fold(menu, |menu, width| {
        let view = view.clone();
        let item = PopupMenuItem::new(width_label(width)).checked(current == Some(width));
        menu.item(item.on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| view.set_columns(width, window, cx));
        }))
    })
}

pub(crate) fn width_label(width: Option<u8>) -> SharedString {
    match width {
        Some(width) => format!("{width}%").into(),
        None => tr("table-width-text"),
    }
}

impl DocumentView {
    /// Gives the chosen columns a width in percent, or leaves them to their text.
    pub(crate) fn set_columns(
        &mut self,
        width: Option<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.set_column_width(width, window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
    }
}

/// What the right-click menu has for the table where the caret is.
pub(crate) fn table_menu(
    menu: PopupMenu,
    table: TableContext,
    view: &WeakEntity<DocumentView>,
    p: Palette,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    use Command::*;
    let add = move |menu: PopupMenu, commands: &[Command]| {
        commands.iter().fold(menu, |menu, command| {
            let is_allowed = command.table_command().is_none_or(|of| table.allows(of));
            menu.item(command.popup_item(command.label(), p).disabled(!is_allowed))
        })
    };
    let menu = add(
        menu.separator(),
        &[
            TableInsertRowAbove,
            TableInsertRowBelow,
            TableInsertColumnLeft,
            TableInsertColumnRight,
        ],
    );
    let menu = add(
        menu.separator(),
        &[TableDeleteRow, TableDeleteColumn, TableDelete],
    )
    .separator();
    let groups: [(&str, &'static [Command]); 3] = [
        (
            key("table-menu-select"),
            &[TableSelectRow, TableSelectColumn, TableSelectAll],
        ),
        (
            key("table-menu-merge"),
            &[TableMergeRight, TableMergeDown, TableSplit],
        ),
        (
            key("table-menu-alignment"),
            &[TableAlignLeft, TableAlignCenter, TableAlignRight],
        ),
    ];
    let menu = groups.into_iter().fold(menu, |menu, (label, commands)| {
        menu.submenu(tr(label), window, cx, move |menu, _, _| add(menu, commands))
    });
    let menu = menu.separator();
    let of = view.clone();
    let menu = menu.submenu(tr("table-fill"), window, cx, move |menu, _, cx| {
        fill_menu(menu, &of, folio_format::ACCENT, cx)
    });
    let of = view.clone();
    let menu = menu.submenu(tr("table-lines"), window, cx, move |menu, _, cx| {
        let row = |glyph, label| {
            let icon = CommandIcon::new(glyph, CommandFamily::Neutral, p);
            PopupMenuItem::new(label).icon(icon.menu())
        };
        lines_menu(menu, &of, row, cx)
    });
    let of = view.clone();
    let menu = menu.submenu(tr("table-width"), window, cx, move |menu, _, cx| {
        add(
            width_menu(menu, &of, cx).separator(),
            &[TableEqualColumns, TableFitColumns],
        )
    });
    add(menu.separator(), &[SortUp, SortDown, TableToText])
}
