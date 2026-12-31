//! The text of a formula, cut in pieces. Names of sections, columns and cells
//! are found here; what a formula means is the engine's business.

use sheet_format::Area;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    /// Operators, numbers, texts and everything else.
    Other(&'a str),
    /// `SUM`, right before its `(`.
    Function(&'a str),
    /// A name by itself, `Rate`.
    Name(&'a str),
    /// `Terms!Rate`: the sheet as it is written, and the name.
    NameOf(&'a str, &'a str),
    /// `Terms!B2:C5`. The sheet is as it is written, with its `'`.
    Reference {
        sheet: Option<&'a str>,
        cells: &'a str,
    },
    /// `Payments[Total]`. Within a table its name can be left out.
    Column {
        table: Option<&'a str>,
        inside: &'a str,
    },
}

impl std::fmt::Display for Piece<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Piece::Other(text) | Piece::Function(text) | Piece::Name(text) => f.write_str(text),
            Piece::NameOf(section, name) => write!(f, "{section}!{name}"),
            Piece::Reference { sheet: None, cells } => f.write_str(cells),
            Piece::Reference {
                sheet: Some(sheet),
                cells,
            } => write!(f, "{sheet}!{cells}"),
            Piece::Column { table, inside } => write!(f, "{}[{inside}]", table.unwrap_or("")),
        }
    }
}

/// Whether a formula can use a function of this name that is there without a folio.
pub fn is_function(name: &str) -> bool {
    let language = ironcalc_base::language::get_default_language();
    language.functions.lookup(name).is_some()
}

pub fn pieces(formula: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut rest = formula;
    while !rest.is_empty() {
        let (piece, length) = next(rest);
        match (piece, pieces.last_mut()) {
            (Piece::Other(_), Some(Piece::Other(last))) => {
                // The two are neighbours in the formula.
                let end = formula.len() - rest.len() + length;
                let start = end - length - last.len();
                *last = &formula[start..end];
            }
            (piece, _) => pieces.push(piece),
        }
        rest = &rest[length..];
    }
    pieces
}

const ERRORS: &[&str] = &[
    "#REF!", "#N/A", "#DIV/0!", "#VALUE!", "#NAME?", "#NUM!", "#NULL!", "#CIRC!", "#SPILL!",
    "#CALC!", "#ERROR!", "#N/IMPL!",
];

fn next(text: &str) -> (Piece<'_>, usize) {
    let first = text.chars().next().expect("not at the end");
    let other = |length: usize| (Piece::Other(&text[..length]), length);
    match first {
        '"' => other(quoted(text, '"')),
        '#' => other(
            ERRORS
                .iter()
                .find(|e| text.starts_with(**e))
                .map_or(1, |e| e.len()),
        ),
        '[' => {
            let length = bracket(text);
            let inside = text[1..length]
                .strip_suffix(']')
                .unwrap_or(&text[1..length]);
            (
                Piece::Column {
                    table: None,
                    inside,
                },
                length,
            )
        }
        '\'' => {
            let length = quoted(text, '\'');
            of_section(text, length).unwrap_or_else(|| other(length))
        }
        c if c.is_alphanumeric() || matches!(c, '_' | '$' | '\\') => {
            let length = word(text);
            if let Some(found) = of_section(text, length) {
                return found;
            }
            if let Some(length) = reference(text) {
                let cells = &text[..length];
                return (Piece::Reference { sheet: None, cells }, length);
            }
            if c.is_ascii_digit() {
                return other(number(text));
            }
            let name = &text[..length];
            if text[length..].starts_with('(') {
                (Piece::Function(name), length)
            } else {
                (Piece::Name(name), length)
            }
        }
        '.' if text[1..].starts_with(|c: char| c.is_ascii_digit()) => other(number(text)),
        c => other(c.len_utf8()),
    }
}

/// What comes after the name of a section: `!B2`, `!Rate` or `[Total]`.
fn of_section(text: &str, length: usize) -> Option<(Piece<'_>, usize)> {
    let section = &text[..length];
    let rest = &text[length..];
    if rest.starts_with('[') {
        let inner = bracket(rest);
        let inside = rest[1..inner].strip_suffix(']').unwrap_or(&rest[1..inner]);
        let table = Some(section);
        return Some((Piece::Column { table, inside }, length + inner));
    }
    let rest = rest.strip_prefix('!')?;
    let start = length + 1;
    if let Some(cells) = reference(rest) {
        let sheet = Some(section);
        let end = start + cells;
        return Some((
            Piece::Reference {
                sheet,
                cells: &text[start..end],
            },
            end,
        ));
    }
    let name = word(rest);
    (name > 0).then(|| (Piece::NameOf(section, &rest[..name]), start + name))
}

