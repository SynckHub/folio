use std::{fmt, ops::Range};

use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{NumberFormat, currency::minor_units, formula_references};
use crate::field_name;

/// A currency by its code, such as `GBP`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Currency([u8; 3]);

impl Currency {
    pub fn new(code: &str) -> Option<Self> {
        minor_units(code)?;
        code.as_bytes().try_into().ok().map(Self)
    }

    pub fn code(&self) -> &str {
        std::str::from_utf8(&self.0).expect("a code has only letters")
    }

    /// How many decimals its smallest unit has.
    pub fn digits(&self) -> usize {
        minor_units(self.code()).expect("validated currency")
    }

    pub fn symbol(&self) -> Option<&'static str> {
        let mut signs = SIGNS.iter();
        let own = signs.find(|(code, _)| *code == self.code());
        own.map(|(_, sign)| *sign)
    }

    /// The one whose sign is in a text. `A$5` is not `$5`.
    pub fn shown_in(text: &str) -> Option<Self> {
        let signs = SIGNS.iter().filter(|(_, sign)| text.contains(sign));
        let (code, _) = signs.max_by_key(|(_, sign)| sign.len())?;
        Self::new(code)
    }
}

const SIGNS: [(&str, &str); 12] = [
    ("AUD", "A$"),
    ("BRL", "R$"),
    ("CAD", "C$"),
    ("CNY", "CN¥"),
    ("EUR", "€"),
    ("GBP", "£"),
    ("HKD", "HK$"),
    ("INR", "₹"),
    ("JPY", "¥"),
    ("KRW", "₩"),
    ("NZD", "NZ$"),
    ("USD", "$"),
];

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum FieldType {
    #[default]
    Text,
    Number,
    Money(Currency),
    /// `0.075` is 7.5%.
    Percent,
    Date,
    Time,
    YesNo,
    /// One of these.
    Choice(Vec<String>),
}

impl FieldType {
    /// What its values can be, for an agent that gave another one.
    pub fn takes(&self) -> String {
        match self {
            Self::Text => "text".into(),
            Self::Number => "a number, such as 1250.5".into(),
            Self::Money(_) => "an amount, such as 1250.50".into(),
            Self::Percent => "a percentage, such as 7.5%".into(),
            Self::Date => "a date, such as 2027-04-15".into(),
            Self::Time => "a time, such as 14:30".into(),
            Self::YesNo => "yes or no".into(),
            Self::Choice(choices) => format!("one of these: {}", choices.join(", ")),
        }
    }

    /// Whether a formula can give its value.
    pub fn is_calculable(&self) -> bool {
        matches!(
            self,
            Self::Number | Self::Money(_) | Self::Percent | Self::Date
        )
    }

    /// A list to choose from, if its choices can be told apart.
    pub fn choice(choices: &[String]) -> Option<Self> {
        let is_one = |(index, choice): (usize, &String)| {
            !choice.is_empty() && choice.trim() == choice && !choices[..index].contains(choice)
        };
        let is_list = !choices.is_empty() && choices.iter().enumerate().all(is_one);
        is_list.then(|| Self::Choice(choices.to_vec()))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidFieldValue;

impl fmt::Display for InvalidFieldValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid field value")
    }
}

impl std::error::Error for InvalidFieldValue {}

#[derive(Clone, Debug, Default)]
pub struct FieldValue {
    kind: FieldType,
    canonical: Option<String>,
    display: Option<String>,
    formula: Option<String>,
    inputs: Vec<(String, InputType)>,
    source: Option<String>,
}

/// What a calculation takes for one of its inputs.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InputType {
    Number,
    /// An amount in any currency.
    Money,
    /// The number `0.075` for 7.5%.
    Percent,
    Date,
}

impl InputType {
    pub const ALL: [Self; 4] = [Self::Number, Self::Money, Self::Percent, Self::Date];

    pub fn name(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Money => "money",
            Self::Percent => "percent",
            Self::Date => "date",
        }
    }
}

/// Reads `days: number, amount: money`, as [`FieldValue::written_inputs`] writes it. Whether
/// the names can be those of inputs is not checked here.
pub fn read_inputs(text: &str) -> Result<Vec<(String, InputType)>, InvalidFieldValue> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let inputs = text.split(',').map(|input| {
        let (name, kind) = input.split_once(':').ok_or(InvalidFieldValue)?;
        let kind = kind.trim();
        let kind = InputType::ALL
            .into_iter()
            .find(|there| there.name() == kind);
        Ok((name.trim().to_owned(), kind.ok_or(InvalidFieldValue)?))
    });
    inputs.collect()
}

