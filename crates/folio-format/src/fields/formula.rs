use std::{collections::HashMap, fmt, ops::Range};

use bigdecimal::{BigDecimal, ToPrimitive};
use chrono::{Datelike, Days, Months, NaiveDate};

use super::{Currency, FieldType, FieldValue, Fields, InputType, NumberFormat, value::iso_date};
use crate::field_name;

mod decimal;
mod messages;
mod words;

pub use words::small_number;

const MAX_DEPTH: usize = 64;
/// How often one formula can use calculations with inputs, also through others. Without it a
/// few short ones that use each other twice would never end.
const MAX_CALLS: usize = 1000;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum FormulaError {
    Syntax(usize),
    UnknownName(String),
    UnknownFunction(String),
    Arguments(String),
    Type(String),
    DivisionByZero,
    Cycle(String),
    Range,
    Format(String),
}

impl fmt::Display for FormulaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&messages::error(self))
    }
}

impl std::error::Error for FormulaError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormulaResult {
    Filled(String),
    Unfilled,
    Error(FormulaError),
}

impl FormulaResult {
    pub fn unfilled_label() -> String {
        messages::text("unfilled-formula", None)
    }

    pub fn error_label() -> String {
        messages::text("formula-error", None)
    }

    pub fn display(&self) -> Option<&str> {
        match self {
            Self::Filled(text) => Some(text),
            _ => None,
        }
    }
}

#[derive(Clone)]
enum Value {
    Number(Option<BigDecimal>),
    Money(Currency, Option<BigDecimal>),
    Date(Option<NaiveDate>),
}

impl Value {
    fn kind(&self) -> FieldType {
        match self {
            Self::Number(_) => FieldType::Number,
            Self::Money(currency, _) => FieldType::Money(*currency),
            Self::Date(_) => FieldType::Date,
        }
    }

    fn from_field(field: &FieldValue, name: &str) -> Result<Self, FormulaError> {
        let value = field.canonical();
        match field.kind() {
            // In a formula, 7.5% is the number 0.075.
            FieldType::Number | FieldType::Percent => {
                Ok(Self::Number(value.map(decimal::parse).transpose()?))
            }
            FieldType::Money(currency) => Ok(Self::Money(
                *currency,
                value.map(decimal::parse).transpose()?,
            )),
            FieldType::Date => Ok(Self::Date(value.and_then(iso_date))),
            _ => Err(FormulaError::Type(name.into())),
        }
    }

    fn canonical(&self) -> Option<String> {
        Some(match self {
            Self::Number(value) => decimal::plain(value.as_ref()?),
            Self::Money(currency, value) => decimal::money(value.as_ref()?, currency),
            Self::Date(value) => value.as_ref()?.format("%Y-%m-%d").to_string(),
        })
    }

    fn default_display(&self, numbers: NumberFormat) -> Option<String> {
        FieldValue::new(self.kind(), Some(self.canonical()?))
            .shown(numbers)
            .display()
            .map(str::to_owned)
    }

    fn render(
        &self,
        format: Option<&str>,
        numbers: NumberFormat,
    ) -> Result<Option<String>, FormulaError> {
        match (format, self) {
            (None, _)
            | (Some("number"), Self::Number(_))
            | (Some("money"), Self::Money(..))
            | (Some("date"), Self::Date(_)) => Ok(self.default_display(numbers)),
            (Some("percent"), Self::Number(value)) => Ok(value.as_ref().map(|value| {
                let value = Some(decimal::plain(value));
                let shown = FieldValue::new(FieldType::Percent, value).shown(numbers);
                shown.display().expect("it has a value").to_owned()
            })),
            (Some(format @ ("words" | "words_and_figures")), Self::Number(value)) => value
                .as_ref()
                .map(|value| {
                    let text = words::number(&decimal::plain(value))?;
                    Ok(self.with_figures(format, text, numbers))
                })
                .transpose(),
            (Some(format @ ("words" | "words_and_figures")), Self::Money(currency, value)) => value
                .as_ref()
                .map(|value| {
                    let text = words::money(&decimal::money(value, currency), currency)?;
                    Ok(self.with_figures(format, text, numbers))
                })
                .transpose(),
            (Some(format), _) => Err(FormulaError::Format(format.into())),
        }
    }

