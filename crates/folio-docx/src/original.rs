//! The document as it was before the tracked changes in it.

use crate::package::{STRICT_WORD, WORD};
use roxmltree::{Document, Node};
use std::ops::Range;

/// Turn every tracked change around, so that reading the part with its changes
/// accepted reads it with the changes rejected.
pub(crate) fn reversed(document: &Document<'_>) -> String {
    let text = document.input_text();
    let mut edits = Vec::new();
    let mut nodes = vec![document.root()];
    while let Some(node) = nodes.pop() {
        if !word(node) {
            nodes.extend(node.children());
            continue;
        }
        // Numbering the change gave to the paragraph.
        if node.tag_name().name() == "numPr"
            && node
                .children()
                .any(|child| word(child) && child.tag_name().name() == "ins")
        {
            edits.push((node.range(), String::new()));
            continue;
        }
        if let Some(other) = opposite(node.tag_name().name()) {
            rename(node, other, &mut edits);
        }
        let change = node.children().find(|&child| properties_change(child));
        let Some(change) = change else {
            nodes.extend(node.children());
            continue;
        };
        for child in node.children().filter(|child| child.is_element()) {
            if child == change {
                let before = change.first_element_child();
                let before = before.into_iter().flat_map(|node| node.children());
                let before = before.filter(|&node| !outside_properties_change(node));
                let before = before.map(|node| &text[node.range()]).collect();
                edits.push((change.range(), before));
            } else if outside_properties_change(child) {
                nodes.push(child);
            } else {
                edits.push((child.range(), String::new()));
            }
        }
    }
    edits.sort_unstable_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(text.len());
    let mut end = 0;
    for (range, replacement) in edits {
        out.push_str(&text[end..range.start]);
        out.push_str(&replacement);
        end = range.end;
    }
    out.push_str(&text[end..]);
    out
}

fn word(node: Node<'_, '_>) -> bool {
    matches!(node.tag_name().namespace(), Some(WORD | STRICT_WORD))
}

fn opposite(name: &str) -> Option<&'static str> {
    Some(match name {
        "ins" => "del",
        "del" => "ins",
        "moveFrom" => "moveTo",
        "moveTo" => "moveFrom",
        "cellIns" => "cellDel",
        "cellDel" => "cellIns",
        "delText" => "t",
        "delInstrText" => "instrText",
        _ => return None,
    })
}

fn rename(node: Node<'_, '_>, name: &str, edits: &mut Vec<(Range<usize>, String)>) {
    let (text, range) = (node.document().input_text(), node.range());
    let tag = &text[range.clone()];
    let mut replace = |start: usize| {
        let length =
            tag[start..].find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '/' | '>'));
        let qualified = &tag[start..start + length.unwrap()];
        let local = start + qualified.find(':').map_or(0, |colon| colon + 1);
        let range = range.start + local..range.start + start + qualified.len();
        edits.push((range, name.to_owned()));
    };
    replace(1);
    if !tag.ends_with("/>") {
        replace(tag.rfind("</").unwrap() + 2);
    }
}

fn properties_change(node: Node<'_, '_>) -> bool {
    word(node)
        && matches!(
            node.tag_name().name(),
            "rPrChange"
                | "pPrChange"
                | "sectPrChange"
                | "tblPrChange"
                | "tblPrExChange"
                | "trPrChange"
                | "tcPrChange"
                | "tblGridChange"
        )
}

/// Word keeps these beside the earlier properties, not among them.
fn outside_properties_change(node: Node<'_, '_>) -> bool {
    word(node)
        && matches!(
            node.tag_name().name(),
            "rPr"
                | "sectPr"
                | "headerReference"
                | "footerReference"
                | "ins"
                | "del"
                | "moveFrom"
                | "moveTo"
                | "cellIns"
                | "cellDel"
                | "cellMerge"
        )
}