/// How it is shown says nothing about the value.
impl PartialEq for FieldValue {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.canonical == other.canonical
            && self.formula == other.formula
            && self.inputs == other.inputs
            && self.source == other.source
    }
}

impl Eq for FieldValue {}

impl FieldValue {
    pub fn text(value: &str) -> Self {
        Self::new(
            FieldType::Text,
            (!value.is_empty()).then(|| value.to_owned()),
        )
    }

    pub fn unfilled(kind: FieldType) -> Self {
        Self::new(kind, None)
    }

    pub fn yes_no(value: Option<bool>) -> Self {
        Self::new(FieldType::YesNo, value.map(|value| value.to_string()))
    }

    pub fn calculated(kind: FieldType, expression: &str) -> Result<Self, InvalidFieldValue> {
        if !kind.is_calculable() {
            return Err(InvalidFieldValue);
        }
        let mut field = Self::unfilled(kind);
        field.formula = Some(expression.to_owned());
        Ok(field)
    }

    pub fn formula(&self) -> Option<&str> {
        self.formula.as_deref()
    }

    /// The same field with another formula.
    pub(super) fn with_formula(mut self, expression: &str) -> Self {
        self.formula = Some(expression.to_owned());
        self
    }

    /// What has to be given to a calculation, in order: it is used as `price.penalty(30, 500)`.
    /// A field that has one value has none.
    pub fn inputs(&self) -> &[(String, InputType)] {
        &self.inputs
    }

    pub fn with_inputs(
        mut self,
        inputs: Vec<(String, InputType)>,
    ) -> Result<Self, InvalidFieldValue> {
        let is_name = |(index, (name, _)): (usize, &(String, InputType))| {
            let is_new = inputs[..index].iter().all(|(there, _)| there != name);
            field_name(name) && !name.contains('.') && is_new
        };
        let is_valid = inputs.iter().enumerate().all(is_name);
        if !is_valid || !inputs.is_empty() && self.formula.is_none() {
            return Err(InvalidFieldValue);
        }
        self.inputs = inputs;
        Ok(self)
    }

    /// `days: number, amount: money`.
    pub fn written_inputs(&self) -> String {
        let inputs = self.inputs.iter();
        let inputs = inputs.map(|(name, kind)| format!("{name}: {}", kind.name()));
        inputs.collect::<Vec<_>>().join(", ")
    }

    /// `(days, amount) = days * amount * 0.001`, for a calculation with inputs.
    pub fn outline(&self) -> Option<String> {
        let formula = self.formula().filter(|_| !self.inputs.is_empty())?;
        let names: Vec<&str> = self.inputs.iter().map(|(name, _)| name.as_str()).collect();
        Some(format!("({}) = {formula}", names.join(", ")))
    }

    /// The fields that the formula uses, with their places in it.
    pub fn references(&self) -> impl Iterator<Item = (&str, Range<usize>)> {
        let formula = self.formula().unwrap_or_default();
        formula_references(formula)
            .filter(|(name, _)| self.inputs.iter().all(|(input, _)| input != name))
    }

    /// The place in a sheet that the value comes from, as `Calculation!Price`.
    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    /// The same value with another source, or as a plain one without any. A
    /// source has a name, and a calculated field has none.
    pub fn with_source(mut self, source: Option<&str>) -> Result<Self, InvalidFieldValue> {
        if source.is_some_and(|source| source.is_empty() || self.formula.is_some()) {
            return Err(InvalidFieldValue);
        }
        self.source = source.map(str::to_owned);
        Ok(self)
    }

    pub fn kind(&self) -> &FieldType {
        &self.kind
    }

    pub fn canonical(&self) -> Option<&str> {
        self.canonical.as_deref()
    }

    pub fn display(&self) -> Option<&str> {
        self.display.as_deref()
    }

    pub(super) fn new(kind: FieldType, canonical: Option<String>) -> Self {
        Self {
            kind,
            canonical,
            display: None,
            formula: None,
            inputs: Vec::new(),
            source: None,
        }
        .shown(NumberFormat::ENGLISH)
    }

