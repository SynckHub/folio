pub(super) use crate::buffer::Anchor;
use crate::{buffer::Bias, document::Document};

pub(super) fn anchor(doc: &Document, at: usize, left: bool) -> Anchor {
    doc.buffer
        .anchor_at(at, if left { Bias::Left } else { Bias::Right })
}

pub(super) fn replace(
    doc: &mut Document,
    selection: Option<crate::Selection>,
    text: &str,
    kind: crate::document::EditKind,
) -> Vec<crate::buffer::Edit> {
    let selections = selection.map_or_else(|| doc.selections(), |s| vec![s]);
    doc.replace(selections, text, kind)
}
