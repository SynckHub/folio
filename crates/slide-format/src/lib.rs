//! The text of a presentation: slides between `:::` lines, and in each the things
//! that it holds, whose indentation is their outline. See `docs/format/slides.md`.

mod apply;
mod arrange;
mod attributes;
mod change;
mod check;
mod deck;
mod edit;
mod guides;
mod identity;
pub mod motion;
mod parse;
mod settle;
mod shape;
mod slides;
mod target;
mod tie;
mod windows;
mod write;

pub use attributes::{Attributes, Margin};
pub use change::DeckChange;
pub use check::Problem;
pub use deck::{Deck, Kind, Part, Slide, Thing};
pub use edit::{Place, Side};
pub use guides::Guides;
pub use identity::{Id, Identities};
pub use parse::read_thing;
pub use shape::{Margins, Outline, PAD, Shape, Step};
pub use target::{Spot, Target};
pub use tie::{Dot, End};
pub use write::write_thing;

/// How slides are written, for an assistant.
pub const GUIDE: &str = include_str!("guide.txt");

/// The text of a new presentation.
pub const NEW: &str = "::: look {font=Arial accent=#1f4e79}\n:::\n\n::: slide\n:::\n";
