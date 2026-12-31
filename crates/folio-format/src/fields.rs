use std::{borrow::Cow, collections::BTreeMap, fmt, ops::Range, sync::Arc};

use indexmap::IndexMap;
use serde::de::{Error, MapAccess, Visitor};
use serde_json::value::RawValue;

mod currency;
mod formula;
pub use formula::{
    Evaluation, FormulaError, FormulaResult, formula_for_sheets, formula_references, small_number,
};
mod dates;
mod length;
mod numbers;
pub use length::{Length, LengthUnit};
pub use {
    dates::{DateOrder, DateWords},
    numbers::NumberFormat,
};
mod page;
pub use page::{HouseStyle, LineCount, LineNumbers, PageFont, RunningLine, RunningText};
mod paper;
pub use paper::{Columns, Margins, NotePlace, OwnPages, Page, PageSetup, Paper, Side};
mod value;
pub use value::{Currency, FieldType, FieldValue, InputType, InvalidFieldValue, read_inputs};

use crate::inline::field_name;

/// The entry of a folio that has its settings.
pub const SETTINGS: &str = "settings.json";
/// Where the files of fields of a folio are.
const FOLDER: &str = "fields/";

/// The settings and the fields of a folio.
///
/// The name of a field starts with that of its file: `price.total` is `total` in
/// `fields/price.json`. A name without a file is a setting, in `settings.json`.
#[derive(Clone, Debug, Default)]
pub struct Fields {
    settings: File,
    files: BTreeMap<String, File>,
    /// What the settings say. The values are shown so.
    numbers: NumberFormat,
}

/// One JSON object, whose members nobody changed keep their bytes.
#[derive(Clone, Debug, Default)]
struct File {
    /// By their whole names, with that of the file.
    entries: IndexMap<String, FieldValue>,
    original: Option<Arc<Original>>,
}

#[derive(Debug)]
struct Original {
    bytes: Box<[u8]>,
    spans: Vec<Range<usize>>,
}

impl PartialEq for File {
    fn eq(&self, other: &Self) -> bool {
        self.entries.iter().eq(&other.entries)
    }
}

impl PartialEq for Fields {
    fn eq(&self, other: &Self) -> bool {
        self.settings == other.settings && self.files == other.files
    }
}

impl Eq for Fields {}

/// The file of a field, and its name in there. A setting has no file.
fn place(name: &str) -> (Option<&str>, &str) {
    match name.split_once('.') {
        Some((file, name)) => (Some(file), name),
        None => (None, name),
    }
}

/// The name of the file of fields that an entry of a folio is.
fn file_name(entry: &str) -> Option<&str> {
    let name = entry.strip_prefix(FOLDER)?.strip_suffix(".json")?;
    (field_name(name) && !name.contains('.')).then_some(name)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidFieldName;

impl fmt::Display for InvalidFieldName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid field name")
    }
}

impl std::error::Error for InvalidFieldName {}

#[derive(Debug)]
pub enum FieldsError {
    Json(serde_json::Error),
    ExpectedObject(serde_json::Error),
    DuplicateName {
        name: String,
        error: serde_json::Error,
    },
    InvalidValue {
        name: String,
        error: serde_json::Error,
    },
}

impl fmt::Display for FieldsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidValue { name, error } => write!(f, "field {name:?}: {error}"),
            Self::Json(error) | Self::ExpectedObject(error) | Self::DuplicateName { error, .. } => {
                error.fmt(f)
            }
        }
    }
}

impl std::error::Error for FieldsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error)
            | Self::ExpectedObject(error)
            | Self::DuplicateName { error, .. }
            | Self::InvalidValue { error, .. } => Some(error),
        }
    }
}

/// The whole name of a member of a file.
fn whole(file: Option<&str>, name: &str) -> String {
    file.map_or_else(|| name.to_owned(), |file| format!("{file}.{name}"))
}

impl File {
    /// Read unique JSON keys, keeping raw value spans for surgical edits.
    fn read(file: Option<&str>, bytes: &[u8]) -> Result<Self, FieldsError> {
        struct Object<'a>(&'a mut Option<String>);