    fn with_figures(&self, format: &str, text: String, numbers: NumberFormat) -> String {
        if format == "words_and_figures" {
            format!(
                "{text} ({})",
                self.default_display(numbers).expect("filled result")
            )
        } else {
            text
        }
    }
}

type Evaluated = Result<Value, FormulaError>;

#[derive(Clone)]
enum Cached {
    Active,
    Done {
        result: Evaluated,
        depth_used: usize,
        calls_used: usize,
    },
}

/// Resolves calculations against one immutable field set and caches their results.
pub struct Evaluation<'a> {
    fields: &'a Fields,
    cache: HashMap<&'a str, Cached>,
    draft_name: Option<&'a str>,
    deepest: usize,
    /// What the calculation that is running was given.
    inputs: Vec<(&'a str, Value)>,
    /// The calculations with inputs that are running.
    running: Vec<&'a str>,
    calls: usize,
}

impl<'a> Evaluation<'a> {
    pub fn new(fields: &'a Fields) -> Self {
        Self {
            fields,
            cache: HashMap::new(),
            draft_name: None,
            deepest: 0,
            inputs: Vec::new(),
            running: Vec::new(),
            calls: 0,
        }
    }

    pub fn field(&mut self, name: &str) -> FormulaResult {
        self.calls = 0;
        let result = match self.fields.get(name) {
            Some(field) if field.formula().is_some() => self
                .resolve(name, 0)
                .and_then(|value| value.render(format_of(field.kind()), self.fields.numbers())),
            field => Ok(field.and_then(FieldValue::display).map(str::to_owned)),
        };
        rendered(result)
    }

    /// What a calculated field comes to, rounded as its type is.
    pub fn value(&mut self, name: &str) -> Result<FieldValue, FormulaError> {
        self.calls = 0;
        let value = self.resolve(name, 0)?;
        let kind = self.fields.get(name).expect("it was found").kind();
        Ok(FieldValue::new(kind.clone(), value.canonical()))
    }

    /// Check a draft with the field itself marked active, so self references
    /// and cycles through other calculated fields are caught before saving.
    pub fn draft(&self, name: &str, field: &FieldValue) -> FormulaResult {
        let mut evaluation = Evaluation::new(self.fields);
        evaluation.draft_name = Some(name);
        evaluation.inputs = self.empty_inputs(field);
        let (kind, expression) = (field.kind(), field.formula().unwrap_or_default());
        rendered(
            evaluation
                .expression(expression, 0)
                .and_then(|value| require_type(name, kind, value))
                .and_then(|value| value.render(format_of(kind), self.fields.numbers())),
        )
    }

    /// What is wrong with a calculated field, whatever a calculation is given.
    pub fn check(&mut self, name: &str) -> Result<(), FormulaError> {
        self.calls = 0;
        match self.fields.get(name) {
            Some(field) if !field.inputs().is_empty() => {
                let inputs = self.empty_inputs(field);
                let inputs = inputs.into_iter().map(|(_, value)| value).collect();
                self.call(name, inputs, 0).map(drop)
            }
            _ => self.resolve(name, 0).map(drop),
        }
    }

