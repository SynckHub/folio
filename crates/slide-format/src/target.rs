//! The names of columns and records of a sheet, as windows and marks write them.

use std::fmt;

/// The columns that a window shows: `Buyer, [Price, net]`. No column has a bracket in its name.
pub(crate) fn columns(text: &str) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        let (name, after) = match rest.strip_prefix('[') {
            Some(inside) => {
                let (name, after) = inside.split_once(']')?;
                (name, after.trim_start())
            }
            None => rest.split_at(rest.find(',').unwrap_or(rest.len())),
        };
        let name = name.trim();
        if name.is_empty() || name.contains(['[', ']']) {
            return None;
        }
        names.push(name);
        if after.is_empty() {
            return Some(names);
        }
        rest = after.strip_prefix(',')?;
    }
}

/// What a mark points at: one place, or all from one to another.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pub from: Spot,
    pub to: Option<Spot>,
}

/// A record, a column, or a record in a column. A cell such as `C4` is a record here.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Spot {
    pub record: Option<String>,
    pub column: Option<String>,
}

impl Target {
    pub fn read(text: &str) -> Option<Self> {
        let (from, rest) = first_spot(text)?;
        let to = match rest {
            "" => None,
            rest => {
                let (to, rest) = first_spot(rest.strip_prefix(':')?)?;
                rest.is_empty().then_some(())?;
                Some(to)
            }
        };
        Some(Self { from, to })
    }

    pub(crate) fn spots(&self) -> impl Iterator<Item = &Spot> {
        std::iter::once(&self.from).chain(&self.to)
    }

    pub(crate) fn spots_mut(&mut self) -> impl Iterator<Item = &mut Spot> {
        std::iter::once(&mut self.from).chain(&mut self.to)
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.from)?;
        self.to.as_ref().map_or(Ok(()), |to| write!(f, ":{to}"))
    }
}

impl fmt::Display for Spot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(record) = &self.record {
            match record.contains([':', '[', ']']) || record.starts_with('\'') {
                true => write!(f, "'{}'", record.replace('\'', "''"))?,
                false => f.write_str(record)?,
            }
        }
        let column = self.column.as_ref();
        column.map_or(Ok(()), |column| write!(f, "[{column}]"))
    }
}

/// The first place, and what follows it.
fn first_spot(text: &str) -> Option<(Spot, &str)> {
    let text = text.trim();
    let (record, rest) = match text.strip_prefix('\'') {
        Some(quoted) => {
            let mut from = 0;
            let end = loop {
                let end = from + quoted[from..].find('\'')?;
                // Two of them stand for one.
                match quoted[end + 1..].starts_with('\'') {
                    true => from = end + 2,
                    false => break end,
                }
            };
            (quoted[..end].replace("''", "'"), &quoted[end + 1..])
        }
        None => {
            let end = text.find(['[', ']', ':']).unwrap_or(text.len());
            (text[..end].to_owned(), &text[end..])
        }
    };
    let record = Some(record.trim().to_owned()).filter(|record| !record.is_empty());
    let rest = rest.trim_start();
    let Some(inside) = rest.strip_prefix('[') else {
        record.as_ref()?;
        let column = None;
        return Some((Spot { record, column }, rest));
    };
    let (column, rest) = inside.split_once(']')?;
    if column.trim().is_empty() || column.contains('[') {
        return None;
    }
    let column = Some(column.trim().to_owned());
    Some((Spot { record, column }, rest.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_can_have_what_separates_names() {
        assert_eq!(columns("Buyer, Price"), Some(vec!["Buyer", "Price"]));
        assert_eq!(
            columns("[Price, net],Buyer , [Why]"),
            Some(vec!["Price, net", "Buyer", "Why"])
        );
        for wrong in ["", "Buyer,", "Buyer,,Price", "[Price, net", "[A] B", "A]"] {
            assert_eq!(columns(wrong), None, "{wrong}");
        }
        for right in [
            "C4",
            "C4:E4",
            "Alder",
            "O'Brien",
            "Alder[Price]",
            "[Price, net]",
            "[2027]:[2029]",
            "Alder[Jan] : Alder[Mar]",
            "'10:30'",
            "'Smith [UK]'[Price]",
            "'O''Brien: 2':Alder",
        ] {
            let target = Target::read(right).expect(right);
            assert_eq!(Target::read(&target.to_string()), Some(target), "{right}");
        }
        for wrong in [
            "",
            ":",
            "C4:",
            "''",
            "'10:30",
            "Alder[",
            "Alder[]",
            "Smith [UK] Ltd",
            "a:b:c",
        ] {
            assert_eq!(Target::read(wrong), None, "{wrong}");
        }
    }
}
