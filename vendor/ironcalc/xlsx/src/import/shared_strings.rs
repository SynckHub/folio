use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::ops::Range;

use ironcalc_base::types::{Cell, SheetData};

use super::xml::{string_text, XmlNode};

use crate::error::XlsxError;

/// The workbook's shared strings while its sheets are read: the list, and an
/// index from each string to its first position in it. Inline-string and
/// formula-string (`t="str"`) cells look their text up here; a linear search
/// of the list per cell made such workbooks quadratic to load.
pub(crate) struct SharedStringTable {
    strings: Vec<String>,
    index: HashMap<String, i32>,
    /// The looks of those with words that have one of their own.
    pub(crate) looks: HashMap<i32, WordLooks>,
}

impl SharedStringTable {
    pub(crate) fn new(strings: Vec<String>) -> SharedStringTable {
        let mut index = HashMap::with_capacity(strings.len());
        for (i, s) in strings.iter().enumerate() {
            // The first occurrence wins, as a search of the list would find it.
            index.entry(s.clone()).or_insert(i as i32);
        }
        SharedStringTable {
            strings,
            index,
            looks: HashMap::new(),
        }
    }

    /// The position of `s` in the list, appending it if it is not there yet.
    fn index_of(&mut self, s: &str) -> i32 {
        if let Some(i) = self.index.get(s) {
            return *i;
        }
        let i = self.strings.len() as i32;
        self.strings.push(s.to_string());
        self.index.insert(s.to_string(), i);
        i
    }

    /// Takes the strings that a sheet has added into the list, in the order of the sheets, and
    /// gives its cells the positions that they have there.
    pub(crate) fn take_in(&mut self, added: AddedStrings, sheet_data: &mut SheetData) {
        let AddedStrings { first, strings, .. } = added;
        let positions: Vec<i32> = strings.iter().map(|s| self.index_of(s)).collect();
        if (first..).zip(&positions).all(|(was, is)| was == *is) {
            return;
        }
        let position = |si: i32| positions.get(usize::try_from(si - first).ok()?).copied();
        let moved: Vec<_> = sheet_data
            .cells()
            .filter_map(|(row, column, cell)| match *cell {
                Cell::SharedString { si, s } => {
                    let si = position(si)?;
                    Some((row, column, Cell::SharedString { si, s }))
                }
                _ => None,
            })
            .collect();
        for (row, column, cell) in moved {
            sheet_data.set_cell(row, column, cell);
        }
    }

    pub(crate) fn into_strings(self) -> Vec<String> {
        self.strings
    }
}

/// The strings while one sheet is read. Several are read at once, so each keeps what it adds.
pub(crate) struct SheetStrings<'a> {
    shared: &'a SharedStringTable,
    added: AddedStrings,
}

/// What one sheet adds to the strings, numbered as if it was the only one that does.
pub(crate) struct AddedStrings {
    first: i32,
    strings: Vec<String>,
    index: HashMap<String, i32>,
}

impl<'a> SheetStrings<'a> {
    pub(crate) fn new(shared: &'a SharedStringTable) -> Self {
        SheetStrings {
            shared,
            added: AddedStrings {
                first: shared.strings.len() as i32,
                strings: Vec::new(),
                index: HashMap::new(),
            },
        }
    }

    pub(crate) fn index_of(&mut self, s: &str) -> i32 {
        let added = &mut self.added;
        if let Some(i) = self.shared.index.get(s).or_else(|| added.index.get(s)) {
            return *i;
        }
        let i = added.first + added.strings.len() as i32;
        added.strings.push(s.to_string());
        added.index.insert(s.to_string(), i);
        i
    }

    pub(crate) fn into_added(self) -> AddedStrings {
        self.added
    }
}

/// How the words of a string look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WordLooks {
    /// In order, all of the text. `None` where the words look as their cell.
    pub runs: Vec<(Range<usize>, Option<WordLook>)>,
    /// Whether they differ in something else, such as a color or a size, which is lost.
    pub has_others: bool,
}

/// What a run of words is, whatever its cell is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordLook {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub script: Script,
    /// Whether they are in a font of code.
    pub code: bool,
}

/// Where the letters stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Script {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

/// The strings, and the looks of those whose words have one of their own.
pub(crate) type Strings = (Vec<String>, HashMap<i32, WordLooks>);

/// Reads the list of shared strings in an Excel workbook
/// IronCalc has no place for the _internal_ styling of a string, which is given beside them.
/// See Section 18.4
pub(crate) fn read_shared_strings<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
) -> Result<Strings, XlsxError> {
    match archive.by_name("xl/sharedStrings.xml") {
        Ok(file) => read_shared_strings_from_xml(XmlNode::parse(BufReader::new(file))?),
        Err(_e) => Ok(Strings::default()),
    }
}