    /// The inputs of a calculation without values, which show whether their types fit.
    fn empty_inputs<'v>(&self, field: &'v FieldValue) -> Vec<(&'v str, Value)> {
        let of = |field: &FieldValue| match field.kind() {
            FieldType::Money(currency) => Some(*currency),
            _ => None,
        };
        // It takes any currency, but has to go with the one that it calculates with.
        let currency = of(field)
            .or_else(|| {
                let mut used = field.references();
                used.find_map(|(name, _)| self.fields.get(name).and_then(of))
            })
            .unwrap_or_else(|| Currency::new("EUR").expect("it is one"));
        let empty = |kind| match kind {
            InputType::Number | InputType::Percent => Value::Number(None),
            InputType::Money => Value::Money(currency, None),
            InputType::Date => Value::Date(None),
        };
        let inputs = field.inputs().iter();
        inputs
            .map(|(name, kind)| (name.as_str(), empty(*kind)))
            .collect()
    }

    pub fn inline(&mut self, body: &str) -> FormulaResult {
        self.calls = 0;
        let (expression, format) = inline_parts(body);
        let result = self
            .expression(expression, 0)
            .and_then(|value| value.render(format, self.fields.numbers()));
        rendered(result)
    }

    fn expression(&mut self, source: &str, depth: usize) -> Evaluated {
        Parser {
            tokens: tokens(source).peekable(),
            evaluation: self,
            end: source.len(),
        }
        .parse(depth)
    }

    /// What a calculation gives for these inputs.
    fn call(&mut self, name: &str, given: Vec<Value>, depth: usize) -> Evaluated {
        let fields = self.fields;
        let (key, field) = fields
            .get_key_value(name)
            .filter(|(_, field)| !field.inputs().is_empty())
            .ok_or_else(|| FormulaError::UnknownFunction(name.into()))?;
        if self.draft_name == Some(name) || self.running.contains(&key) {
            return Err(FormulaError::Cycle(name.into()));
        }
        if given.len() != field.inputs().len() {
            return Err(FormulaError::Arguments(use_of(name, field)));
        }
        let mut inputs = Vec::with_capacity(given.len());
        for ((input, kind), value) in field.inputs().iter().zip(given) {
            let fits = matches!(
                (kind, &value),
                (InputType::Number | InputType::Percent, Value::Number(_))
                    | (InputType::Money, Value::Money(..))
                    | (InputType::Date, Value::Date(_))
            );
            if !fits {
                return Err(FormulaError::Arguments(use_of(name, field)));
            }
            inputs.push((input.as_str(), value));
        }
        self.count_calls(1)?;
        if depth >= MAX_DEPTH {
            return Err(FormulaError::Range);
        }
        let outside = std::mem::replace(&mut self.inputs, inputs);
        self.running.push(key);
        let result = self.expression(field.formula().expect("it has inputs"), depth);
        self.running.pop();
        self.inputs = outside;
        require_type(name, field.kind(), result?)
    }

    fn count_calls(&mut self, more: usize) -> Result<(), FormulaError> {
        self.calls += more;
        if self.calls > MAX_CALLS {
            return Err(FormulaError::Range);
        }
        Ok(())
    }

    fn resolve(&mut self, name: &str, depth: usize) -> Evaluated {
        if let Some((_, value)) = self.inputs.iter().find(|(input, _)| *input == name) {
            return Ok(value.clone());
        }
        if self.draft_name == Some(name) {
            return Err(FormulaError::Cycle(name.into()));
        }
        let (key, field) = self
            .fields
            .get_key_value(name)
            .ok_or_else(|| FormulaError::UnknownName(name.into()))?;
        let Some(expression) = field.formula() else {
            return Value::from_field(field, name);
        };
        if !field.inputs().is_empty() {
            return Err(FormulaError::Arguments(use_of(name, field)));
        }
        if depth >= MAX_DEPTH {
            return Err(FormulaError::Range);
        }
        if let Some(cached) = self.cache.get(name) {
            return match cached {
                Cached::Active => Err(FormulaError::Cycle(name.into())),
                Cached::Done {
                    result,
                    depth_used,
                    calls_used,
                } => {
                    // A warm cache must consume the same depth budget as
                    // evaluating the dependency directly.
                    let deepest = depth + depth_used;
                    if deepest >= MAX_DEPTH {
                        return Err(FormulaError::Range);
                    }
                    self.deepest = self.deepest.max(deepest);
                    let (result, calls) = (result.clone(), *calls_used);
                    self.count_calls(calls)?;
                    result
                }
            };
        }
        self.cache.insert(key, Cached::Active);
        let previous = std::mem::replace(&mut self.deepest, depth);
        // Its formula knows nothing of the inputs of the one that uses it.
        let inputs = std::mem::take(&mut self.inputs);
        let calls = self.calls;
        let result = self
            .expression(expression, depth)
            .and_then(|value| require_type(name, field.kind(), value));
        self.inputs = inputs;
        let depth_used = self.deepest - depth;
        self.deepest = self.deepest.max(previous);
        if matches!(result, Err(FormulaError::Range | FormulaError::Cycle(_))) {
            self.cache.remove(key);
        } else {
            self.cache.insert(
                key,
                Cached::Done {
                    result: result.clone(),
                    depth_used,
                    calls_used: self.calls - calls,
                },
            );
        }
        result
    }
}

