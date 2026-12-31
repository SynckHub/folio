//! Values that an edit gives to the fields and to the page of a folio.

use folio_format::{
    Columns, Cover, Currency, FieldType, FieldValue, Fields, HouseStyle, LevelLook, Margins,
    Measure, NotePlace, NumberFormat, PageFont, Paper, TextColor, read_inputs,
};
use folio_package::FolioDocument;
use serde_json::Value;

use crate::parts::Result;

const INPUTS: &str = "\"inputs\" says in one text what a calculation is given, in order, each with its type: \"days: number, amount: money\". A name is lowercase letters, digits and `_`, and a type is number, money, percent or date";

/// Puts a value in a field, which keeps its type unless the change says another.
/// With `from` it gets a source in the sheets, and then its value from there.
/// Says whether the field is new, or `None` if it has that value already.
pub fn set(fields: &mut Fields, name: &str, to: &str, change: &Value) -> Result<Option<bool>> {
    let field = fields.get(name).cloned();
    let from = change["from"].as_str().map(str::trim);
    if from.is_some() && !change["to"].is_null() {
        return Err("give the field a value in `to`, or a source in `from`, not both".into());
    }
    if !change["inputs"].is_null() && !to.trim_start().starts_with('=') {
        return Err(
            "\"inputs\" go with a formula in `to`, such as \"= days * amount * 0.001\"".into(),
        );
    }
    let value = if let Some(found) = setting(name, to, fields) {
        if from.is_some() {
            return Err(format!(
                "`{name}` is a setting of the page, and has no source"
            ));
        }
        FieldValue::text(&found.map_err(|takes| format!("`{name}` is {takes}, not `{to}`"))?)
    } else {
        let given = change["type"].as_str();
        let kind = match given {
            Some(given) => kind(given, change, field.as_ref())?,
            None => field.as_ref().map(|f| f.kind().clone()).unwrap_or_default(),
        };
        if let Some(from) = from {
            // Its last value stays where there is one.
            let old = field.clone().filter(|field| field.formula().is_none());
            let value = match old {
                Some(old) if *old.kind() == kind => old,
                _ => FieldValue::from_input(kind, "").expect("every field can be empty"),
            };
            let from = Some(from).filter(|from| !from.is_empty());
            value
                .with_source(from)
                .expect("it has a name and no formula")
        } else if let Some(formula) = to.trim_start().strip_prefix('=') {
            let value = FieldValue::calculated(kind, formula.trim()).map_err(
                |_| "a calculated field needs a \"type\": \"number\", \"money\", \"percent\" or \"date\"",
            )?;
            let old = field.as_ref().map_or(&[][..], FieldValue::inputs);
            let inputs = match &change["inputs"] {
                Value::Null => Some(old.to_vec()),
                inputs => inputs.as_str().and_then(|inputs| read_inputs(inputs).ok()),
            };
            let value = inputs.and_then(|inputs| value.with_inputs(inputs).ok());
            value.ok_or(INPUTS)?
        } else {
            if let Some(formula) = field.as_ref().and_then(FieldValue::formula)
                && given.is_none()
            {
                return Err(format!(
                    "`{name}` is calculated, = {formula}: change what it reads, or give another formula"
                ));
            }
            if let Some(from) = field.as_ref().and_then(FieldValue::source)
                && given.is_none()
            {
                return Err(format!(
                    "`{name}` comes from the sheets, from `{from}`: change it there, or give it another `from`, or an empty one to give it values here"
                ));
            }
            let takes = kind.takes();
            FieldValue::from_input(kind, to)
                .map_err(|_| format!("`{name}` is {takes}, not `{to}`"))?
        }
    };
    if field.is_none() && !name.contains('.') && !is_setting(name) {
        return Err(format!(
            "`{name}` is no setting, and a field starts with the name of its file: `deal.{name}` is `{name}` in fields/deal.json"
        ));
    }
    let is_changed = fields.set_field(name, value).map_err(|_| {
        format!("`{name}` cannot be the name of a field: write lowercase letters, digits and `_`, with dots between words, such as `parties.buyer`")
    })?;
    Ok(is_changed.then_some(field.is_none() && !is_setting(name)))
}

fn kind(given: &str, change: &Value, field: Option<&FieldValue>) -> Result<FieldType> {
    let earlier = field.map(FieldValue::kind);
    Ok(match given {
        "text" => FieldType::Text,
        "number" => FieldType::Number,
        "percent" => FieldType::Percent,
        "date" => FieldType::Date,
        "time" => FieldType::Time,
        "yesno" => FieldType::YesNo,
        "money" => match (change["currency"].as_str(), earlier) {
            (Some(code), _) => FieldType::Money(
                Currency::new(code).ok_or_else(|| format!("`{code}` is not a currency"))?,
            ),
            (None, Some(money @ FieldType::Money(_))) => money.clone(),
            _ => return Err("money needs a \"currency\", such as \"GBP\"".into()),
        },
        "choice" => match (change["choices"].as_array(), earlier) {
            (Some(choices), _) => {
                let choices: Option<Vec<String>> = choices
                    .iter()
                    .map(|choice| choice.as_str().map(str::to_owned))
                    .collect();
                choices
                    .and_then(|choices| FieldType::choice(&choices))
                    .ok_or("\"choices\" are texts, none empty and no two the same")?
            }
            (None, Some(choice @ FieldType::Choice(_))) => choice.clone(),
            _ => return Err("a choice needs \"choices\", such as [\"Paid\", \"Sent\"]".into()),
        },
        _ => {
            return Err(format!(
                "`{given}` is not a type: it is \"text\", \"number\", \"money\", \"percent\", \"date\", \"time\", \"yesno\" or \"choice\""
            ));
        }
    })
}