        impl<'de> Visitor<'de> for Object<'_> {
            type Value = IndexMap<String, &'de RawValue>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object of fields")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = IndexMap::new();
                while let Some((key, raw)) = map.next_entry::<String, &RawValue>()? {
                    if entries.contains_key(&key) {
                        let error = A::Error::custom(format_args!("duplicate field name {key:?}"));
                        *self.0 = Some(key);
                        return Err(error);
                    }
                    entries.insert(key, raw);
                }
                Ok(entries)
            }
        }

        let mut json = serde_json::Deserializer::from_slice(bytes);
        let mut duplicate = None;
        let raw = serde::Deserializer::deserialize_map(&mut json, Object(&mut duplicate)).map_err(
            |error| match duplicate {
                Some(name) => FieldsError::DuplicateName { name, error },
                None if error.is_data() => FieldsError::ExpectedObject(error),
                None => FieldsError::Json(error),
            },
        )?;
        json.end().map_err(FieldsError::Json)?;
        let mut entries = IndexMap::with_capacity(raw.len());
        let mut spans = Vec::with_capacity(raw.len());
        for (key, raw) in raw {
            let raw = raw.get();
            let start = raw.as_ptr() as usize - bytes.as_ptr() as usize;
            spans.push(start..start + raw.len());
            let value = serde_json::from_str(raw).map_err(|error| FieldsError::InvalidValue {
                name: key.clone(),
                error,
            })?;
            entries.insert(whole(file, &key), value);
        }
        Ok(Self {
            entries,
            original: Some(Arc::new(Original {
                bytes: bytes.into(),
                spans,
            })),
        })
    }

    /// Bytes that nobody changed stay. Renames and removals write the ordered map with
    /// canonical indentation.
    fn to_json(&self, file: Option<&str>) -> Cow<'_, [u8]> {
        if let Some(original) = &self.original {
            return Cow::Borrowed(&original.bytes);
        }
        let start = file.map_or(0, |file| file.len() + 1);
        let members: IndexMap<&str, &FieldValue> = (self.entries.iter())
            .map(|(name, value)| (&name[start..], value))
            .collect();
        Cow::Owned(pretty(&members))
    }

    fn replace(&mut self, name: &str, value: FieldValue, numbers: NumberFormat) -> bool {
        if self.entries.get(name) == Some(&value) {
            return false;
        }
        if let Some((original, index)) = self.original.as_ref().zip(self.entries.get_index_of(name))
        {
            let entry = original.spans[index].clone();
            let previous = &self.entries[index];
            let (span, rendered) = if let Some((member, rendered)) = value.changed_member(previous)
            {
                let object: IndexMap<Cow<'_, str>, &RawValue> =
                    serde_json::from_slice(&original.bytes[entry]).expect("validated field");
                let raw = object[member].get();
                let start = raw.as_ptr() as usize - original.bytes.as_ptr() as usize;
                (start..start + raw.len(), rendered)
            } else {
                let rendered =
                    serde_json::to_string_pretty(&value).expect("field serializes to JSON");
                (entry, rendered.replace('\n', "\n  "))
            };
            let mut bytes = original.bytes.to_vec();
            let old_len = span.len();
            bytes.splice(span.clone(), rendered.bytes());
            let mut spans = original.spans.clone();
            spans[index].end = spans[index].end - old_len + rendered.len();
            for following in &mut spans[index + 1..] {
                following.start = following.start - old_len + rendered.len();
                following.end = following.end - old_len + rendered.len();
            }
            self.original = Some(Arc::new(Original {
                bytes: bytes.into_boxed_slice(),
                spans,
            }));
        } else if let Some(original) = &self.original {
            let open = original
                .bytes
                .iter()
                .position(|&byte| byte == b'{')
                .unwrap();
            let local = place(name).1;
            let key = serde_json::to_string(local).expect("field name serializes to JSON");
            let value = serde_json::to_string_pretty(&value).expect("field serializes to JSON");
            let value = value.replace('\n', "\n  ");
            let (at, prefix, suffix) = if let Some(last) = original.spans.last() {
                let leading = &original.bytes[open + 1..original.spans[0].start];
                let indent = leading
                    .iter()
                    .take_while(|byte| byte.is_ascii_whitespace())
                    .count();
                let whitespace = str::from_utf8(&leading[..indent]).unwrap();
                (last.end, format!(",{whitespace}"), "")
            } else {
                let newline = if original.bytes.windows(2).any(|bytes| bytes == b"\r\n") {
                    "\r\n"
                } else {
                    "\n"
                };
                let interior = &original.bytes[open + 1..];
                let closing = interior.iter().position(|&byte| byte == b'}').unwrap();
                let suffix = if interior[..closing].contains(&b'\n') {
                    ""
                } else {
                    newline
                };
                (open + 1, format!("{newline}  "), suffix)
            };
            let insertion = format!("{prefix}{key}: {value}{suffix}");
            let start = at + prefix.len() + key.len() + 2;
            let mut bytes = original.bytes.to_vec();
            bytes.splice(at..at, insertion.bytes());
            let mut spans = original.spans.clone();
            spans.push(start..start + value.len());
            self.original = Some(Arc::new(Original {
                bytes: bytes.into_boxed_slice(),
                spans,
            }));
        }
        self.entries.insert(name.to_owned(), value.shown(numbers));
        true
    }
}

fn pretty(members: &IndexMap<&str, &FieldValue>) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(members)
        .expect("an ordered map of fields always serializes to JSON");
    bytes.push(b'\n');
    bytes
}

/// The whole name of a member of an entry that has settings or fields.
pub fn field_of(entry: &str, member: &str) -> String {
    whole(file_name(entry), member)
}

/// The entry of a folio that a field or a setting is in.
pub fn entry_of(name: &str) -> String {
    match place(name).0 {
        Some(file) => format!("{FOLDER}{file}.json"),
        None => SETTINGS.to_owned(),
    }
}