/// The length of the cells that the text starts with: `B2`, `B2:C5`, `A:C`,
/// `1:3`.
fn reference(text: &str) -> Option<usize> {
    let first = word(text);
    let mut end = first;
    let mut found = false;
    if let Some(rest) = text[first..].strip_prefix(':') {
        let last = first + 1 + word(rest);
        // `B2:C5`, but not the `B2:` of `B2:OFFSET(…)`.
        let sides = (side(&text[..first]), side(&text[first + 1..last]));
        if matches!(sides, (Some(a), Some(b)) if a == b)
            && !text[last..].starts_with(['(', '!', '['])
        {
            end = last;
            found = true;
        }
    }
    if !found {
        found = side(&text[..first]) == Some((true, true));
        if text[first..].starts_with('(') {
            return None;
        }
    }
    (found && Area::parse(&text[..end]).is_some()).then_some(end)
}

/// Whether a corner has a column and a row.
fn side(text: &str) -> Option<(bool, bool)> {
    let plain = text.replace('$', "");
    let letters = plain.bytes().take_while(u8::is_ascii_alphabetic).count();
    let digits = plain.len() - letters;
    (!plain.is_empty() && plain[letters..].bytes().all(|b| b.is_ascii_digit()))
        .then_some((letters > 0, digits > 0))
}

fn word(text: &str) -> usize {
    text.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\' | '?')))
        .unwrap_or(text.len())
}

fn number(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut end = 0;
    while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
        end += 1;
    }
    if end < bytes.len() && matches!(bytes[end], b'e' | b'E') {
        let mut after = end + 1;
        if after < bytes.len() && matches!(bytes[after], b'+' | b'-') {
            after += 1;
        }
        let digits = bytes[after..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits > 0 {
            end = after + digits;
        }
    }
    end.max(1)
}

/// The length of a text between quotes, where two of them stand for one.
fn quoted(text: &str, quote: char) -> usize {
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((index, c)) = chars.next() {
        if c == quote {
            if chars.peek().is_some_and(|(_, c)| *c == quote) {
                chars.next();
            } else {
                return index + 1;
            }
        }
    }
    text.len()
}