/// The settings of the page that take any text.
const TEXTS: [&str; 5] = ["title", "language", "header", "footer", "watermark"];

fn is_setting(name: &str) -> bool {
    TEXTS.contains(&name) || setting(name, "", &Fields::default()).is_some()
}

/// Gives a document the pages that a change says.
pub fn set_pages(
    document: &mut FolioDocument,
    to: &Value,
    fields: &Fields,
) -> crate::parts::Result<()> {
    let to = to
        .as_object()
        .ok_or("`pages` is an object such as {\"orientation\": \"landscape\"}")?;
    let mut pages = document.pages();
    for (name, value) in to {
        let number = value.as_u64().map(|number| number.to_string());
        let value = number.as_deref().or(value.as_str());
        let value = value.unwrap_or_default().trim();
        let is_as_folio = value.is_empty();
        match name.as_str() {
            "paper" | "margins" => {
                let value = setting(name, value, fields).expect("a setting of the page");
                let value = value.map_err(|takes| format!("{name} takes {takes}"))?;
                match name.as_str() {
                    "paper" => pages.paper = Paper::read(&value, None),
                    _ => pages.margins = Margins::read(&value, None),
                }
            }
            "orientation" => {
                pages.landscape = match value {
                    "landscape" => true,
                    "portrait" | "" => false,
                    _ => return Err("orientation takes portrait or landscape".into()),
                }
            }
            "columns" => {
                let count = if is_as_folio { Ok(1) } else { value.parse() };
                pages.columns = count
                    .ok()
                    .and_then(|count: u8| Columns::try_from(count).ok())
                    .ok_or("columns takes 1, 2 or 3")?;
            }
            "notes" => {
                pages.notes = match value {
                    "end" => NotePlace::End,
                    "page" | "" => NotePlace::Page,
                    _ => {
                        return Err(
                            "notes takes page, for the foot of the page, or end, for the end of the document"
                                .into(),
                        );
                    }
                }
            }
            "cover" => document.set_cover(match value {
                "top" => Some(Cover::Top),
                "middle" => Some(Cover::Middle),
                "bottom" => Some(Cover::Bottom),
                _ if is_as_folio => None,
                _ => return Err("cover takes top, middle, bottom, or nothing for no cover".into()),
            }),
            _ => {
                return Err(
                    "`pages` has orientation, paper, margins, columns, notes and cover".into(),
                );
            }
        }
    }
    document.set_pages(pages);
    Ok(())
}

/// What to keep for a setting of the page, or what it takes. An empty one is as
/// if it was not there.
fn setting(name: &str, to: &str, fields: &Fields) -> Option<std::result::Result<String, String>> {
    let to = to.trim();
    let unit = Some(fields.length_unit());
    let one_of = |choices: &[&str]| {
        let chosen = choices.iter().find(|choice| **choice == to);
        chosen
            .map(|choice| choice.to_string())
            .ok_or_else(|| format!("one of {}", choices.join(", ")))
    };
    let number = |range: std::ops::RangeInclusive<f32>, nearest: fn(f32) -> Measure| {
        let value = to.parse::<f32>().ok().filter(|v| range.contains(v));
        let takes = || format!("a number from {} to {}", range.start(), range.end());
        value
            .map(|value| nearest(value).to_string())
            .ok_or_else(takes)
    };
    let points = |range| number(range, Measure::of_tenths);
    let found = match name {
        "paper" => Paper::read(to, unit)
            .map(|paper| paper.to_string())
            .ok_or("a4, letter, legal, a3, a5 or a size such as 17 cm x 24 cm".into()),
        "margins" => Margins::read(to, unit)
            .map(|margins| margins.to_string())
            .ok_or("normal, compact, wide or a length from 0.5 to 7 cm, such as 2.5 cm".into()),
        "font" | "heading_font" => PageFont::from_name(to)
            .map(|font| font.name().into())
            .ok_or("the name of a font, such as Arial or Helvetica Neue".into()),
        "font_color" | "heading_color" => TextColor::read(to).map(|color| color.to_string()).ok_or(
            "black, grey, red, orange, green, blue, purple or a code such as #1F4E79".into(),
        ),
        "font_size" => points(HouseStyle::SIZES),
        "line_spacing" => number(HouseStyle::LINE_SPACINGS, Measure::new),
        "paragraph_spacing" => points(HouseStyle::PARAGRAPH_SPACINGS),
        "list_spacing" => points(HouseStyle::PARAGRAPH_SPACINGS),
        "hyphenation" => one_of(&["none"]),
        "number_format" => one_of(&NumberFormat::CHOICES),
        name if LevelLook::is_field(name) => {
            LevelLook::whole(to).map(|look| look.to_string()).ok_or(
                "words such as size=20 color=accent bold=no align=center above=12 below=6".into(),
            )
        }
        "output" => one_of(&["paper", "screen"]),
        "sides" => one_of(&["one", "two"]),
        "print" => one_of(&["everything"]),
        "numbering" => one_of(&["legal", "decimal"]),
        "line_numbers" => one_of(&["written", "page", "document"]),
        "line_number_ink" => one_of(&["grey", "black"]),
        "line_number_size" => points(5. ..=12.),
        "line_number_step" => {
            number(1. ..=100., Measure::new).and_then(|step| match step.contains('.') {
                true => Err("a whole number from 1 to 100".into()),
                false => Ok(step),
            })
        }
        _ => return None,
    };
    Some(match to.is_empty() {
        true => Ok(String::new()),
        false => found,
    })
}