impl Fields {
    /// Whether an entry of a folio has its settings or fields.
    pub fn is_entry(entry: &str) -> bool {
        entry == SETTINGS || file_name(entry).is_some()
    }

    /// Reads the entries of a folio that have settings and fields, and leaves the others.
    pub fn from_entries<'a>(
        entries: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    ) -> Result<Self, (String, FieldsError)> {
        let mut fields = Self::default();
        for (entry, bytes) in entries {
            let failed = |error| (entry.to_owned(), error);
            if entry == SETTINGS {
                fields.settings = File::read(None, bytes).map_err(failed)?;
            } else if let Some(name) = file_name(entry) {
                let file = File::read(Some(name), bytes).map_err(failed)?;
                fields.files.insert(name.to_owned(), file);
            }
        }
        fields.show_numbers();
        Ok(fields)
    }

    /// The entries of a folio that say all this.
    pub fn entries(&self) -> impl Iterator<Item = (String, Cow<'_, [u8]>)> {
        let files = self.files.iter();
        std::iter::once((SETTINGS.to_owned(), self.settings.to_json(None))).chain(
            files.map(|(name, file)| (format!("{FOLDER}{name}.json"), file.to_json(Some(name)))),
        )
    }

    /// Reads settings and fields of any files from one object, by their whole names.
    pub fn from_json(bytes: &[u8]) -> Result<Self, FieldsError> {
        let all = File::read(None, bytes)?;
        let mut fields = Self::default();
        for (name, value) in all.entries {
            let file = match place(&name).0 {
                Some(file) => fields.files.entry(file.to_owned()).or_default(),
                None => &mut fields.settings,
            };
            file.entries.insert(name, value);
        }
        fields.show_numbers();
        Ok(fields)
    }

    /// All of them in one object, by their whole names.
    pub fn to_json(&self) -> Vec<u8> {
        pretty(&self.iter().collect())
    }

    fn file_of(&self, name: &str) -> Option<&File> {
        match place(name).0 {
            Some(file) => self.files.get(file),
            None => Some(&self.settings),
        }
    }

    pub fn get(&self, name: &str) -> Option<&FieldValue> {
        self.file_of(name)?.entries.get(name)
    }

    /// A field with its name, which lives as long as they do.
    fn get_key_value(&self, name: &str) -> Option<(&str, &FieldValue)> {
        let (name, value) = self.file_of(name)?.entries.get_key_value(name)?;
        Some((name, value))
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(FieldValue::display)
    }

    /// The document's language tag, if one was specified.
    pub fn language(&self) -> Option<&str> {
        self.value("language")
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
    }

    /// How numbers are written: as the setting says, or as the language does.
    pub fn numbers(&self) -> NumberFormat {
        self.numbers
    }

    fn show_numbers(&mut self) {
        let numbers = NumberFormat::of(self.value("number_format"), self.language());
        if self.numbers != numbers {
            self.numbers = numbers;
            let files = std::iter::once(&mut self.settings).chain(self.files.values_mut());
            for value in files.flat_map(|file| file.entries.values_mut()) {
                value.show(numbers);
            }
        }
    }

    /// The settings, and then the fields, file by file.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &FieldValue)> {
        std::iter::once(&self.settings)
            .chain(self.files.values())
            .flat_map(|file| &file.entries)
            .map(|(key, value)| (key.as_str(), value))
    }

    /// The fields without the settings.
    pub fn of_files(&self) -> impl Iterator<Item = (&str, &FieldValue)> {
        self.iter().filter(|(name, _)| place(name).0.is_some())
    }

    pub fn invalid_names(&self) -> impl Iterator<Item = &str> {
        self.iter()
            .map(|(name, _)| name)
            .filter(|key| !field_name(key))
    }

    pub fn set(&mut self, name: &str, value: &str) -> Result<bool, InvalidFieldName> {
        self.set_field(name, FieldValue::text(value))
    }

    /// Takes the fields of others that it does not have, and says whether there were any.
    pub fn add(&mut self, others: &Fields) -> bool {
        let mut is_changed = false;
        for (name, field) in others.of_files() {
            is_changed |= self.get(name).is_none()
                && self
                    .set_field(name, field.clone())
                    .is_ok_and(|changed| changed);
        }
        is_changed
    }

    /// Replace a value in place or append a new key. Returns whether it changed.
    pub fn set_field(&mut self, name: &str, value: FieldValue) -> Result<bool, InvalidFieldName> {
        if !field_name(name) {
            return Err(InvalidFieldName);
        }
        Ok(self.replace_field(name, value))
    }

    fn replace_field(&mut self, name: &str, value: FieldValue) -> bool {
        let numbers = self.numbers;
        let file = match place(name).0 {
            Some(file) => self.files.entry(file.to_owned()).or_default(),
            None => &mut self.settings,
        };
        let is_changed = file.replace(name, value, numbers);
        self.show_numbers();
        is_changed
    }

    pub fn rename_formula_references(&mut self, mut renamed: impl FnMut(&str) -> Option<String>) {
        let changes: Vec<_> = self
            .iter()
            .filter_map(|(name, field)| {
                let formula = field.formula()?;
                let edits: Vec<_> = (field.references())
                    .filter_map(|(key, span)| Some((span, renamed(key)?)))
                    .collect();
                if edits.is_empty() {
                    return None;
                }
                let mut formula = formula.to_owned();
                for (span, name) in edits.into_iter().rev() {
                    formula.replace_range(span, &name);
                }
                Some((name.to_owned(), field.clone().with_formula(&formula)))
            })
            .collect();
        for (name, value) in changes {
            self.replace_field(&name, value);
        }
    }

    /// The fields whose value comes from a sheet, each with its source.
    pub fn sources(&self) -> impl Iterator<Item = (&str, &str)> {
        self.iter()
            .filter_map(|(name, field)| Some((name, field.source()?)))
    }

    /// Give sources another spelling. The value that each field has stays.
    pub fn rename_sources(&mut self, mut renamed: impl FnMut(&str) -> Option<String>) {
        self.change_sources(|source| Some(renamed(source).unwrap_or_else(|| source.to_owned())));
    }

    /// Leave every field that has a source as a plain one with its last value.
    pub fn remove_sources(&mut self) {
        self.change_sources(|_| None);
    }

    fn change_sources(&mut self, mut changed: impl FnMut(&str) -> Option<String>) {
        let sources: Vec<_> = self
            .sources()
            .map(|(name, source)| (name.to_owned(), changed(source)))
            .collect();
        for (name, source) in sources {
            // One without a name is no source, so the old one stays.
            if let Ok(value) = self
                .get(&name)
                .cloned()
                .unwrap_or_default()
                .with_source(source.as_deref())
            {
                self.replace_field(&name, value);
            }
        }
    }

    /// The entry of the folio that a field is in, and where its value is there.
    pub fn entry_span(&self, name: &str) -> Option<(String, Range<usize>)> {
        let file = self.file_of(name)?;
        let index = file.entries.get_index_of(name)?;
        let span = file.original.as_ref()?.spans[index].clone();
        Some((entry_of(name), span))
    }

    /// Rename fields, which can take them to another file. The caller validates collisions first.
    pub fn rename_keys(&mut self, mut renamed: impl FnMut(&str) -> Option<String>) {
        let names: Vec<(String, String)> = (self.iter())
            .filter_map(|(old, _)| Some((old.to_owned(), renamed(old)?)))
            .filter(|(old, new)| old != new)
            .collect();
        let (mut moved, mut left) = (Vec::new(), Vec::new());
        for (old, new) in names {
            let file = self.file_mut(&old);
            let index = file.entries.get_index_of(&old).expect("it was there");
            file.original = None;
            if place(&old).0 == place(&new).0 {
                file.entries.replace_index(index, new).expect("a free name");
            } else if let Some((_, value)) = file.entries.shift_remove_index(index) {
                moved.push((new, value));
                left.extend(place(&old).0.map(str::to_owned));
            }
        }
        for (name, value) in moved {
            self.replace_field(&name, value);
        }
        // A file that all its fields left goes with them.
        for old in left {
            if self.files.get(&old).is_some_and(|f| f.entries.is_empty()) {
                self.files.remove(&old);
            }
        }
        self.show_numbers();
    }

    pub fn remove(&mut self, name: &str) -> bool {
        if self.get(name).is_none() {
            return false;
        }
        let file = self.file_mut(name);
        file.entries.shift_remove(name);
        file.original = None;
        self.show_numbers();
        true
    }

    fn file_mut(&mut self, name: &str) -> &mut File {
        match place(name).0 {
            Some(file) => self.files.entry(file.to_owned()).or_default(),
            None => &mut self.settings,
        }
    }

    /// The names of the files of fields.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Adds a file without fields. Says whether it is new.
    pub fn add_file(&mut self, name: &str) -> Result<bool, InvalidFieldName> {
        if !field_name(name) || name.contains('.') {
            return Err(InvalidFieldName);
        }
        let is_new = !self.files.contains_key(name);
        self.files.entry(name.to_owned()).or_default();
        Ok(is_new)
    }

    /// Takes a file away with its fields.
    pub fn remove_file(&mut self, name: &str) -> bool {
        self.files.remove(name).is_some()
    }

    /// Gives a file another name, which is that of its fields too. Its bytes stay.
    pub fn rename_file(&mut self, old: &str, new: &str) -> Result<bool, InvalidFieldName> {
        if !field_name(new) || new.contains('.') || self.files.contains_key(new) {
            return Err(InvalidFieldName);
        }
        let Some(file) = self.files.remove(old) else {
            return Ok(false);
        };
        let entries = file.entries.into_iter();
        let entries = entries.map(|(name, value)| (whole(Some(new), place(&name).1), value));
        let entries = entries.collect();
        self.files.insert(new.to_owned(), File { entries, ..file });
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One file, of the names without a dot.
    pub(super) fn read(bytes: impl AsRef<[u8]>) -> Result<Fields, FieldsError> {
        Fields::from_entries([(SETTINGS, bytes.as_ref())]).map_err(|(_, error)| error)
    }

    pub(super) fn one(fields: &Fields) -> Vec<u8> {
        fields.settings.to_json(None).into_owned()
    }

    #[test]
    fn each_file_has_its_fields_and_keeps_its_bytes() {
        let price = br#"{ "total":{"type":"number","value":"5"}, "tax":{"type":"number","formula":"price.total * 2"} }"#;
        let entries: [(&str, &[u8]); 4] = [
            (SETTINGS, b"{\"language\":\"es\"}"),
            ("fields/price.json", price),
            ("fields/parties.json", b"{\"buyer.name\":\"Ana\"}"),
            ("text.fdoc", b"not of these"),
        ];
        let mut fields = Fields::from_entries(entries).unwrap();
        assert_eq!(fields.language(), Some("es"));
        assert_eq!(fields.value("parties.buyer.name"), Some("Ana"));
        assert_eq!(fields.files().collect::<Vec<_>>(), ["parties", "price"]);
        fields.set("parties.seller", "Luis").unwrap();
        fields.set("terms.law", "Spain").unwrap();
        let text = |fields: &Fields| -> Vec<(String, String)> {
            let text = |bytes: Cow<[u8]>| String::from_utf8(bytes.into_owned()).unwrap();
            (fields.entries().map(|(name, bytes)| (name, text(bytes)))).collect()
        };
        let now = text(&fields);
        assert_eq!(now[1].1, r#"{"buyer.name":"Ana","seller": "Luis"}"#);
        assert_eq!(
            now[2],
            (
                "fields/price.json".into(),
                str::from_utf8(price).unwrap().into()
            )
        );
        assert_eq!(
            now[3],
            (
                "fields/terms.json".into(),
                "{\n  \"law\": \"Spain\"\n}\n".into()
            )
        );
        // The whole names go from one file to another, and through one object.
        assert_eq!(Fields::from_json(&fields.to_json()).unwrap(), fields);
        assert_eq!(
            fields.rename_file("price", "parties"),
            Err(InvalidFieldName)
        );
        assert_eq!(fields.rename_file("parties", "people"), Ok(true));
        assert_eq!(fields.value("people.seller"), Some("Luis"));
        assert_eq!(text(&fields)[1].1, now[1].1);
        fields.rename_keys(|name| (name == "people.seller").then(|| "terms.seller".into()));
        assert_eq!(fields.value("terms.seller"), Some("Luis"));
        assert_eq!(fields.get("people.seller"), None);
    }

    #[test]
    fn fields_json_preserves_order_and_original_bytes_until_changed() {
        let bytes = b"{ \"z\":\"\\u00e9\",\r\n \"a\":\"\" }";
        let mut fields = read(bytes).unwrap();
        assert_eq!(
            fields
                .iter()
                .map(|(key, value)| (key, value.canonical()))
                .collect::<Vec<_>>(),
            [("z", Some("é")), ("a", None)]
        );
        assert_eq!(fields.value("z"), Some("é"));
        assert_eq!(fields.value("a"), None);
        assert_eq!(fields.value("missing"), None);
        assert_eq!(fields.set("z", "é"), Ok(false));
        assert_eq!(one(&fields).as_slice(), bytes);
        assert_eq!(fields.set("a", "Café"), Ok(true));
        assert_eq!(
            one(&fields).as_slice(),
            b"{ \"z\":\"\\u00e9\",\r\n \"a\":\"Caf\xc3\xa9\" }"
        );
        assert_eq!(fields.set("new_key_2", "\n"), Ok(true));
        assert_eq!(
            one(&fields).as_slice(),
            b"{ \"z\":\"\\u00e9\",\r\n \"a\":\"Caf\xc3\xa9\", \"new_key_2\": \"\\n\" }"
        );
    }

    #[test]
    fn fields_json_rejects_malformed_and_non_string_data() {
        for invalid in [
            "[]",
            "null",
            r#"{"buyer":1}"#,
            r#"{"buyer":null}"#,
            r#"{"buyer":{}}"#,
            r#"{"buyer":"a","buyer":"b"}"#,
            r#"{"buyer":"a"}{}"#,
            r#"{"buyer":"a",}"#,
        ] {
            assert!(read(invalid.as_bytes()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn invalid_field_names_are_retained_for_check_but_cannot_be_set() {
        let bytes = br#"{"Bad key":"value","good_key_2_":"ok","":"empty key"}"#;
        let mut fields = read(bytes).unwrap();
        assert_eq!(fields.invalid_names().collect::<Vec<_>>(), ["Bad key", ""]);
        assert_eq!(fields.set("Bad key", "edited"), Err(InvalidFieldName));
        assert_eq!(one(&fields).as_slice(), bytes);
    }
}

#[cfg(test)]
mod typed_tests {
    use super::{
        tests::{one, read},
        *,
    };
    use crate::field_name;

    #[test]
    fn typed_fields_round_trip_and_display() {
        let bytes = br#"{
  "company_number": "00000000",
  "company_shares": { "type": "number", "value": "1000" },
  "sale_price": { "type": "money", "currency": "GBP", "value": "450000.00" },
  "sale_alt_price": { "type": "money", "currency": "BHD", "value": "-1234.125" },
  "sale_date": { "type": "date", "value": "2027-04-15" },
  "sale_approved": { "type": "yesno", "value": true },
  "sale_rejected": { "type": "yesno", "value": false },
  "sale_rate": { "type": "percent", "value": "0.0750" },
  "sale_time": { "type": "time", "value": "14:30" },
  "sale_status": { "type": "choice", "choices": ["Paid", "Sent"], "value": "Sent" },
  "sale_unknown_date": { "type": "date" },
  "sale_unknown_price": { "type": "money", "currency": "JPY" },
  "sale_unknown_number": { "type": "number" },
  "sale_unknown_answer": { "type": "yesno" },
  "sale_unknown_text": ""
}
"#;
        let fields = read(bytes).unwrap();
        assert_eq!(one(&fields), &bytes[..]);
        let displayed: Vec<_> = fields.iter().map(|(_, field)| field.display()).collect();
        assert_eq!(
            displayed,
            [
                Some("00000000"),
                Some("1,000"),
                Some("£450,000.00"),
                Some("-BHD 1,234.125"),
                Some("15 April 2027"),
                Some("Yes"),
                Some("No"),
                Some("7.50%"),
                Some("14:30"),
                Some("Sent"),
                None,
                None,
                None,
                None,
                None,
            ]
        );
        let mut written = Fields::default();
        for (name, field) in fields.iter() {
            assert_eq!(written.set_field(name, field.clone()), Ok(true));
        }
        let json = written.to_json();
        assert!(json.starts_with(b"{\n  \"company_number\": \"00000000\",\n"));
        assert!(json.ends_with(b"\n}\n"));
        assert_eq!(fields, read(&json).unwrap());
    }

    #[test]
    fn typed_value_edit_changes_only_its_bytes() {
        let original = br#"{ "a":"\u00e9", "sale_date" : {"type":"date","value":"2027-04-15"}, "\u007a":"Other" }"#;
        let mut fields = read(original).unwrap();
        let value = FieldValue::from_input(FieldType::Date, "16/04/2027").unwrap();
        assert_eq!(fields.set_field("sale_date", value), Ok(true));
        assert_eq!(
            one(&fields).as_slice(),
            b"{ \"a\":\"\\u00e9\", \"sale_date\" : {\n    \"type\": \"date\",\n    \"value\": \"2027-04-16\"\n  }, \"\\u007a\":\"Other\" }"
        );
        assert_eq!(fields.set("z", "Changed"), Ok(true));
        assert!(one(&fields).ends_with(br#", "\u007a":"Changed" }"#));
        assert_eq!(read(fields.to_json()).unwrap(), fields);
    }

    #[test]
    fn a_value_from_a_sheet_changes_only_its_bytes() {
        let original = br#"{
 "price": {"from" : "Calculation!Pr\u0069ce","type":"money", "currency":"GBP","value": "450000.00" },
 "buyer": { "type":"text","from":"Terms!Buyer", "value":"Acme" },
 "ready": {"type":"yesno","from":"Terms!Ready","value":true},
 "date": {"type":"date","from":"Terms!Date"}
}"#;
        let text = |fields: &Fields| String::from_utf8(one(fields)).unwrap();
        let mut expected = std::str::from_utf8(original).unwrap().to_owned();
        let mut fields = read(original).unwrap();
        assert_eq!(
            fields.sources().collect::<Vec<_>>(),
            [
                ("price", "Calculation!Price"),
                ("buyer", "Terms!Buyer"),
                ("ready", "Terms!Ready"),
                ("date", "Terms!Date"),
            ]
        );
        assert_eq!(fields.value("price"), Some("£450,000.00"));
        assert_eq!(fields.value("date"), None);

        let gbp = FieldType::Money(Currency::new("GBP").unwrap());
        for (name, value, old, new) in [
            (
                "price",
                FieldValue::from_input(gbp, "9.5").unwrap(),
                "450000.00",
                "9.50",
            ),
            ("buyer", FieldValue::text("\"A\""), "Acme", r#"\"A\""#),
            ("ready", FieldValue::yes_no(Some(false)), "true", "false"),
        ] {
            let source = fields.get(name).unwrap().source().map(str::to_owned);
            let value = value.with_source(source.as_deref()).unwrap();
            assert_eq!(fields.set_field(name, value.clone()), Ok(true));
            assert_eq!(fields.set_field(name, value), Ok(false));
            expected = expected.replacen(old, new, 1);
            assert_eq!(text(&fields), expected);
        }
        fields.rename_sources(|source| {
            source
                .strip_prefix("Calculation!")
                .map(|name| format!("'The sum'!{name}"))
        });
        expected = expected.replacen("Calculation!Pr\\u0069ce", "'The sum'!Price", 1);
        assert_eq!(text(&fields), expected);
        assert_eq!(read(fields.to_json()).unwrap(), fields);

        let date = FieldValue::from_input(FieldType::Date, "2027-04-15").unwrap();
        let date = date.with_source(Some("Terms!Date")).unwrap();
        assert_eq!(fields.set_field("date", date), Ok(true));
        assert!(text(&fields).ends_with(
            "\"date\": {\n    \"type\": \"date\",\n    \"from\": \"Terms!Date\",\n    \"value\": \"2027-04-15\"\n  }\n}"
        ));

        fields.remove_sources();
        assert_eq!(fields.sources().count(), 0);
        let plain = read(fields.to_json()).unwrap();
        assert_eq!(plain, fields);
        assert_eq!(plain.value("price"), Some("£9.50"));
        assert_eq!(plain.value("buyer"), Some("\"A\""));
        assert!(text(&plain).contains(r#""buyer": "\"A\"""#));
    }

    #[test]
    fn a_source_has_a_name_and_no_formula() {
        for invalid in [
            r#"{"type":"text","from":"","value":"a"}"#,
            r#"{"type":"number","from":null}"#,
            r#"{"type":"number","from":"Sum!Total","formula":"1"}"#,
            r#"{"type":"yesno","from":"Terms!Ready","value":"true"}"#,
            r#"{"type":"text","from":"Terms!Ready","value":true}"#,
            r#"{"type":"text","from":"Terms!Ready","currency":"GBP"}"#,
        ] {
            let input = format!("{{\"field\":{invalid}}}");
            assert!(read(input.as_bytes()).is_err(), "{invalid}");
        }
        assert!(FieldValue::text("a").with_source(Some("")).is_err());
        let formula = FieldValue::calculated(FieldType::Number, "1").unwrap();
        assert!(formula.with_source(Some("Sum!Total")).is_err());
        let text = FieldValue::text("12")
            .with_source(Some("Sum!Total"))
            .unwrap();
        assert_eq!(
            text.convert(FieldType::Number, NumberFormat::ENGLISH)
                .unwrap()
                .source(),
            Some("Sum!Total")
        );
    }

    #[test]
    fn rejects_noncanonical_stored_values_without_coercion() {
        for invalid in [
            r#"{"type":"unknown"}"#,
            r#"{"type":"text","value":"a"}"#,
            r#"{"type":"date","value":null}"#,
            r#"{"type":"date","value":"2027-2-1"}"#,
            r#"{"type":"date","value":"2027-02-29"}"#,
            r#"{"type":"date","value":"2027-04-15","label":"A"}"#,
            r#"{"type":"date","value":"2027-04-15","value":"2027-04-16"}"#,
            r#"{"type":"number","value":1000}"#,
            r#"{"type":"number","value":"1,000"}"#,
            r#"{"type":"number","value":"1e3"}"#,
            r#"{"type":"number","value":"01"}"#,
            r#"{"type":"money","value":"1000.00"}"#,
            r#"{"type":"money","currency":"GBP","value":"1000.0"}"#,
            r#"{"type":"money","currency":"JPY","value":"1000.00"}"#,
            r#"{"type":"money","currency":"XXX"}"#,
            r#"{"type":"money","currency":"ZZZ"}"#,
            r#"{"type":"yesno","value":"true"}"#,
            r#"{"type":"percent","value":"7.5%"}"#,
            r#"{"type":"time","value":"9:05"}"#,
            r#"{"type":"choice","value":"Paid"}"#,
            r#"{"type":"choice","choices":["Paid","Paid"]}"#,
            r#"{"type":"choice","choices":["Paid"],"value":"Sent"}"#,
            r#"{"type":"text","choices":["Paid"]}"#,
        ] {
            let input = format!("{{\"field\":{invalid}}}");
            assert!(read(input.as_bytes()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn editor_input_canonicalizes_exactly_and_rejects_bad_values() {
        let gbp = FieldType::Money(Currency::new("GBP").unwrap());
        let status = FieldType::choice(&["Paid".into(), "Sent".into()]).unwrap();
        for (kind, input, expected) in [
            (gbp.clone(), "450000", "450000.00"),
            (gbp.clone(), "450,000.00", "450000.00"),
            (gbp.clone(), "£450,000", "450000.00"),
            (gbp.clone(), "-GBP 450,000", "-450000.00"),
            (FieldType::Number, "001,000.50", "1000.50"),
            (FieldType::Date, "15 April 2027", "2027-04-15"),
            (FieldType::Date, "15/04/2027", "2027-04-15"),
            (FieldType::Date, "2027-04-15", "2027-04-15"),
            (FieldType::YesNo, "No", "false"),
            (FieldType::Percent, "7.5%", "0.075"),
            (FieldType::Percent, "0.075", "0.075"),
            (FieldType::Percent, "-1,250%", "-12.50"),
            (FieldType::Percent, "0.50%", "0.0050"),
            (FieldType::Time, "9:05", "09:05"),
            (FieldType::Time, "2:30 pm", "14:30"),
            (FieldType::Time, "14:30:15", "14:30:15"),
            (status.clone(), "paid", "Paid"),
        ] {
            assert_eq!(
                FieldValue::from_input(kind, input).unwrap().canonical(),
                Some(expected)
            );
        }
        for (kind, input) in [
            (gbp.clone(), "€45"),
            (gbp.clone(), "4,50,000"),
            (gbp.clone(), "0.001"),
            (gbp.clone(), "-£-12"),
            (FieldType::Date, "04/15/2027"),
            (FieldType::Number, "1e9"),
            (FieldType::Number, "1, 200"),
            (FieldType::Time, "25:00"),
            (status, "Late"),
        ] {
            assert_eq!(FieldValue::from_input(kind, input), Err(InvalidFieldValue));
        }
        let amount = FieldValue::from_input(FieldType::Number, "1000.000").unwrap();
        assert_eq!(
            amount
                .convert(gbp.clone(), NumberFormat::ENGLISH)
                .unwrap()
                .display(),
            Some("£1,000.00")
        );
        let precise = FieldValue::from_input(FieldType::Number, "1000.001").unwrap();
        assert_eq!(
            precise.convert(gbp, NumberFormat::ENGLISH),
            Err(InvalidFieldValue)
        );
    }

    #[test]
    fn numbers_look_as_the_settings_say_and_are_saved_as_they_were() {
        let bytes =
            br#"{"price":{"type":"money","currency":"EUR","value":"2648.01"},"language":"es-ES"}"#;
        let mut fields = read(bytes).unwrap();
        let shown = |fields: &Fields| {
            let total = Evaluation::new(fields).inline("price * 2");
            (fields.value("price").unwrap().to_owned(), total)
        };
        let both = |price: &str, total: &str| (price.into(), FormulaResult::Filled(total.into()));
        let spanish = both("2.648,01\u{a0}€", "5.296,02\u{a0}€");
        assert_eq!(shown(&fields), spanish);
        assert_eq!(&*one(&fields), bytes);
        fields.set("number_format", "1,234.56").unwrap();
        assert_eq!(shown(&fields), both("€2,648.01", "€5,296.02"));
        fields.set("number_format", "").unwrap();
        assert_eq!(shown(&fields), spanish);
        let euro = fields.get("price").unwrap().kind().clone();
        let typed = |text| FieldValue::from_typed(euro.clone(), text, fields.numbers());
        for text in ["2.648,01 €", "€2.648,01", "2648,01", "2648.01"] {
            assert_eq!(typed(text).unwrap().canonical(), Some("2648.01"), "{text}");
        }
        assert_eq!(typed("1.200").unwrap().canonical(), Some("1200.00"));
        for text in ["7,5", "7,5 %"] {
            let rate = FieldValue::from_typed(FieldType::Percent, text, fields.numbers());
            let rate = rate.unwrap();
            assert_eq!(rate.canonical(), Some("0.075"));
            assert_eq!(rate.display(), Some("7,5%"));
        }
    }

    #[test]
    fn every_name_segment_starts_with_a_letter() {
        for valid in ["a", "company_name", "a0.b_1.c_"] {
            assert!(field_name(valid));
        }
        for invalid in [
            "", "A", "á", "1a", "_a", "a.b-c", ".a", "a.", "a..b", "a.2b", "a._b",
        ] {
            assert!(!field_name(invalid), "{invalid}");
        }
    }

    #[test]
    fn what_is_typed_for_a_new_field_gives_its_type() {
        let guessed = |text| {
            let value = FieldValue::guessed(text, NumberFormat::ENGLISH);
            (value.kind().clone(), value.canonical().map(str::to_owned))
        };
        let money = |code| FieldType::Money(Currency::new(code).unwrap());
        for (text, kind, canonical) in [
            ("\u{a3}1,200", money("GBP"), "1200.00"),
            ("1,200.5", FieldType::Number, "1200.5"),
            ("-3", FieldType::Number, "-3"),
            ("0.5", FieldType::Number, "0.5"),
            ("0", FieldType::Number, "0"),
            ("7.5%", FieldType::Percent, "0.075"),
            ("15/04/2027", FieldType::Date, "2027-04-15"),
            ("14:30", FieldType::Time, "14:30"),
            ("yes", FieldType::YesNo, "true"),
            ("08001", FieldType::Text, "08001"),
            ("+34 600 100 200", FieldType::Text, "+34 600 100 200"),
            ("Acme $ Ltd", FieldType::Text, "Acme $ Ltd"),
        ] {
            assert_eq!(guessed(text), (kind, Some(canonical.to_owned())), "{text}");
        }
        assert_eq!(guessed(" "), (FieldType::Text, None));
    }
}
