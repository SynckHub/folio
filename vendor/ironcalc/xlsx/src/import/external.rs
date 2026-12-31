//! Links to other files. A workbook keeps the values it last read from them,
//! and those take the place of the link.

use std::{
    collections::HashMap,
    io::{BufReader, Read},
};

use ironcalc_base::{expressions::parser::Node, Function};

use super::{
    util::{get_attribute, resolve_target},
    worksheets::Relationship,
    xml::XmlNode,
};
use crate::error::XlsxError;

/// What was read from each linked file: by its number, the name of the sheet
/// in lower case, and the cell.
#[derive(Default)]
pub(super) struct ExternalBooks(HashMap<(usize, String, String), String>);

impl ExternalBooks {
    pub(super) fn load<R: Read + std::io::Seek>(
        archive: &mut zip::ZipArchive<R>,
        rels: &HashMap<String, Relationship>,
        relationship_ids: &[String],
    ) -> Result<Self, XlsxError> {
        let mut cells = HashMap::new();
        for (index, id) in relationship_ids.iter().enumerate() {
            let Some(rel) = rels.get(id) else { continue };
            let Ok(file) = archive.by_name(&resolve_target("xl", &rel.target)) else {
                continue;
            };
            let doc = XmlNode::parse(BufReader::new(file))?;
            let names: Vec<_> = doc
                .descendants()
                .filter(|n| n.has_tag_name("sheetName"))
                .map(|n| n.attribute("val").unwrap_or_default().to_lowercase())
                .collect();
            for sheet in doc.descendants().filter(|n| n.has_tag_name("sheetData")) {
                let number = get_attribute(sheet, "sheetId")?.parse::<usize>()?;
                let Some(name) = names.get(number) else {
                    continue;
                };
                for cell in sheet.descendants().filter(|n| n.has_tag_name("cell")) {
                    let value = cell
                        .children()
                        .find(|n| n.has_tag_name("v"))
                        .and_then(XmlNode::text);
                    let Some(value) = value else { continue };
                    let literal = match cell.attribute("t").unwrap_or("n") {
                        "n" if value.starts_with('-') => format!("({value})"),
                        "n" | "e" => value.to_string(),
                        "b" => if value == "1" { "TRUE" } else { "FALSE" }.to_string(),
                        _ => format!("\"{}\"", value.replace('"', "\"\"")),
                    };
                    let reference = get_attribute(cell, "r")?.to_string();
                    cells.insert((index + 1, name.clone(), reference), literal);
                }
            }
        }
        Ok(ExternalBooks(cells))
    }

    /// The formula with a value in the place of each link to a cell of another
    /// file. `None` if a link is to anything else, or its value is not known.
    pub(super) fn resolve(&self, formula: &str) -> Option<String> {
        let mut result = String::with_capacity(formula.len());
        let mut rest = formula;
        while let Some(start) = find_link(rest) {
            let quoted = rest[start..].starts_with('\'');
            let (before, link) = rest.split_at(start);
            result.push_str(before);
            let link = if quoted { &link[1..] } else { link };
            let (book, link) = link.strip_prefix('[')?.split_once(']')?;
            let (sheet, link) = link.split_once(if quoted { "'!" } else { "!" })?;
            let end = link
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '$'))
                .unwrap_or(link.len());
            let (cell, after) = link.split_at(end);
            if after.starts_with([':', '(', '_', '.']) {
                return None;
            }
            let key = (
                book.parse().ok()?,
                sheet.replace("''", "'").to_lowercase(),
                cell.replace('$', "").to_uppercase(),
            );
            result.push_str(self.0.get(&key)?);
            rest = after;
        }
        result.push_str(rest);
        Some(result)
    }
}

/// Where the first link to another file starts, outside of texts.
fn find_link(formula: &str) -> Option<usize> {
    let mut in_text = false;
    let bytes = formula.as_bytes();
    (0..bytes.len()).find(|&i| {
        if bytes[i] == b'"' {
            in_text = !in_text;
        }
        // `Table[Column]` and `Table[[#All],[1]]` are not links.
        let link = |at: usize| {
            bytes.get(at) == Some(&b'[')
                && bytes.get(at + 1).is_some_and(u8::is_ascii_digit)
                && formula[at..]
                    .split_once(']')
                    .is_some_and(|(book, after)| {
                        book[1..].bytes().all(|b| b.is_ascii_digit()) && !after.starts_with(']')
                    })
        };
        !in_text
            && match bytes[i] {
                b'\'' => link(i + 1),
                b'[' => {
                    link(i)
                        && !(i > 0
                            && (bytes[i - 1].is_ascii_alphanumeric()
                                || matches!(bytes[i - 1], b'_' | b'[' | b',' if formula[..i].contains('['))))
                }
                _ => false,
            }
    })
}

/// Whether the formula calls a function that neither the engine nor the file
/// has: one of a macro or an add-in, or one that is not supported.
pub(super) fn calls_unknown_function(node: &Node, names: &[String]) -> bool {
    let any = |nodes: &[Node]| nodes.iter().any(|n| calls_unknown_function(n, names));
    match node {
        Node::NamedFunctionKind { name, args, .. } => {
            let name = name.to_lowercase();
            // The prefix that a file gives a function of its own
            let name = name.strip_prefix("_xludf.").unwrap_or(&name);
            !names.iter().any(|known| known == name) || any(args)
        }
        Node::FunctionKind {
            kind:
                Function::ForecastEts
                | Function::ForecastEtsConfint
                | Function::ForecastEtsSeasonality
                | Function::ForecastEtsStat,
            ..
        } => true,
        Node::FunctionKind { args, .. } => any(args),
        Node::UnaryKind { right, .. } => calls_unknown_function(right, names),
        Node::ImplicitIntersection { child, .. } => calls_unknown_function(child, names),
        Node::OpConcatenateKind { left, right }
        | Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right, .. }
        | Node::CompareKind { left, right, .. }
        | Node::OpRangeKind { left, right } => {
            calls_unknown_function(left, names) || calls_unknown_function(right, names)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_gives_way_to_the_value_that_was_read() {
        let mut cells = HashMap::new();
        for (book, sheet, cell, value) in [
            (1, "lbo model", "G3", "5"),
            (2, "a", "B1", "(-2)"),
            (1, "o'neil", "A1", "\"x\""),
        ] {
            cells.insert((book, sheet.into(), cell.into()), value.to_string());
        }
        let books = ExternalBooks(cells);
        for (formula, expected) in [
            ("G3>='[1]LBO Model'!$G$3", Some("G3>=5")),
            ("[2]A!B1*[2]A!$B$1+1", Some("(-2)*(-2)+1")),
            ("'[1]O''Neil'!A1&\"[9]A!B1\"", Some("\"x\"&\"[9]A!B1\"")),
            ("SUM(Sales[2024])", Some("SUM(Sales[2024])")),
            (
                "SUM(Sales[[#All],[2024]])",
                Some("SUM(Sales[[#All],[2024]])"),
            ),
            ("SUM([2]A!B1:B9)", None),
            ("[2]A!C7", None),
            ("[1]!Name", None),
        ] {
            assert_eq!(books.resolve(formula).as_deref(), expected, "{formula}");
        }
    }
}