/// `price.penalty(days: number, amount: money)`, for who gave it something else.
fn use_of(name: &str, field: &FieldValue) -> String {
    format!("{name}({})", field.written_inputs())
}

/// How the result of a field shows, if that is not how its value does.
fn format_of(kind: &FieldType) -> Option<&'static str> {
    (*kind == FieldType::Percent).then_some("percent")
}

fn require_type(name: &str, kind: &FieldType, value: Value) -> Evaluated {
    if value.kind() == *kind || (value.kind(), kind) == (FieldType::Number, &FieldType::Percent) {
        Ok(value)
    } else {
        Err(FormulaError::Type(name.into()))
    }
}

fn rendered(result: Result<Option<String>, FormulaError>) -> FormulaResult {
    match result {
        Ok(Some(text)) => FormulaResult::Filled(text),
        Ok(None) => FormulaResult::Unfilled,
        Err(error) => FormulaResult::Error(error),
    }
}

fn inline_parts(body: &str) -> (&str, Option<&str>) {
    body.split_once('|')
        .map_or((body, None), |(expression, format)| {
            (expression, Some(format.trim()))
        })
}

/// Name tokens keep their source spans, including in an incomplete expression.
/// A calculation that is used with its inputs is one of them: only it has a dot in its name.
/// Function names and the format suffix of an inline formula are separate.
pub fn formula_references(expression: &str) -> impl Iterator<Item = (&str, Range<usize>)> {
    let mut tokens = tokens(expression).peekable();
    std::iter::from_fn(move || {
        while let Some((token, span)) = tokens.next() {
            if let Token::Name(name) = token
                && field_name(name)
                && (name.contains('.')
                    || !tokens
                        .peek()
                        .is_some_and(|(next, _)| *next == Token::Symbol(b'(')))
            {
                return Some((name, span));
            }
        }
        None
    })
}

