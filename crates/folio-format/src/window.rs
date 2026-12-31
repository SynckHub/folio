//! What a slide or a grid shows of a sheet, as it asks for it and as the sheet gives it.

use std::sync::Arc;

use crate::chart::{Chart, ChartKind};

/// The words of a line, each with its value if it has one.
pub type Words = Vec<(String, Option<String>)>;

/// A part of a sheet, and how it is shown.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct Window {
    /// The part as formulas name it: `Payments`, `Terms!A1:C8`, `Payments[Total]`. Empty for a
    /// chart whose series say where their numbers are.
    pub from: String,
    /// The names of the columns that are shown, in their order. All of them if it is empty.
    pub columns: Vec<String>,
    pub show: Option<Show>,
    /// What it says of its chart, by the words that [`crate::check_chart_word`] knows.
    pub words: Words,
    pub series: Vec<WindowSeries>,
}

/// A line of a chart about some of its numbers.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct WindowSeries {
    /// Where the numbers are, as formulas name them.
    pub from: String,
    /// What it says of them, by the words that [`crate::check_series_word`] knows.
    pub words: Words,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Show {
    Table,
    Chart(ChartKind),
}

impl Show {
    pub fn from_name(name: &str) -> Option<Self> {
        if name == "table" {
            return Some(Self::Table);
        }
        ChartKind::from_name(name).map(Self::Chart)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::Chart(kind) => kind.name(),
        }
    }
}

/// What a window shows now, or in a sentence why it shows nothing.
pub type Seen = Result<Arc<Shown>, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub body: ShownBody,
    /// Its rows and its columns, as marks point at them. In a chart these are its places and its
    /// series.
    pub rows: Vec<ShownLine>,
    pub columns: Vec<ShownLine>,
    /// Whether marks point at its cells by their addresses, and not by their names.
    pub is_grid: bool,
    /// How many rows are not there, because no slide has room for so many.
    pub left_out: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShownBody {
    /// Its rows in Folio Text.
    Table(String),
    Chart(Chart),
}

/// A row or a column of what is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownLine {
    /// Its number in the grid, from 1.
    pub number: u32,
    pub name: String,
}