#[cfg(test)]
fn read_shared_strings_from_string(text: &str) -> Result<Vec<String>, XlsxError> {
    read_shared_strings_from_xml(XmlNode::parse(text.as_bytes())?).map(|(strings, _)| strings)
}

fn read_shared_strings_from_xml(doc: XmlNode) -> Result<Strings, XlsxError> {
    let mut shared_strings = Vec::new();
    push_strings(&doc, false, &mut shared_strings);
    let strings = doc.descendants().filter(|node| node.has_tag_name("si"));
    let looks = (0..).zip(strings);
    let looks = looks.filter_map(|(index, node)| Some((index, word_looks(node)?)));
    Ok((shared_strings, looks.collect()))
}

fn is_code_font(name: &str) -> bool {
    matches!(name, "Courier New" | "Courier" | "Consolas" | "Menlo")
}

/// `None` if all words of a string look as the cell.
fn word_looks(node: &XmlNode) -> Option<WordLooks> {
    let mut looks = WordLooks::default();
    let mut text = String::new();
    let mut others: Vec<Vec<&XmlNode>> = Vec::new();
    let mut fonts: Vec<&str> = Vec::new();
    for run in node.children().filter(|node| node.has_tag_name("r")) {
        let start = text.len();
        push_text(run, node.preserves_space(false), &mut text);
        let own = run.children().find(|node| node.has_tag_name("rPr"));
        let look = own.map(|own| {
            let is = |name: &str| {
                let there = own.children().find(|node| node.has_tag_name(name));
                there.is_some_and(|node| {
                    !matches!(node.attribute("val"), Some("0" | "false" | "none"))
                })
            };
            let value = |name: &str| {
                let there = own.children().find(|node| node.has_tag_name(name));
                there.and_then(|node| node.attribute("val"))
            };
            WordLook {
                script: match value("vertAlign") {
                    Some("superscript") => Script::Superscript,
                    Some("subscript") => Script::Subscript,
                    _ => Script::Baseline,
                },
                code: value("rFont").is_some_and(is_code_font),
                bold: is("b"),
                italic: is("i"),
                underline: is("u"),
                strike: is("strike"),
            }
        });
        // What the words of the cell look like is not known here, but nobody gives a run of its
        // own the color of all texts.
        let is_said = |node: &&XmlNode| match node.tag_name() {
            "b" | "i" | "u" | "strike" | "family" | "charset" | "scheme" | "vertAlign" => false,
            // Those of code are told above.
            "rFont" => false,
            "color" => node.attribute("theme") != Some("1") && node.attribute("auto").is_none(),
            _ => true,
        };
        if !text[start..].trim().is_empty() {
            if let Some(own) = own {
                others.push(own.children().filter(is_said).collect());
                let font = own.children().find(|node| node.has_tag_name("rFont"));
                let font = font
                    .and_then(|node| node.attribute("val"))
                    .unwrap_or_default();
                fonts.extend((!is_code_font(font)).then_some(font));
            } else {
                looks.has_others |= node
                    .descendants()
                    .any(|node| node.has_tag_name("color") && is_said(&node));
            }
        }
        looks.runs.push((start..text.len(), look));
    }
    let same = |a: &Vec<&XmlNode>, b: &Vec<&XmlNode>| {
        a.len() == b.len() && a.iter().all(|node| b.contains(node))
    };
    looks.has_others |= others.iter().any(|other| !same(other, &others[0]));
    looks.has_others |= fonts.iter().any(|font| *font != fonts[0]);
    let is_any = looks.runs.iter().any(|(_, look)| look.is_some());
    is_any.then_some(looks)
}

/// Appends the string of each `<si>` at or under `node` to `strings`, in
/// document order. `preserve_space` is what `xml:space` says around `node`.
fn push_strings(node: &XmlNode, preserve_space: bool, strings: &mut Vec<String>) {
    let preserve_space = node.preserves_space(preserve_space);
    if node.has_tag_name("si") {
        let mut text = String::new();
        push_text(node, preserve_space, &mut text);
        strings.push(text);
        return;
    }
    for child in node.children() {
        push_strings(child, preserve_space, strings);
    }
}

/// Appends the text of each `<t>` at or under `node` to `text`, in document
/// order: the plain text of a string, or each run of a rich-text one.
fn push_text(node: &XmlNode, preserve_space: bool, text: &mut String) {
    let preserve_space = node.preserves_space(preserve_space);
    if node.has_tag_name("t") {
        let t = string_text(node.text().unwrap_or(""), preserve_space);
        text.push_str(&decode_xlsx_escapes(t));
        return;
    }
    for child in node.children() {
        push_text(child, preserve_space, text);
    }
}