    /// The same value, as a folio with these numbers shows it.
    pub fn shown(mut self, numbers: NumberFormat) -> Self {
        self.show(numbers);
        self
    }

    pub(super) fn show(&mut self, numbers: NumberFormat) {
        self.display = self.canonical.as_deref().map(|value| match &self.kind {
            FieldType::Text | FieldType::Time | FieldType::Choice(_) => value.to_owned(),
            FieldType::Number => numbers.write(value),
            FieldType::Percent => format!("{}%", numbers.write(&moved(value, 2))),
            FieldType::Money(currency) => {
                numbers.write_money(value, currency.symbol(), currency.code())
            }
            FieldType::Date => numbers
                .words
                .write(iso_date(value).expect("validated date")),
            FieldType::YesNo => numbers.words.yes_no(value == "true").to_owned(),
        });
    }

    /// What somebody typed in a folio with these numbers.
    pub fn from_typed(
        kind: FieldType,
        input: &str,
        numbers: NumberFormat,
    ) -> Result<Self, InvalidFieldValue> {
        let input = match &kind {
            FieldType::Text | FieldType::Time | FieldType::Choice(_) => input.into(),
            // `7.5` is 7.5% too, as in the cells of a sheet.
            FieldType::Percent => {
                let number = input.trim();
                let number = number.strip_suffix('%').unwrap_or(number).trim_end();
                match number {
                    "" => "".into(),
                    number => format!("{}%", numbers.read(number)).into(),
                }
            }
            FieldType::Date => match numbers.words.read(input) {
                Some(date) => date.format("%Y-%m-%d").to_string().into(),
                None => input.into(),
            },
            FieldType::YesNo => {
                let is_it = |is_yes| {
                    let word = numbers.words.yes_no(is_yes).to_lowercase();
                    input.trim().to_lowercase() == word
                };
                let answer = [true, false].into_iter().find(|answer| is_it(*answer));
                answer.map_or(input.into(), |answer| answer.to_string().into())
            }
            FieldType::Number => numbers.read(input),
            FieldType::Money(currency) => {
                let amount = input.trim();
                // The sign can stand after the amount.
                let amount = [Some(currency.code()), currency.symbol()]
                    .into_iter()
                    .flatten()
                    .find_map(|sign| amount.strip_suffix(sign))
                    .map_or(amount, str::trim_end);
                numbers.read(amount)
            }
        };
        Ok(Self::from_input(kind, &input)?.shown(numbers))
    }

    /// What somebody typed for a field that has no type yet: £5 is money and 7% a percentage,
    /// as in a cell of a sheet. What starts with a zero, as a post code, stays text.
    pub fn guessed(input: &str, numbers: NumberFormat) -> Self {
        let text = input.trim();
        let digits = text.trim_start_matches(['-', '+']);
        let is_code = digits.starts_with('+')
            || text.starts_with('+')
            || digits.starts_with('0')
                && digits[1..].starts_with(|next: char| next.is_ascii_digit());
        let is_dated = text.contains(['/', '-', ' ', '.']);
        let kinds = [
            Currency::shown_in(text).map(FieldType::Money),
            text.ends_with('%').then_some(FieldType::Percent),
            text.contains(':').then_some(FieldType::Time),
            (!is_code).then_some(FieldType::Number),
            is_dated.then_some(FieldType::Date),
            Some(FieldType::YesNo),
        ];
        let typed = |kind| Self::from_typed(kind, text, numbers).ok();
        let found = kinds.into_iter().flatten().find_map(typed);
        match text.is_empty() {
            true => Self::default(),
            false => found.unwrap_or_else(|| Self::text(input)),
        }
    }

