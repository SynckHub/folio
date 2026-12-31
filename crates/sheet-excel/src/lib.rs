//! Excel and CSV files in and out.

mod conditions;
mod copied;
mod copying;
mod csv;
mod drawings;
mod export;
mod fields;
mod files;
mod filters;
mod html;
mod import;
mod loops;
mod old;
mod pivots;
mod table_styles;

/// The name that Excel has for the cells of a sheet that are printed.
const PRINT_AREA: &str = "_xlnm.Print_Area";
/// The usual color of the charts in cells.
const SPARKLINE: &str = "#376092";

pub use self::csv::{read_csv, section_for_csv, write_csv};
pub use copied::{FromExcel, read_copied};
pub use copying::{CopiedFormula, copied_formulas};
pub use export::{Export, Loss, export};
pub use html::{Seen, read_html, write_html};
pub use import::{Difference, Import, Note, Report, import};
pub use loops::{Loop, intended_loops};