/// The expression of a calculated field as a formula of a sheet, where each field is what
/// `named` says.
pub fn formula_for_sheets(expression: &str, named: impl Fn(&str) -> String) -> String {
    let mut text = String::with_capacity(expression.len());
    let mut tokens = tokens(expression).peekable();
    while let Some((token, span)) = tokens.next() {
        let Token::Name(name) = token else {
            text += &expression[span];
            continue;
        };
        let next = tokens.peek().map(|(next, _)| *next);
        if next != Some(Token::Symbol(b'(')) || name.contains('.') {
            text += &named(name);
            continue;
        }
        text += match name {
            "add_days" => "LAMBDA(a,b,a+b)",
            "add_months" => "EDATE",
            "add_years" => "LAMBDA(a,b,EDATE(a,12*b))",
            "days_between" => "LAMBDA(a,b,b-a)",
            // Those of sheets have the same names.
            name => name,
        };
    }
    text
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    Number(&'a str),
    Name(&'a str),
    Symbol(u8),
    Invalid,
}

fn tokens(source: &str) -> impl Iterator<Item = (Token<'_>, Range<usize>)> {
    let mut at = 0;
    let bytes = source.as_bytes();
    std::iter::from_fn(move || {
        while matches!(bytes.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        let start = at;
        let first = *bytes.get(at)?;
        at += 1;
        let token = match first {
            b'0'..=b'9' => {
                while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                if bytes.get(at) == Some(&b'.') && bytes.get(at + 1).is_some_and(u8::is_ascii_digit)
                {
                    at += 2;
                    while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                        at += 1;
                    }
                }
                Token::Number(&source[start..at])
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while matches!(
                    bytes.get(at),
                    Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.')
                ) {
                    at += 1;
                }
                Token::Name(&source[start..at])
            }
            b'+' | b'-' | b'*' | b'/' | b'(' | b')' | b',' => Token::Symbol(first),
            _ => {
                at = start + source[start..].chars().next().unwrap().len_utf8();
                Token::Invalid
            }
        };
        Some((token, start..at))
    })
}

struct Parser<'s, 'e, 'f, I: Iterator<Item = (Token<'s>, Range<usize>)>> {
    tokens: std::iter::Peekable<I>,
    evaluation: &'e mut Evaluation<'f>,
    end: usize,
}

impl<'s, I: Iterator<Item = (Token<'s>, Range<usize>)>> Parser<'s, '_, '_, I> {
    fn parse(&mut self, depth: usize) -> Evaluated {
        let value = self.sum(depth)?;
        if let Some((_, span)) = self.tokens.next() {
            return Err(FormulaError::Syntax(span.start));
        }
        Ok(value)
    }

    fn sum(&mut self, depth: usize) -> Evaluated {
        let mut left = self.product(depth)?;
        while let Some((Token::Symbol(op @ (b'+' | b'-')), _)) = self.tokens.peek() {
            let op = *op;
            self.tokens.next();
            left = binary(op, left, self.product(depth)?)?;
        }
        Ok(left)
    }

    fn product(&mut self, depth: usize) -> Evaluated {
        let mut left = self.operand(depth)?;
        while let Some((Token::Symbol(op @ (b'*' | b'/')), _)) = self.tokens.peek() {
            let op = *op;
            self.tokens.next();
            left = binary(op, left, self.operand(depth)?)?;
        }
        Ok(left)
    }

    fn operand(&mut self, depth: usize) -> Evaluated {
        if depth >= MAX_DEPTH {
            return Err(FormulaError::Range);
        }
        self.evaluation.deepest = self.evaluation.deepest.max(depth);
        let (token, span) = self.tokens.next().ok_or(FormulaError::Syntax(self.end))?;
        match token {
            Token::Number(text) => Ok(Value::Number(Some(decimal::parse(text)?))),
            Token::Symbol(b'-') => match self.operand(depth + 1)? {
                Value::Number(number) => Ok(Value::Number(number.map(std::ops::Neg::neg))),
                Value::Money(currency, number) => {
                    Ok(Value::Money(currency, number.map(std::ops::Neg::neg)))
                }
                Value::Date(_) => Err(FormulaError::Type("unary -".into())),
            },
            Token::Symbol(b'(') => {
                let value = self.sum(depth + 1)?;
                self.close()?;
                Ok(value)
            }
            Token::Name(name) if field_name(name) => {
                if self.take(b'(') {
                    let mut args = Vec::new();
                    if !self.take(b')') {
                        loop {
                            args.push(self.sum(depth + 1)?);
                            if !self.take(b',') {
                                break;
                            }
                        }
                        self.close()?;
                    }
                    if name.contains('.') {
                        self.evaluation.call(name, args, depth + 1)
                    } else {
                        function(name, args)
                    }
                } else {
                    self.evaluation.resolve(name, depth + 1)
                }
            }
            _ => Err(FormulaError::Syntax(span.start)),
        }
    }

    fn take(&mut self, symbol: u8) -> bool {
        self.tokens
            .next_if(|(token, _)| *token == Token::Symbol(symbol))
            .is_some()
    }

    fn close(&mut self) -> Result<(), FormulaError> {
        if self.take(b')') {
            Ok(())
        } else {
            Err(FormulaError::Syntax(
                self.tokens.peek().map_or(self.end, |(_, span)| span.start),
            ))
        }
    }
}