    pub fn from_input(kind: FieldType, input: &str) -> Result<Self, InvalidFieldValue> {
        if kind == FieldType::Text {
            return Ok(Self::text(input));
        }
        let input = input.trim();
        if input.is_empty() {
            return Ok(Self::unfilled(kind));
        }
        let value = match &kind {
            FieldType::Text => unreachable!(),
            FieldType::Number => decimal_input(input, None),
            FieldType::Money(currency) => {
                let (sign, amount) = split_sign(input);
                let amount = amount
                    .strip_prefix(currency.code())
                    .or_else(|| {
                        currency
                            .symbol()
                            .and_then(|symbol| amount.strip_prefix(symbol))
                    })
                    .map_or(amount, str::trim_start);
                // A sign can appear before or after a currency prefix, but only once.
                if !sign.is_empty() && amount.starts_with('-') {
                    return Err(InvalidFieldValue);
                }
                let amount = format!("{sign}{amount}");
                decimal_input(&amount, Some(currency.digits()))
            }
            FieldType::Percent => match input.strip_suffix('%') {
                Some(number) => decimal_input(number.trim_end(), None).map(|n| moved(&n, -2)),
                None => decimal_input(input, None),
            },
            FieldType::Date => input_date(input).map(|date| date.format("%Y-%m-%d").to_string()),
            FieldType::Time => input_time(input),
            FieldType::Choice(choices) => {
                let same = |choice: &&String| choice.to_lowercase() == input.to_lowercase();
                let choice = choices.iter().find(|choice| *choice == input);
                choice.or_else(|| choices.iter().find(same)).cloned()
            }
            FieldType::YesNo if input.eq_ignore_ascii_case("yes") || input == "true" => {
                Some("true".into())
            }
            FieldType::YesNo if input.eq_ignore_ascii_case("no") || input == "false" => {
                Some("false".into())
            }
            FieldType::YesNo => None,
        };
        Ok(Self::new(kind, Some(value.ok_or(InvalidFieldValue)?)))
    }

    /// Convert without rounding, interpreting text using the same rules as an
    /// edit. The source stays.
    pub fn convert(
        &self,
        kind: FieldType,
        numbers: NumberFormat,
    ) -> Result<Self, InvalidFieldValue> {
        let value = self.convert_value(kind, numbers)?;
        value.with_source(self.source())
    }

    fn convert_value(
        &self,
        kind: FieldType,
        numbers: NumberFormat,
    ) -> Result<Self, InvalidFieldValue> {
        if let Some(expression) = self.formula() {
            return Self::calculated(kind, expression)?.with_inputs(self.inputs.clone());
        }
        let Some(value) = self.canonical() else {
            return Ok(Self::unfilled(kind));
        };
        match (&self.kind, &kind) {
            (before, after) if before == after => Ok(self.clone()),
            (_, FieldType::Text) => {
                let shown = self.clone().shown(numbers);
                Ok(Self::text(shown.display().unwrap()))
            }
            (FieldType::Number, FieldType::Money(_) | FieldType::Percent)
            | (FieldType::Money(_) | FieldType::Percent, FieldType::Number)
            | (FieldType::Choice(_), FieldType::Choice(_))
            | (FieldType::Text, _) => {
                let converted = match self.kind {
                    FieldType::Text => Self::from_typed(kind, value, numbers)?,
                    _ => Self::from_input(kind, value)?,
                };
                if converted.canonical().is_none() {
                    return Err(InvalidFieldValue);
                }
                Ok(converted)
            }
            _ => Err(InvalidFieldValue),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Stored {
    Text(String),
    Typed(Typed),
}

// Present null is malformed. The default applies only to a missing key.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Typed {
    #[serde(rename = "type")]
    kind: TypeName,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    currency: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    choices: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    from: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    value: Option<StoredValue>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    inputs: Option<Inputs>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    formula: Option<String>,
}

/// An object that keeps the order of its members and has each once.
struct Inputs(Vec<(String, InputType)>);

impl Serialize for Inputs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(name, kind)| (name, kind)))
    }
}