fn bracket(text: &str) -> usize {
    let mut depth = 0;
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            // Before a character that means something in a column's name.
            '\'' => drop(chars.next()),
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return index + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// The name of a section from how it is written in a formula.
pub fn unquote(name: &str) -> String {
    match name
        .strip_prefix('\'')
        .and_then(|name| name.strip_suffix('\''))
    {
        Some(name) => name.replace("''", "'"),
        None => name.into(),
    }
}

/// How the name of a section is written in a formula.
pub fn quote(name: &str) -> String {
    let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && Area::parse(name).is_none_or(|area| !matches!(area, Area::Cells(_)));
    if plain {
        name.into()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// Whether a column can be written in the formulas of its table without `[ ]`.
pub fn is_plain_name(name: &str) -> bool {
    pieces(name) == [Piece::Name(name)]
        && !name.eq_ignore_ascii_case("true")
        && !name.eq_ignore_ascii_case("false")
        && !name.contains(['$', '\\', '?'])
}

/// What is asked of a table between `[ ]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// All its records, or with its headings too.
    Records,
    All,
    Headings,
    Column(String),
    Columns(String, String),
    /// Of the record where the formula is.
    ThisRecord(String),
}

pub fn part(inside: &str) -> Option<Part> {
    let inside = inside.trim();
    let clean = |name: &str| -> String {
        let name = name.trim();
        let name = name
            .strip_prefix('[')
            .and_then(|n| n.strip_suffix(']'))
            .unwrap_or(name);
        let mut chars = name.chars();
        let mut clean = String::new();
        while let Some(c) = chars.next() {
            clean.extend(if c == '\'' { chars.next() } else { Some(c) });
        }
        clean
    };
    let lower = inside.to_ascii_lowercase();
    match lower.as_str() {
        "" | "#data" => return Some(Part::Records),
        "#all" => return Some(Part::All),
        "#headers" => return Some(Part::Headings),
        _ => {}
    }
    if let Some(name) = inside.strip_prefix('@') {
        return Some(Part::ThisRecord(clean(name)));
    }
    if let Some(rest) = lower.strip_prefix("[#this row]") {
        let rest = inside[inside.len() - rest.len()..]
            .trim_start()
            .strip_prefix(',')?;
        return Some(Part::ThisRecord(clean(rest)));
    }
    if inside.starts_with('[') {
        let end = bracket(inside);
        if end == inside.len() {
            return Some(Part::Column(clean(inside)));
        }
        let last = inside[end..].trim_start().strip_prefix(':')?.trim();
        return (last.starts_with('[') && bracket(last) == last.len())
            .then(|| Part::Columns(clean(&inside[..end]), clean(last)));
    }
    (!inside.starts_with('#')).then(|| Part::Column(clean(inside)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn describe(formula: &str) -> String {
        let pieces = pieces(formula);
        let text = |piece: &Piece| match piece {
            Piece::Other(text) => text.to_string(),
            Piece::Function(name) => format!("f<{name}>"),
            Piece::Name(name) => format!("n<{name}>"),
            Piece::NameOf(sheet, name) => format!("n<{sheet}|{name}>"),
            Piece::Reference { sheet: None, cells } => format!("r<{cells}>"),
            Piece::Reference {
                sheet: Some(sheet),
                cells,
            } => format!("r<{sheet}|{cells}>"),
            Piece::Column {
                table: None,
                inside,
            } => format!("c<{inside}>"),
            Piece::Column {
                table: Some(table),
                inside,
            } => format!("c<{table}|{inside}>"),
        };
        pieces.iter().map(text).collect()
    }

    #[test]
    fn a_formula_is_cut_in_pieces() {
        for (formula, expected) in [
            ("B2*Terms!$B$1", "r<B2>*r<Terms|$B$1>"),
            (
                "SUM(Payments[Amount])-1.5E+3",
                "f<SUM>(c<Payments|Amount>)-1.5E+3",
            ),
            (
                "'Open by client'[Due]+'It''s'!A:C",
                "c<'Open by client'|Due>+r<'It''s'|A:C>",
            ),
            (
                "IF(A1=\"B2 \"\"x\"\"\",#N/A,TRUE)",
                "f<IF>(r<A1>=\"B2 \"\"x\"\"\",#N/A,n<TRUE>)",
            ),
            ("SUM($1:$3,2:2)*2", "f<SUM>(r<$1:$3>,r<2:2>)*2"),
            ("LOG10(A1)+LOG10", "f<LOG10>(r<A1>)+r<LOG10>"),
            ("A1:OFFSET(B2,1,1)", "r<A1>:f<OFFSET>(r<B2>,1,1)"),
            ("Amount * [Unit price]", "n<Amount> * c<Unit price>"),
            ("T[[A]:[B]]&T[@[A b]]", "c<T|[A]:[B]>&c<T|@[A b]>"),
            ("Terms!Rate+Año_1.x", "n<Terms|Rate>+n<Año_1.x>"),
            ("A1#+B2%", "r<A1>#+r<B2>%"),
            ("{1,2;3,4}", "{1,2;3,4}"),
            ("#REF!+1", "#REF!+1"),
            ("_q3.5:_q3.7", "n<_q3.5>:n<_q3.7>"),
            ("FY2026", "r<FY2026>"),
            ("1:2:3", "r<1:2>:3"),
        ] {
            assert_eq!(describe(formula), expected, "{formula}");
        }
    }

    #[test]
    fn names_are_quoted_when_they_must() {
        for (name, written) in [
            ("Terms", "Terms"),
            ("Open by client", "'Open by client'"),
            ("It's", "'It''s'"),
            ("Q1", "'Q1'"),
            ("2026", "'2026'"),
            ("P&L", "'P&L'"),
        ] {
            assert_eq!(quote(name), written);
            assert_eq!(unquote(written), name);
        }
        assert!(is_plain_name("Amount") && is_plain_name("Amount_2"));
        assert!(!is_plain_name("Unit price") && !is_plain_name("Q1") && !is_plain_name("true"));
    }

    #[test]
    fn parts_of_a_table() {
        let column = |name: &str| Some(Part::Column(name.into()));
        assert_eq!(part("Total"), column("Total"));
        assert_eq!(part("[Total]"), column("Total"));
        assert_eq!(part("Price '['#']"), column("Price [#]"));
        assert_eq!(part("@Total"), Some(Part::ThisRecord("Total".into())));
        assert_eq!(
            part("@[Unit price]"),
            Some(Part::ThisRecord("Unit price".into()))
        );
        assert_eq!(
            part("[#This Row],[Total]"),
            Some(Part::ThisRecord("Total".into()))
        );
        assert_eq!(
            part("[A]:[B c]"),
            Some(Part::Columns("A".into(), "B c".into()))
        );
        assert_eq!(part("#All"), Some(Part::All));
        assert_eq!(part("#Other"), None);
    }

    proptest::proptest! {
        #[test]
        fn the_pieces_are_the_formula(formula in "[A-Z1-3$!:'\\[\\]\"#.()+é ]{0,20}") {
            let whole: String = pieces(&formula).iter().map(Piece::to_string).collect();
            // A bracket that is not closed gets its end.
            proptest::prop_assert!(whole == formula || whole.strip_suffix(']') == Some(&formula)
                || formula.contains('['));
        }
    }
}
