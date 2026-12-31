//! PowerPoint files in and out.

mod cells;
mod chart;
mod export;
mod import;
mod motion;
use folio_docx::shapes;
mod template;

pub use cells::{
    CellPictures, CellShape, CellShapes, FromShape, FromShapes, Linked, Page, Relations,
};
pub use export::{Error, Export, Loss, export};
pub use import::{Import, ImportLoss, ImportLossKind, PptxError, import};

/// How many of the units of these files are in one point.
const EMU: f32 = 12_700.;
/// How much lower a line stands in the program than in Folio, as a part of its size, measured in
/// what it prints.
const DROP: f32 = 0.07;

const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const SLIDES: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";

/// The bar beside the words of a cover, by which our own covers are known again.
const BAR: &str = "Cover bar";
/// The language of words that nobody checks: none at all.
const UNCHECKED: &str = "zxx";
const FOOTNOTES: &str = "Footnotes";
const STAMP: &str = "Stamp";
const LOGO: &str = "Logo";