impl<'de> Deserialize<'de> for Inputs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> serde::de::Visitor<'de> for Object {
            type Value = Inputs;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("inputs such as {\"days\": \"number\"}")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Inputs, A::Error> {
                let mut inputs = Vec::new();
                while let Some(input) = map.next_entry()? {
                    inputs.push(input);
                }
                Ok(Inputs(inputs))
            }
        }
        d.deserialize_map(Object)
    }
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum TypeName {
    Text,
    Number,
    Money,
    Percent,
    Date,
    Time,
    YesNo,
    Choice,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum StoredValue {
    YesNo(bool),
    Text(String),
}

impl Typed {
    fn read(self) -> Result<FieldValue, &'static str> {
        const INVALID: &str = "invalid field value";
        if self.choices.is_some() && self.kind != TypeName::Choice {
            return Err("only a choice has choices");
        }
        let kind = match (self.kind, &self.currency) {
            (TypeName::Money, currency) => {
                let currency = currency.as_deref().and_then(Currency::new);
                FieldType::Money(currency.ok_or("invalid currency or undefined minor unit")?)
            }
            (_, Some(_)) => return Err("only money has a currency"),
            (TypeName::Text, None) if self.from.is_none() => {
                return Err("a text without a source is a string");
            }
            (TypeName::Text, None) => FieldType::Text,
            (TypeName::Number, None) => FieldType::Number,
            (TypeName::Percent, None) => FieldType::Percent,
            (TypeName::Date, None) => FieldType::Date,
            (TypeName::Time, None) => FieldType::Time,
            (TypeName::YesNo, None) => FieldType::YesNo,
            (TypeName::Choice, None) => FieldType::choice(&self.choices.unwrap_or_default())
                .ok_or("a choice needs \"choices\", a list of texts that are not the same")?,
        };
        if self.inputs.is_some() && self.formula.is_none() {
            return Err("only a calculation, with a formula, has inputs");
        }
        if let Some(formula) = self.formula {
            if self.value.is_some() {
                return Err("field has both value and formula");
            }
            if self.from.is_some() {
                return Err("field has both source and formula");
            }
            let inputs = self.inputs.map(|inputs| inputs.0);
            if inputs.as_ref().is_some_and(Vec::is_empty) {
                return Err("a calculation without inputs has no \"inputs\"");
            }
            return FieldValue::calculated(kind, &formula)
                .map_err(|_| INVALID)?
                .with_inputs(inputs.unwrap_or_default())
                .map_err(|_| {
                    "the name of an input has lowercase letters, digits and `_`, and is there once"
                });
        }
        let field = match (kind, self.value) {
            (kind, None) => FieldValue::unfilled(kind),
            (FieldType::YesNo, Some(StoredValue::YesNo(value))) => FieldValue::yes_no(Some(value)),
            (FieldType::Text, Some(StoredValue::Text(value))) => FieldValue::text(&value),
            (kind, Some(StoredValue::Text(value))) => {
                let valid = match &kind {
                    FieldType::Number | FieldType::Percent => {
                        decimal_input(&value, None).as_ref() == Some(&value)
                    }
                    FieldType::Money(currency) => {
                        decimal_input(&value, Some(currency.digits())).as_ref() == Some(&value)
                    }
                    FieldType::Date => iso_date(&value).is_some(),
                    FieldType::Time => input_time(&value).as_ref() == Some(&value),
                    FieldType::Choice(choices) => choices.contains(&value),
                    FieldType::Text | FieldType::YesNo => false,
                };
                if !valid {
                    return Err(INVALID);
                }
                FieldValue::new(kind, Some(value))
            }
            _ => return Err(INVALID),
        };
        let source = self.from.as_deref();
        field
            .with_source(source)
            .map_err(|_| "the source of a field is empty")
    }
}

impl<'de> Deserialize<'de> for FieldValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Stored::deserialize(d)? {
            Stored::Text(value) => Ok(Self::text(&value)),
            Stored::Typed(typed) => typed.read().map_err(serde::de::Error::custom),
        }
    }
}

impl FieldValue {
    fn stored(&self) -> Option<StoredValue> {
        let value = self.canonical()?;
        Some(match self.kind {
            FieldType::YesNo => StoredValue::YesNo(value == "true"),
            _ => StoredValue::Text(value.to_owned()),
        })
    }

    /// The one member of a stored object in which this differs from an earlier
    /// value, and its JSON. `None` when more than that changed.
    pub(super) fn changed_member(&self, earlier: &Self) -> Option<(&'static str, String)> {
        let json = |text: &str| serde_json::to_string(text).expect("a string serializes to JSON");
        if self.kind != earlier.kind || self.inputs != earlier.inputs {
            None
        } else if earlier.formula.is_some() {
            Some(("formula", json(self.formula()?)))
        } else if self.source == earlier.source && self.source.is_some() {
            earlier.stored()?;
            let value = self.stored()?;
            let value = serde_json::to_string(&value).expect("a value serializes to JSON");
            Some(("value", value))
        } else if self.canonical == earlier.canonical && earlier.source.is_some() {
            Some(("from", json(self.source()?)))
        } else {
            None
        }
    }
}

