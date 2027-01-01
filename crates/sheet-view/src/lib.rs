//! The view of the sheets of a folio: the page with its cells and texts, and the
//! ribbon, the panels and the status for it. The window that shows them has the
//! files, the tabs and the settings.
extern crate gpui_kit as gpui;

use gpui_kit::App;
use shell::agent::Assistants;

mod agent;
mod answers;
mod answers_panel;
mod asking;
mod asks;
mod book_view;
mod cells;
mod chart;
mod commands;
mod comments;
mod files;
mod formats;
mod found;
mod found_panel;
mod frame;
mod l10n;
mod look;
mod paint;
mod panels;
mod review;
mod ribbon;
mod ribbon_keys;
mod shape;
mod shapes;
mod sheets;
mod signs;
mod sparkline;
mod status;
mod swatches;
mod templates;
#[cfg(test)]
mod tests;
mod turned;
mod typed;

pub use agent::{Done, add_line, answerer, is_request, new_lines, serve};
pub use book_view::{
    BookEvent, BookView, ClipboardCells, Fixed, LanguageOf, Other, Place, Places, fixed_keys,
    spoken_cells,
};
pub use chart::{WRITER as CHARTS, kind_name as chart_name};
pub use commands::{Command, action, default_keymap, listen};
pub use files::{
    Exported, ReadSheets, SHEET_FILES, is_sheet_file, new_sheets, not_taken, read_sheets,
};
pub use look::Look;
pub use panels::{Panel, panel};
pub use ribbon::{RibbonTab, all_keys, key_menu, keys, ribbon};
pub use shapes::{shape_icon, shape_name};
pub use sheets::new_grid;
pub use status::status;
pub use templates::templates;

/// The keys that are only for the cells, and what a view needs to be there.
pub fn init(cx: &mut App) {
    book_view::bind_keys(cx);
    if !cx.has_global::<Look>() {
        cx.set_global(Look::default());
    }
    Assistants::initialize(cx);
}
