//! What an agent does with the sheets of a folio: seven tools, the same for the
//! `folio` command, for what it serves over the Model Context Protocol and for
//! the side panel of the application.

mod ask;
mod effect;
mod found;
mod mcp;
mod note;
mod tools;

pub use ask::{answered_cell, ask_for, length, note_sources};
pub use found::{
    Part, Taken, ask_part, open_parts, parts, put_together, resolve, row_for, take_part,
};
pub use mcp::{serve, serve_tools};
pub use sheet_files::KINDS as DOCUMENTS;
pub use tools::{
    call, cells_named, changes_of, definitions, deleted_sheet, findings, list_findings, nearest,
    page, repeat, short, tab_text,
};

/// The page that teaches the format, for an agent that has never seen it.
pub const GUIDE: &str = include_str!("guide.txt");

/// What `edit` can do, one on each line.
pub const CHANGES: &str = include_str!("changes.txt");

/// The most bytes one answer has. The programs of the assistants keep the rest
/// of a longer one from the model.
pub const PART: usize = 24_000;