/// Decodes Excel's `_xXXXX_` escape sequences for characters that are invalid in XML 1.0.
/// For example, `_x0001_` → U+0001 (SOH).
pub(crate) fn decode_xlsx_escapes(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_string();
    }

    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut result = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        // Look for _xHHHH_ pattern (7 bytes: '_', 'x', 4 hex digits, '_')
        if i + 6 < len && bytes[i] == b'_' && bytes[i + 1] == b'x' && bytes[i + 6] == b'_' {
            let hex = &s[i + 2..i + 6];

            if hex.chars().all(|c| c.is_ascii_hexdigit()) {
                if let Ok(code) = u32::from_str_radix(hex, 16) {
                    if let Some(c) = char::from_u32(code) {
                        result.push(c);
                        i += 7;
                        continue;
                    }
                }
            }
        }

        if let Some(c) = s[i..].chars().next() {
            result.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }

    result
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn test_shared_strings() {
        let xml_string = r#"
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="3" uniqueCount="3">
    <si>
        <t>A string</t>
    </si>
    <si>
        <t>A second String</t>
    </si>
    <si>
        <r>
            <t>Hello</t>
        </r>
            <r>
            <rPr>
                <b/>
                <sz val="11"/>
                <color rgb="FFFF0000"/>
                <rFont val="Inter"/>
                <family val="2"/>
                <scheme val="minor"/>
            </rPr>
            <t xml:space="preserve"> World</t>
        </r>
    </si>
</sst>"#;
        let shared_strings = read_shared_strings_from_string(xml_string.trim()).unwrap();
        assert_eq!(
            shared_strings,
            [
                "A string".to_string(),
                "A second String".to_string(),
                "Hello World".to_string()
            ]
        );
    }

    #[test]
    fn test_decode_xlsx_escapes_control_chars() {
        assert_eq!(decode_xlsx_escapes("_x0001_"), "\x01");
        assert_eq!(decode_xlsx_escapes("_x001F_"), "\x1F");
        assert_eq!(decode_xlsx_escapes("_x000B_"), "\x0B");
        assert_eq!(decode_xlsx_escapes("hello_x0001_world"), "hello\x01world");
    }

    #[test]
    fn test_decode_xlsx_escapes_literal_underscore() {
        // _x005F_ decodes to underscore; the rest is literal
        assert_eq!(decode_xlsx_escapes("_x005F_x0001_"), "_x0001_");
        assert_eq!(decode_xlsx_escapes("_x005F_x005F_"), "_x005F_");
    }

    #[test]
    fn test_decode_xlsx_escapes_non_patterns() {
        // Strings that look similar but are not valid _xHHHH_ patterns
        assert_eq!(decode_xlsx_escapes("_xGGGG_"), "_xGGGG_"); // non-hex digits
        assert_eq!(decode_xlsx_escapes("_x001"), "_x001"); // too short
        assert_eq!(decode_xlsx_escapes("_x00001_"), "_x00001_"); // 5 hex digits
        assert_eq!(decode_xlsx_escapes("plain text"), "plain text");
        assert_eq!(decode_xlsx_escapes("_hello"), "_hello");
    }

    #[test]
    fn test_decode_xlsx_escapes_nul() {
        assert_eq!(decode_xlsx_escapes("_x0000_"), "\x00");
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    #[test]
    fn finds_the_first_occurrence_and_appends_new_strings() {
        let mut table =
            SharedStringTable::new(vec!["a".to_string(), "b".to_string(), "a".to_string()]);
        assert_eq!(table.index_of("a"), 0);
        assert_eq!(table.index_of("b"), 1);
        assert_eq!(table.index_of("c"), 3);
        assert_eq!(table.index_of("c"), 3);
        assert_eq!(table.into_strings(), ["a", "b", "a", "c"]);
    }

    /// Sheets that are read at once number what they add as if each was the only one.
    #[test]
    fn what_sheets_add_goes_in_their_order() {
        let mut shared = SharedStringTable::new(vec!["a".to_string()]);
        let read = |texts: &[&str]| {
            let mut strings = SheetStrings::new(&shared);
            let mut data = SheetData::new();
            for (row, text) in (1..).zip(texts) {
                let si = strings.index_of(text);
                data.set_cell(row, 1, Cell::SharedString { si, s: 0 });
            }
            (strings.into_added(), data)
        };
        let texts = [&["b", "a", "c"][..], &["d", "c", "a", "b", "d"]];
        let sheets = texts.map(read);
        let sheets = sheets.map(|(added, mut data)| {
            shared.take_in(added, &mut data);
            data
        });
        let strings = shared.into_strings();
        assert_eq!(strings, ["a", "b", "c", "d"]);
        for (texts, data) in texts.iter().zip(&sheets) {
            let there: Vec<_> = data
                .cells()
                .filter_map(|(_, _, cell)| match *cell {
                    Cell::SharedString { si, .. } => Some(strings[si as usize].as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(there, *texts);
        }
    }
}
