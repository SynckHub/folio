//! The file of a workbook. A tab is texts, grids, tables and reports, each
//! between `:::` lines. See `docs/format/sheets.md`.

mod answers;
mod area;
mod buttons;
mod keep;
mod look;
mod marks;
mod note;
mod package;
mod paper;
mod respell;
mod results;
mod scale;
mod section;
mod tab;
mod text;
mod thing;
mod value;

pub use answers::{Answer, Answers, Find, Found, FoundRow, OfCell, Search, Unread, pairs};
pub use area::{Area, Cells, MAX_COLUMNS, MAX_ROWS, cell_name, column_name, column_number};
pub use buttons::{ButtonColumn, Buttons, DayPart};
pub use folio_format::ChartKind;
pub use folio_package::{Comment, CommentAnchor, FileStamp, Publication, comment_id};
pub use look::{
    Attribute, Kind, Look, Looks, ONLY_MARKS, is_address, is_with_condition, money_format,
    rectangles, why_unknown, why_unknown_when, without_covered,
};
pub use marks::{Emphasis, Marked, read_cell, read_typed, typed_text};
pub use note::{Note, check_note_question};
pub use package::{Anchor, DocumentText, Documents, Package, TabFile, Thread, is_tab};
pub use paper::{Fit, Paper};
pub use publish::Publisher;
pub use respell::respell;
pub use results::{Results, SectionResults, hash_of};
pub use scale::{Bar, ColorScale, Icon, IconSet, Icons, Scale, ScalePlace};
pub use section::{
    Charts, Column, Grid, MAX_NAME, Miscount, Problem, Report, Rule, Section, Table, Totals, Vary,
    check_name, check_question,
};
pub use tab::{Part, Tab};
pub use text::{Text, Written as WrittenText};
pub use thing::{place, set_place};
pub use value::{
    DATE_FORMAT, DATE_TIME_FORMAT, Input, TIME_FORMAT, date_of, date_serial, implied_format,
    is_date_format,
};