impl Serialize for FieldValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut choices = None;
        let (kind, currency) = match &self.kind {
            FieldType::Text if self.source.is_none() => {
                return serializer.serialize_str(self.canonical().unwrap_or_default());
            }
            FieldType::Text => (TypeName::Text, None),
            FieldType::Number => (TypeName::Number, None),
            FieldType::Money(currency) => (TypeName::Money, Some(currency.code().to_owned())),
            FieldType::Percent => (TypeName::Percent, None),
            FieldType::Date => (TypeName::Date, None),
            FieldType::Time => (TypeName::Time, None),
            FieldType::YesNo => (TypeName::YesNo, None),
            FieldType::Choice(all) => {
                choices = Some(all.clone());
                (TypeName::Choice, None)
            }
        };
        Typed {
            kind,
            currency,
            choices,
            from: self.source.clone(),
            value: self.stored(),
            inputs: (!self.inputs.is_empty()).then(|| Inputs(self.inputs.clone())),
            formula: self.formula.clone(),
        }
        .serialize(serializer)
    }
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn split_sign(text: &str) -> (&str, &str) {
    text.strip_prefix('-')
        .map_or(("", text), |rest| ("-", rest))
}

fn decimal_input(text: &str, scale: Option<usize>) -> Option<String> {
    let (sign, text) = split_sign(text);
    let (integer, fraction) = match text.split_once('.') {
        Some((integer, fraction)) if digits(fraction) => (integer, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    let mut groups = integer.split(',');
    let first = groups.next().unwrap();
    if !digits(first) {
        return None;
    }
    let mut integer = first.to_owned();
    for group in groups {
        if first.len() > 3 || group.len() != 3 || !digits(group) {
            return None;
        }
        integer.push_str(group);
    }
    let integer = integer.trim_start_matches('0');
    let integer = if integer.is_empty() { "0" } else { integer };
    let places = scale.unwrap_or(fraction.len());
    let fraction = if fraction.len() > places {
        let (kept, excess) = fraction.split_at(places);
        if excess.bytes().any(|byte| byte != b'0') {
            return None;
        }
        kept
    } else {
        fraction
    };
    let mut result = String::new();
    if integer != "0" || fraction.bytes().any(|byte| byte != b'0') {
        result.push_str(sign);
    }
    result.push_str(integer);
    if places != 0 {
        result.push('.');
        result.push_str(fraction);
        result.extend(std::iter::repeat_n('0', places - fraction.len()));
    }
    Some(result)
}

/// The digits with their point moved to the right, or to the left. They keep the zeros that
/// somebody wrote at the end.
fn moved(digits: &str, places: isize) -> String {
    let (sign, digits) = split_sign(digits);
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let mut digits = format!("{integer}{fraction}");
    let mut point = integer.len() as isize + places;
    if point < 1 {
        digits.insert_str(0, &"0".repeat((1 - point) as usize));
        point = 1;
    }
    let point = point as usize;
    if digits.len() < point {
        digits.push_str(&"0".repeat(point - digits.len()));
    }
    let (integer, fraction) = digits.split_at(point);
    let text = if fraction.is_empty() {
        format!("{sign}{integer}")
    } else {
        format!("{sign}{integer}.{fraction}")
    };
    // Without the zeros in front.
    decimal_input(&text, None).expect("digits with a point")
}

/// `14:30`, with its seconds if it has any.
fn input_time(input: &str) -> Option<String> {
    let input = input.to_uppercase();
    let patterns = ["%H:%M", "%H:%M:%S", "%I:%M %p", "%I:%M%p"];
    let mut times = patterns.iter();
    let time = times.find_map(|pattern| NaiveTime::parse_from_str(&input, pattern).ok())?;
    // It has room for a leap second, and a day has none.
    (time.nanosecond() == 0).then(|| {
        let shown = time.format(if time.second() == 0 {
            "%H:%M"
        } else {
            "%H:%M:%S"
        });
        shown.to_string()
    })
}

pub(super) fn iso_date(value: &str) -> Option<NaiveDate> {
    if value.len() != 10 || value.as_bytes()[4] != b'-' || value.as_bytes()[7] != b'-' {
        return None;
    }
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    (date.year() > 0 && date.format("%Y-%m-%d").to_string() == value).then_some(date)
}

fn input_date(input: &str) -> Option<NaiveDate> {
    iso_date(input).or_else(|| {
        ["%d/%m/%Y", "%d %B %Y"].iter().find_map(|pattern| {
            let date = NaiveDate::parse_from_str(input, pattern).ok()?;
            (1..=9999).contains(&date.year()).then_some(date)
        })
    })
}
