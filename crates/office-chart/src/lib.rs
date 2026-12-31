//! The charts of Excel and PowerPoint, which are the same: they can be written from ours, and
//! read.

mod read;
mod series;
mod theme;
mod timeline;
mod write;

pub use read::{Found, Name, ReadSeries, read};
pub use series::{Series, series};
pub use theme::Theme;
pub use timeline::bars;
pub use write::{Labels, Written};

pub const CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
pub const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
