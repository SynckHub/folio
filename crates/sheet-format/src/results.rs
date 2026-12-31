//! The results that a workbook had when it was saved, beside its text.

use std::{
    collections::BTreeMap,
    fmt::{self, Write as _},
};

use serde::{
    Deserialize, Deserializer,
    de::{Error as _, IgnoredAny, MapAccess, Visitor},
};
use sha2::{Digest, Sha256};

use crate::{Cells, Input, area::column_name};

/// `results/<tab>.json`
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Results {
    /// When they were calculated, as RFC 3339 has it.
    pub calculated: String,
    /// The hash of the text that they are of.
    pub text: String,
    #[serde(deserialize_with = "sections")]
    pub sections: Vec<SectionResults>,
}

/// What the cells of a section showed that nobody typed. Empty ones are left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SectionResults {
    pub name: String,
    /// By row and column.
    pub cells: Vec<((u32, u32), Input)>,
}

/// What says that a text is the same.
pub fn hash_of(text: &str) -> String {
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        _ = write!(hash, "{byte:02x}");
    }
    hash
}

impl Results {
    /// `None` if they cannot be read. Then there is nothing to compare.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }

    /// Without spaces, because there can be many.
    pub fn write(&self) -> Vec<u8> {
        let string = |text: &str| serde_json::to_string(text).expect("a text");
        let mut json = format!(
            "{{\"calculated\":{},\"text\":{},\"sections\":{{",
            string(&self.calculated),
            string(&self.text)
        );
        for (index, section) in self.sections.iter().enumerate() {
            json += if index > 0 { ",\n" } else { "\n" };
            _ = write!(json, "{}:{{", string(&section.name));
            // Many cells one after the other are in few columns.
            let mut letters: BTreeMap<u32, String> = BTreeMap::new();
            for (index, ((row, column), value)) in section.cells.iter().enumerate() {
                if index > 0 {
                    json.push(',');
                }
                let letters = letters
                    .entry(*column)
                    .or_insert_with(|| column_name(*column));
                _ = write!(json, "\"{letters}{row}\":");
                match value {
                    Input::Number(number, _) => match *number as i64 {
                        whole if whole as f64 == *number && whole.abs() < 1 << 53 => {
                            _ = write!(json, "{whole}");
                        }
                        _ => _ = write!(json, "{number:?}"),
                    },
                    Input::Boolean(value) => _ = write!(json, "{value}"),
                    Input::Error(error) => {
                        _ = write!(json, "{{\"error\":{}}}", string(error));
                    }
                    Input::Text(text) | Input::Formula(text) => json += &string(text),
                    Input::Marked(marked) => json += &string(marked.text()),
                    Input::Empty => json += "null",
                }
            }
            json.push('}');
        }
        json += "\n}}\n";
        json.into_bytes()
    }
}

/// Reads an object as a list of what `entry` makes of each member.
fn members<'de, D, T, V>(from: D, entry: fn(String, V) -> Option<T>) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Members<T, V>(fn(String, V) -> Option<T>);
    impl<'de, T, V: Deserialize<'de>> Visitor<'de> for Members<T, V> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Vec<T>, A::Error> {
            let mut all = Vec::new();
            while let Some((name, value)) = map.next_entry()? {
                all.push((self.0)(name, value).ok_or_else(|| A::Error::custom("not a cell"))?);
            }
            Ok(all)
        }
    }
    from.deserialize_map(Members(entry))
}

fn sections<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<SectionResults>, D::Error> {
    struct OfCells(Vec<((u32, u32), Input)>);
    impl<'de> Deserialize<'de> for OfCells {
        fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
            let cell = |name: String, Value(value)| {
                let cell = Cells::parse(&name)?;
                Some(((cell.row, cell.column), value))
            };
            members(from, cell).map(Self)
        }
    }
    members(from, |name, OfCells(cells)| {
        Some(SectionResults { name, cells })
    })
}

struct Value(Input);

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Of;
        impl<'de> Visitor<'de> for Of {
            type Value = Input;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a result")
            }
            fn visit_bool<E>(self, value: bool) -> Result<Input, E> {
                Ok(Input::Boolean(value))
            }
            fn visit_i64<E>(self, value: i64) -> Result<Input, E> {
                Ok(Input::Number(value as f64, None))
            }
            fn visit_u64<E>(self, value: u64) -> Result<Input, E> {
                Ok(Input::Number(value as f64, None))
            }
            fn visit_f64<E>(self, value: f64) -> Result<Input, E> {
                Ok(Input::Number(value, None))
            }
            fn visit_str<E>(self, value: &str) -> Result<Input, E> {
                Ok(Input::Text(value.into()))
            }
            fn visit_unit<E>(self) -> Result<Input, E> {
                Ok(Input::Empty)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Input, A::Error> {
                let mut error = None;
                while let Some(name) = map.next_key::<String>()? {
                    if name == "error" {
                        error = Some(map.next_value()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                error
                    .map(Input::Error)
                    .ok_or_else(|| A::Error::missing_field("error"))
            }
        }
        from.deserialize_any(Of).map(Value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_read_as_they_are_written() {
        let number = |n| Input::Number(n, None);
        let cells = [
            number(50000.0),
            number(-0.1),
            number(1e300),
            number(2.5e-9),
            number(1.0 / 3.0),
            Input::Boolean(true),
            Input::Text("a \"b\"\n\\".into()),
            Input::Error("#DIV/0!".into()),
        ];
        let section = |name: &str| SectionResults {
            name: name.into(),
            cells: (1..)
                .map(|row| (row, 28))
                .zip(cells.iter().cloned())
                .collect(),
        };
        let results = Results {
            calculated: "2026-12-23T14:30:00+01:00".into(),
            text: hash_of("a"),
            sections: vec![section("Año 1"), section("B"), SectionResults::default()],
        };
        assert!(results.text.starts_with("ca978112ca1bbdcafac231b39a23dc4d"));
        let written = String::from_utf8(results.write()).unwrap();
        assert!(written.contains(r#""AB1":50000,"#), "{written}");
        assert!(written.contains(r##""AB8":{"error":"#DIV/0!"}"##));
        assert_eq!(Results::read(written.as_bytes()), Some(results));
        for wrong in [
            "",
            "[]",
            r#"{"calculated":"","text":"","sections":{"A":{"?":1}}}"#,
        ] {
            assert_eq!(Results::read(wrong.as_bytes()), None);
        }
    }
}
