//! How the page is seen, which the settings of the window say.
use std::ops::RangeInclusive;

use folio_editor::SpellingOptions;
use folio_format::NumberFormat;
use gpui_kit::Global;
use shell::agent::{AssistantSettings, Preferences};

/// The window sets it, and changes it when a [`BookEvent`](crate::BookEvent)
/// asks for something else.
#[derive(Clone, PartialEq)]
pub struct Look {
    /// In percent.
    pub zoom: u16,
    /// How wide the lines of a text are at 100 %, or as wide as the window.
    pub text_width: Option<f32>,
    /// How many lines the bar above the page shows.
    pub bar_lines: u16,
    /// None checks no spelling.
    pub spelling: Option<SpellingOptions>,
    pub assistants: Preferences,
    /// How numbers look in a folio that does not say it, or as its language has them.
    pub numbers: Option<NumberFormat>,
    /// Enter goes to the next cell, as in Excel, and does not stay.
    pub enter_moves: bool,
    /// A double click on a formula goes to the cells that it reads, and does not edit it.
    pub formula_jumps: bool,
    /// Dashed lines around what is printed of a grid, and where a page starts.
    pub print_lines: bool,
}

impl Look {
    pub const BAR_LINES: RangeInclusive<u16> = 1..=20;
}

impl Default for Look {
    fn default() -> Self {
        Self {
            zoom: 100,
            text_width: Some(740.),
            bar_lines: 1,
            spelling: None,
            assistants: Preferences::default(),
            numbers: None,
            enter_moves: false,
            formula_jumps: true,
            print_lines: true,
        }
    }
}

impl Global for Look {}

impl AssistantSettings for Look {
    fn assistants(&self) -> &Preferences {
        &self.assistants
    }

    fn assistants_mut(&mut self) -> &mut Preferences {
        &mut self.assistants
    }
}