fn binary(op: u8, left: Value, right: Value) -> Evaluated {
    use Value::{Money, Number};

    let (currency, lhs, rhs) = match (left, right) {
        (Number(a), Number(b)) => (None, a, b),
        (Money(currency, a), Number(b)) if matches!(op, b'*' | b'/') => (Some(currency), a, b),
        (Number(a), Money(currency, b)) if op == b'*' => (Some(currency), a, b),
        (Money(currency, a), Money(other, b)) if currency == other => match op {
            b'+' | b'-' => (Some(currency), a, b),
            b'/' => (None, a, b),
            _ => return Err(FormulaError::Type(char::from(op).to_string())),
        },
        _ => return Err(FormulaError::Type(char::from(op).to_string())),
    };
    let value = lhs
        .zip(rhs)
        .map(|(a, b)| {
            let value = match op {
                b'+' => a + b,
                b'-' => a - b,
                b'*' => a * b,
                b'/' => decimal::divide(a, b)?,
                _ => unreachable!(),
            };
            decimal::bounded(value)
        })
        .transpose()?;
    Ok(match currency {
        Some(currency) => Money(currency, value),
        None => Number(value),
    })
}

fn function(name: &str, mut args: Vec<Value>) -> Evaluated {
    use Value::{Date, Money, Number};
    let argument_error = || FormulaError::Arguments(name.into());
    let type_error = || FormulaError::Type(name.into());
    match name {
        "min" | "max" => {
            if args.len() < 2 {
                return Err(argument_error());
            }
            let choose_min = name == "min";
            let mut args = args.into_iter();
            let first = args.next().unwrap();
            args.try_fold(first, |left, right| {
                Ok(match (left, right) {
                    (Number(a), Number(b)) => Number(extremum(a, b, choose_min)),
                    (Money(currency, a), Money(other, b)) if currency == other => {
                        Money(currency, extremum(a, b, choose_min))
                    }
                    (Date(a), Date(b)) => Date(extremum(a, b, choose_min)),
                    _ => return Err(type_error()),
                })
            })
        }
        "round" | "add_days" | "add_months" | "add_years" | "days_between" => {
            if args.len() != 2 {
                return Err(argument_error());
            }
            let right = args.pop().unwrap();
            let left = args.pop().unwrap();
            if name == "days_between" {
                return match (left, right) {
                    (Date(a), Date(b)) => {
                        Ok(Number(a.zip(b).map(|(a, b)| {
                            BigDecimal::from(b.signed_duration_since(a).num_days())
                        })))
                    }
                    _ => Err(type_error()),
                };
            }
            let Number(right) = right else {
                return Err(type_error());
            };
            let integer = right
                .map(|value| {
                    value
                        .to_i64()
                        .filter(|&n| value == n)
                        .ok_or_else(argument_error)
                })
                .transpose()?;
            if name == "round" {
                let round = |value: Option<BigDecimal>| {
                    value
                        .zip(integer)
                        .map(|(value, places)| decimal::round(value, places))
                        .transpose()
                };
                return match left {
                    Number(value) => Ok(Number(round(value)?)),
                    Money(currency, value) => Ok(Money(currency, round(value)?)),
                    Date(_) => Err(type_error()),
                };
            }
            let Date(date) = left else {
                return Err(type_error());
            };
            Ok(Date(
                date.zip(integer)
                    .map(|(date, n)| shift_date(name, date, n))
                    .transpose()?,
            ))
        }
        _ => Err(FormulaError::UnknownFunction(name.into())),
    }
}

fn shift_date(name: &str, date: NaiveDate, n: i64) -> Result<NaiveDate, FormulaError> {
    let magnitude = n.unsigned_abs();
    let result = if name == "add_days" {
        if n < 0 {
            date.checked_sub_days(Days::new(magnitude))
        } else {
            date.checked_add_days(Days::new(magnitude))
        }
    } else {
        let months = if name == "add_years" {
            magnitude.checked_mul(12).ok_or(FormulaError::Range)?
        } else {
            magnitude
        };
        let months = Months::new(u32::try_from(months).map_err(|_| FormulaError::Range)?);
        if n < 0 {
            date.checked_sub_months(months)
        } else {
            date.checked_add_months(months)
        }
    };
    result
        .filter(|date| (1..=9999).contains(&date.year()))
        .ok_or(FormulaError::Range)
}

fn extremum<T: Ord>(a: Option<T>, b: Option<T>, choose_min: bool) -> Option<T> {
    a.zip(b)
        .map(|(a, b)| if choose_min { a.min(b) } else { a.max(b) })
}
