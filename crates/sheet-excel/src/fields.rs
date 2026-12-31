//! The fields of the folio are names of the workbook in Excel. A note on each says what it is here,
//! so that it is a field again when the file comes back.

use folio_format::{FieldValue, Fields, entry_of, field_name};
use ironcalc_base::types::DefinedName;

const NOTE: &str = "Field of Folio: ";
/// Excel takes no longer note.
const LONGEST: usize = 255;

/// What the note on the name of a field says, or nothing where there is no room for it.
pub(crate) fn note_of(fields: &Fields, name: &str) -> String {
    let mut one = Fields::default();
    let Some(field) = fields.get(name) else {
        return String::new();
    };
    if one.set_field(name, field.clone()).is_err() {
        return String::new();
    }
    let entry = entry_of(name);
    let json = one.entries().find(|(there, _)| *there == entry);
    let json = json.map(|(_, json)| String::from_utf8_lossy(&json).into_owned());
    // A line break in a value is written with a sign.
    let json: String = json
        .iter()
        .flat_map(|json| json.lines().map(str::trim))
        .collect();
    let note = format!("{NOTE}{json}");
    if json.is_empty() || note.chars().count() > LONGEST {
        return String::new();
    }
    note
}

/// The field that the note on a name says, with the value that the name has now.
pub(crate) fn field_of(name: &DefinedName, fields: &mut Fields) -> Option<()> {
    let json = name.comment.strip_prefix(NOTE)?;
    if name.sheet_id.is_some() || !field_name(&name.name) || !name.name.contains('.') {
        return None;
    }
    let entry = entry_of(&name.name);
    let one = Fields::from_entries([(entry.as_str(), json.as_bytes())]).ok()?;
    let mut field = one.get(&name.name)?.clone();
    if field.formula().is_none() && field.source().is_none() {
        let value = constant(&name.formula)?;
        // One without a value is an empty cell there.
        if field.canonical().is_some() || !["", "0"].contains(&&*value) {
            field = FieldValue::from_input(field.kind().clone(), &value).ok()?;
        }
    }
    fields.set_field(&name.name, field).ok().map(drop)
}

/// The value that a formula writes, as a field has it.
fn constant(formula: &str) -> Option<String> {
    let formula = formula.trim().trim_start_matches('=');
    let numbers = |function: &str| -> Option<Vec<u32>> {
        let inside = formula.strip_prefix(function)?.strip_suffix(')')?;
        let numbers = inside.split(',').map(|number| number.trim().parse().ok());
        numbers
            .collect::<Option<Vec<_>>>()
            .filter(|numbers| numbers.len() == 3)
    };
    if let Some(date) = numbers("DATE(") {
        return Some(format!("{:04}-{:02}-{:02}", date[0], date[1], date[2]));
    }
    if let Some(time) = numbers("TIME(") {
        return Some(format!("{:02}:{:02}", time[0], time[1]));
    }
    if let Some(text) = formula.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        return Some(text.replace("\"\"", "\""));
    }
    let lower = formula.to_lowercase();
    let is_plain =
        lower.parse::<f64>().is_ok_and(f64::is_finite) || lower == "true" || lower == "false";
    is_plain.then_some(lower)
}
