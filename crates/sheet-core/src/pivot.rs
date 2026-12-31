//! The questions that are asked by choosing, as in a pivot table: what some columns of a table add
//! up to, for each value of some others. They are the `select` of a report.

use std::ops::RangeInclusive;

use sheet_format::{Input, Totals};

pub use sheet_format::DayPart as Part;

use crate::{edit::question_name, sql::shows_a_date};

const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";

/// A column of the source, or a part of its days.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Of {
    pub column: String,
    pub part: Part,
    /// An empty cell is `(blank)`, as there.
    pub has_blanks: bool,
}

pub const BLANK: &str = "(blank)";

/// What an empty value is called where it needs a name.
pub(crate) const EMPTY: &str = "Empty";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sum {
    Sum,
    Count,
    Average,
    Least,
    Most,
}

/// Its name in a question, in a formula and in a pivot table.
const SUMS: [(Sum, &str, &str, &str); 5] = [
    (Sum::Sum, "sum", "SUM", "sum"),
    (Sum::Count, "count", "SUM", "count"),
    (Sum::Average, "avg", "AVERAGE", "average"),
    (Sum::Least, "min", "MIN", "min"),
    (Sum::Most, "max", "MAX", "max"),
];

impl Sum {
    pub const ALL: [Self; 5] = [
        Self::Sum,
        Self::Count,
        Self::Average,
        Self::Most,
        Self::Least,
    ];

    fn row(self) -> &'static (Sum, &'static str, &'static str, &'static str) {
        let row = SUMS.iter().find(|(sum, ..)| *sum == self);
        row.expect("they are all there")
    }

    /// What makes one value of those of several rows.
    pub fn function(self) -> &'static str {
        self.row().2
    }

    pub fn subtotal(self) -> &'static str {
        self.row().3
    }

    pub fn of_subtotal(name: &str) -> Option<Self> {
        let row = SUMS.iter().find(|(.., own)| *own == name);
        // This one leaves the texts out, which `is_same` finds out.
        row.map(|row| row.0)
            .or((name == "countNums").then_some(Sum::Count))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub of: Of,
    pub name: String,
}

/// How a sum or a count is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    Plain,
    /// As the part of all of them that it is.
    Share,
    /// With those before it. It starts anew for each value of the other fields.
    Running,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// None counts the rows.
    pub column: Option<String>,
    pub sum: Sum,
    pub show: Show,
    pub name: String,
}

/// Only so many values of a column: those with the most of something, or the least.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct First {
    pub of: Of,
    pub count: u32,
    pub by: (Sum, Option<String>),
    pub is_least: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text(String),
    Number(f64),
}

impl Item {
    pub fn of(input: &Input) -> Self {
        match input {
            Input::Number(number, format) if !format.as_deref().is_some_and(shows_a_date) => {
                Item::Number(*number)
            }
            Input::Boolean(is_on) => Item::Number(f64::from(*is_on)),
            Input::Text(text) => Item::Text(text.clone()),
            Input::Empty => Item::Text(BLANK.into()),
            other => Item::Text(other.write()),
        }
    }

    /// As a field that is counted by this part shows it.
    pub fn shown(&self, part: Part) -> String {
        match (self, part) {
            (Item::Number(number), Part::Quarter) => format!("Qtr{number}"),
            (Item::Number(number), Part::Month) => {
                let at = (*number as usize).saturating_sub(1) * 3;
                MONTHS.get(at..at + 3).unwrap_or_default().into()
            }
            (Item::Number(number), _) => number.to_string(),
            (Item::Text(text), _) => text.clone(),
        }
    }

    fn write(&self) -> String {
        match self {
            Item::Text(text) => format!("'{}'", text.replace('\'', "''")),
            Item::Number(number) => number.to_string(),
        }
    }
}

/// Only the rows with one of these, or with none of them. Years, quarters and months are
/// numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub of: Of,
    pub is_not: bool,
    pub items: Vec<Item>,
}

/// How the rows of a field follow each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Order {
    pub is_down: bool,
    /// By this value and not by its own.
    pub by_value: Option<usize>,
    pub no_case: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub from: String,
    pub fields: Vec<Field>,
    pub values: Vec<Value>,
    pub filters: Vec<Filter>,
    pub first: Option<First>,
    /// One for each field, or none if nothing is said.
    pub order: Vec<Order>,
}

/// A report as one chooses it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pivot {
    pub question: Question,
    /// The values of the last field are columns.
    pub is_across: bool,
    pub totals: Totals,
}

impl Pivot {
    /// How many fields are at the left.
    pub fn rows(&self) -> usize {
        self.question.fields.len() - usize::from(self.is_across)
    }

    /// Adds one after the others at the left, or as the one that goes across.
    pub fn add_field(&mut self, field: Field, is_across: bool) {
        let question = &mut self.question;
        // What stands in several rows needs an order that is said.
        question
            .order
            .resize(question.fields.len(), Order::default());
        let at = match is_across {
            true => question.fields.len(),
            false => question.fields.len() - usize::from(self.is_across),
        };
        question.fields.insert(at, field);
        question.order.insert(at, Order::default());
        self.is_across |= is_across;
        self.see_across();
    }

    pub fn remove_field(&mut self, at: usize) {
        self.is_across &= at + 1 < self.question.fields.len();
        self.question.fields.remove(at);
        if at < self.question.order.len() {
            self.question.order.remove(at);
        }
        self.see_across();
    }

    pub fn swap_fields(&mut self, a: usize, b: usize) {
        let question = &mut self.question;
        question
            .order
            .resize(question.fields.len(), Order::default());
        question.fields.swap(a, b);
        question.order.swap(a, b);
    }

    /// A field at the left goes across, in the place of the one that did, or the other way.
    pub fn turn_field(&mut self, at: usize) {
        let last = self.question.fields.len() - 1;
        if self.is_across && at == last {
            self.is_across = false;
        } else {
            (at..last).for_each(|at| self.swap_fields(at, at + 1));
            self.is_across = true;
        }
        self.see_across();
    }

    fn see_across(&mut self) {
        self.totals.right &= self.is_across;
        self.totals.groups &= self.rows() > 1;
        self.totals.below &= self.rows() > 0;
    }

    pub fn remove_value(&mut self, at: usize) {
        self.question.values.remove(at);
        for order in &mut self.question.order {
            order.by_value = match order.by_value {
                Some(by) if by > at => Some(by - 1),
                by => by.filter(|by| *by != at),
            };
        }
    }

    pub fn swap_values(&mut self, a: usize, b: usize) {
        self.question.values.swap(a, b);
        for by in self
            .question
            .order
            .iter_mut()
            .filter_map(|order| order.by_value.as_mut())
        {
            *by = match *by {
                by if by == a => b,
                by if by == b => a,
                by => by,
            };
        }
    }

    pub fn across(&self) -> Option<&Field> {
        self.question.fields.last().filter(|_| self.is_across)
    }
}

/// What a column that one can ask about holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Number,
    Date,
    Other,
}

impl Of {
    /// How it is shown.
    fn write(&self) -> String {
        let name = question_name(&self.column);
        match self.part {
            Part::Whole if self.has_blanks => format!("coalesce({name}, '{BLANK}')"),
            Part::Whole => name,
            Part::Year => format!("strftime('%Y', {name})"),
            Part::Quarter => format!("'Qtr' || ((strftime('%m', {name}) + 2) / 3)"),
            Part::Month => format!("substr('{MONTHS}', strftime('%m', {name}) * 3 - 2, 3)"),
            Part::MonthOfYear => format!("strftime('%Y-%m', {name})"),
        }
    }

    /// What it is compared and put in order by.
    fn number(&self) -> String {
        let name = question_name(&self.column);
        match self.part {
            Part::Whole | Part::MonthOfYear => self.write(),
            Part::Year => format!("strftime('%Y', {name}) + 0"),
            Part::Quarter => format!("(strftime('%m', {name}) + 2) / 3"),
            Part::Month => format!("strftime('%m', {name}) + 0"),
        }
    }
}

impl Field {
    /// Whether it needs no name of its own.
    fn is_plain(&self) -> bool {
        self.of.part == Part::Whole && !self.of.has_blanks && self.of.column == self.name
    }

    fn order(&self, order: Order) -> Vec<String> {
        let name = question_name(&self.name);
        let down = if order.is_down { " desc" } else { "" };
        let case = if order.no_case { " collate nocase" } else { "" };
        match self.of.part {
            // The empty ones come last.
            Part::Whole if self.of.has_blanks => {
                let empty = format!("{} is null", question_name(&self.of.column));
                vec![empty, format!("{name}{case}{down}")]
            }
            Part::Whole | Part::MonthOfYear => vec![format!("{name}{case}{down}")],
            _ => vec![format!("{}{down}", self.of.number())],
        }
    }
}

fn added(sum: Sum, column: Option<&str>) -> String {
    let column = column.map(question_name);
    format!("{}({})", sum.row().1, column.as_deref().unwrap_or("*"))
}

impl Value {
    fn added(&self) -> String {
        added(self.sum, self.column.as_deref())
    }

    /// The same for several rows of the answer.
    fn over(&self, window: &str) -> String {
        let of = |sum| added(sum, self.column.as_deref());
        match self.sum {
            Sum::Sum | Sum::Count => format!("sum({}) over ({window})", self.added()),
            Sum::Least => format!("min({}) over ({window})", self.added()),
            Sum::Most => format!("max({}) over ({window})", self.added()),
            Sum::Average => format!(
                "sum({}) over ({window}) / sum({}) over ({window})",
                of(Sum::Sum),
                of(Sum::Count)
            ),
        }
    }
}

impl First {
    fn write(&self, from: &str, filters: &str) -> String {
        let of = self.of.number();
        let down = if self.is_least { "" } else { " desc" };
        format!(
            "{of} in (select {of} from {}{filters} group by {of} order by {}{down} limit {})",
            question_name(from),
            added(self.by.0, self.by.1.as_deref()),
            self.count
        )
    }
}

pub(crate) fn written_filters(filters: &[Filter]) -> Vec<String> {
    // One that leaves nothing out says nothing.
    let filters = filters
        .iter()
        .filter(|filter| !filter.is_not || !filter.items.is_empty());
    let filters = filters.map(|filter| {
        let items: Vec<_> = filter.items.iter().map(Item::write).collect();
        let not = if filter.is_not { "not " } else { "" };
        format!("{} {not}in ({})", filter.of.number(), items.join(", "))
    });
    filters.collect()
}

impl Question {
    /// Everything that a section has.
    pub fn of_all(from: &str) -> Self {
        Self {
            from: from.into(),
            fields: Vec::new(),
            values: Vec::new(),
            filters: Vec::new(),
            first: None,
            order: Vec::new(),
        }
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let fields = self.fields.iter().map(|field| field.name.clone());
        let values = self.values.iter().map(|value| value.name.clone());
        fields.chain(values).collect()
    }

    /// The fields that those of a window have in common.
    fn partition(&self, fields: RangeInclusive<usize>) -> String {
        let of = self.fields.get(fields).unwrap_or_default().iter();
        let of: Vec<_> = of.map(|field| field.of.number()).collect();
        format!("partition by {}", of.join(", "))
    }

    /// What a value of a field comes to in all, to put them in order by it.
    fn in_all(&self, field: usize, value: &Value) -> String {
        match self.fields.len() {
            1 => question_name(&value.name),
            _ => value.over(&self.partition(0..=field)),
        }
    }

    fn order_by(&self, field: usize, order: Order) -> Vec<String> {
        let own = self.fields[field].order(order);
        match order.by_value.and_then(|at| self.values.get(at)) {
            Some(value) => {
                let down = if order.is_down { " desc" } else { "" };
                let own = self.fields[field].order(Order::default());
                let all = [format!("{}{down}", self.in_all(field, value))];
                all.into_iter().chain(own).collect()
            }
            None => own,
        }
    }

    /// What comes before a row in a running total.
    fn running(&self) -> String {
        let Some(last) = self.fields.len().checked_sub(1) else {
            return String::new();
        };
        let order = self.order.get(last).copied().unwrap_or_default();
        let by = match order.by_value.and_then(|at| self.values.get(at)) {
            Some(value) => value.added(),
            None => self.fields[last].of.number(),
        };
        let down = if order.is_down { " desc" } else { "" };
        let order = format!("order by {by}{down}");
        match last {
            0 => order,
            last => format!("{} {order}", self.partition(0..=last - 1)),
        }
    }

    fn shown(&self, value: &Value) -> String {
        match value.show {
            Show::Plain => value.added(),
            Show::Share => format!("{} * 1.0 / {}", value.added(), value.over("")),
            Show::Running => value.over(&self.running()),
        }
    }

    /// It shows the columns that its values add up, or are the lowest or highest of.
    pub(crate) fn of_sums(&self) -> String {
        let fields = self.fields.iter().map(|_| "null".to_owned());
        let values = self
            .values
            .iter()
            .map(|value| match (value.sum, value.show) {
                (Sum::Count | Sum::Average, _) | (_, Show::Share) => "null".into(),
                _ => question_name(value.column.as_deref().unwrap_or_default()),
            });
        let all: Vec<_> = fields.chain(values).collect();
        format!(
            "select {} from {}",
            all.join(", "),
            question_name(&self.from)
        )
    }

    /// The same for fewer of its fields.
    pub(crate) fn grouped(&self, fields: &[usize]) -> Self {
        let fields = fields.iter().map(|at| self.fields[*at].clone());
        Self {
            fields: fields.collect(),
            order: Vec::new(),
            ..self.clone()
        }
    }

    /// What there is of a column to choose from.
    pub(crate) fn values_of(from: &str, of: &Of) -> String {
        let from = question_name(from);
        format!("select distinct {} from {from} order by 1", of.number())
    }

    /// The rows of its source behind what it says for some values of its fields.
    pub fn behind(&self, values: &[(usize, Input)]) -> Self {
        let mut all = Self {
            fields: Vec::new(),
            values: Vec::new(),
            order: Vec::new(),
            ..self.clone()
        };
        for (field, value) in values {
            let mut of = self.fields[*field].of.clone();
            let item = Item::of(value);
            let number = |text: &str| Item::Number(text.parse().unwrap_or_default());
            let item = match (of.part, item) {
                (Part::Year, Item::Text(text)) => number(&text),
                (Part::Quarter, Item::Text(text)) => number(text.trim_start_matches("Qtr")),
                (Part::Month, Item::Text(text)) => {
                    let at = MONTHS.find(&text).unwrap_or_default();
                    Item::Number((at / 3 + 1) as f64)
                }
                (_, item) => item,
            };
            of.has_blanks |= *value == Input::Empty;
            all.filters.push(Filter {
                of,
                is_not: false,
                items: vec![item],
            });
        }
        all
    }

    pub fn write(&self) -> String {
        let mut columns = Vec::new();
        for field in &self.fields {
            let of = field.of.write();
            columns.push(match field.is_plain() {
                true => of,
                false => format!("{of} as {}", question_name(&field.name)),
            });
        }
        for value in &self.values {
            let name = question_name(&value.name);
            columns.push(format!("{} as {name}", self.shown(value)));
        }
        if columns.is_empty() {
            columns.push("*".into());
        }
        // Several long ones each get a line.
        let line = columns.join(", ");
        let columns = match line.len() > 80 {
            true => format!("\n  {}", columns.join(",\n  ")),
            false => format!(" {line}"),
        };
        let mut text = format!("select{columns}\nfrom {}", question_name(&self.from));
        let mut filters = written_filters(&self.filters);
        if let Some(first) = &self.first {
            let own = match filters.is_empty() {
                true => String::new(),
                false => format!(" where {}", filters.join(" and ")),
            };
            filters.push(first.write(&self.from, &own));
        }
        for (index, filter) in filters.iter().enumerate() {
            let word = if index == 0 { "where" } else { "  and" };
            text += &format!("\n{word} {filter}");
        }
        if !self.fields.is_empty() {
            let names: Vec<_> = self.fields.iter().map(|f| question_name(&f.name)).collect();
            text += &format!("\ngroup by {}", names.join(", "));
        }
        let order = (0..self.fields.len()).zip(&self.order);
        let order: Vec<_> = order
            .flat_map(|(field, order)| self.order_by(field, *order))
            .collect();
        if !order.is_empty() {
            text += &format!("\norder by {}", order.join(", "));
        }
        text
    }

    /// `None` for one that cannot be asked by choosing.
    pub fn read(text: &str) -> Option<Self> {
        let mut words = Words::cut(text)?;
        words.take("select")?;
        let (mut fields, mut values) = (Vec::new(), Vec::new());
        // What is said of the rows before each, which the other parts have to say too.
        let mut windows = Vec::new();
        if words.take("*").is_none() {
            loop {
                match words.value() {
                    Some((mut value, window)) => {
                        value.name = words.name_after()?.unwrap_or(value.name);
                        values.push(value);
                        windows.push(window);
                    }
                    None => {
                        // The rows are at the left of the values.
                        values.is_empty().then_some(())?;
                        let of = words.of()?;
                        let named = words.name_after()?;
                        let name = match named {
                            Some(name) => name,
                            None if of.part == Part::Whole && !of.has_blanks => of.column.clone(),
                            None => return None,
                        };
                        fields.push(Field { of, name });
                    }
                }
                if words.take(",").is_none() {
                    break;
                }
            }
        }
        words.take("from")?;
        let from = words.name()?;
        let mut first = None;
        let mut filters = Vec::new();
        if words.take("where").is_some() {
            loop {
                match words.first() {
                    Some((own, of, before)) => {
                        // It is one of those that the others leave, and the last one said.
                        (same(&of, &from) && before == filters).then_some(())?;
                        first = Some(own);
                        break;
                    }
                    None => filters.push(words.filter()?),
                }
                if words.take("and").is_none() {
                    break;
                }
            }
        }
        if !fields.is_empty() {
            (words.take("group").is_some() && words.take("by").is_some()).then_some(())?;
        }
        for index in 0..fields.len() {
            if index > 0 {
                words.take(",")?;
            }
            let field: &Field = &fields[index];
            let is_same = words.number() == Some(index as f64 + 1.)
                || words.is(|words| words.of().is_some_and(|of| of == field.of))
                || words.is(|words| words.name().is_some_and(|name| same(&name, &field.name)));
            is_same.then_some(())?;
        }
        let mut question = Question {
            from,
            fields,
            values,
            filters,
            first,
            order: Vec::new(),
        };
        if words.take("order").is_some() {
            words.take("by")?;
            question.order = words.order(&question)?;
        }
        _ = words.take(";");
        let is_same = |(value, window): (&Value, Vec<Word>)| {
            let own = match value.show {
                Show::Running => question.running(),
                _ => String::new(),
            };
            Words::cut(&own).is_some_and(|own| alike(&own.all, &window))
        };
        let are_same = question.values.iter().zip(windows).all(is_same);
        (words.at == words.all.len() && are_same).then_some(question)
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether two say the same, in whatever letters where these mean nothing.
fn alike(a: &[Word], b: &[Word]) -> bool {
    let is_same = |(a, b): (&Word, &Word)| match (a, b) {
        (Word::Plain(a, _), Word::Plain(b, _)) => a == b,
        (Word::Plain(_, a), Word::Quoted(b)) | (Word::Quoted(a), Word::Plain(_, b)) => same(a, b),
        (a, b) => a == b,
    };
    a.len() == b.len() && a.iter().zip(b).all(is_same)
}

#[derive(Clone, Debug, PartialEq)]
enum Word {
    /// A word, in small letters to know those of the language, and as it is.
    Plain(String, String),
    Quoted(String),
    Text(String),
    Number(f64),
    Sign(String),
}

struct Words {
    all: Vec<Word>,
    at: usize,
}

impl Words {
    fn cut(text: &str) -> Option<Self> {
        let mut all = Vec::new();
        let mut rest = text.trim();
        while let Some(first) = rest.chars().next() {
            let length = |is: fn(char) -> bool| {
                let end = rest.find(|c| !is(c));
                end.unwrap_or(rest.len())
            };
            let end = match first {
                '"' | '\'' => {
                    let mut end = 1;
                    loop {
                        end += rest[end..].find(first)? + 1;
                        if !rest[end..].starts_with(first) {
                            break;
                        }
                        end += 1;
                    }
                    let twice = first.to_string().repeat(2);
                    let inside = rest[1..end - 1].replace(&twice, &first.to_string());
                    all.push(match first {
                        '"' => Word::Quoted(inside),
                        _ => Word::Text(inside),
                    });
                    end
                }
                c if c.is_ascii_digit() => {
                    let end = length(|c| c.is_ascii_digit() || c == '.');
                    all.push(Word::Number(rest[..end].parse().ok()?));
                    end
                }
                c if c.is_alphabetic() || c == '_' => {
                    let end = length(|c| c.is_alphanumeric() || c == '_');
                    all.push(Word::Plain(rest[..end].to_lowercase(), rest[..end].into()));
                    end
                }
                _ => {
                    let two = ["||", "<>", "!=", "--", "/*"];
                    let two = two.into_iter().find(|two| rest.starts_with(two));
                    // A remark would be lost.
                    if matches!(two, Some("--" | "/*")) {
                        return None;
                    }
                    let end = two.map_or(first.len_utf8(), str::len);
                    all.push(Word::Sign(rest[..end].into()));
                    end
                }
            };
            rest = rest[end..].trim_start();
        }
        Some(Self { all, at: 0 })
    }

    fn take(&mut self, word: &str) -> Option<()> {
        let is_there = match self.all.get(self.at)? {
            Word::Plain(own, _) | Word::Sign(own) => own == word,
            _ => false,
        };
        self.at += usize::from(is_there);
        is_there.then_some(())
    }

    /// Goes on only if it is there whole.
    fn whole<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let at = self.at;
        let found = read(self);
        if found.is_none() {
            self.at = at;
        }
        found
    }

    fn is(&mut self, read: impl FnOnce(&mut Self) -> bool) -> bool {
        self.whole(|words| read(words).then_some(())).is_some()
    }

    fn name(&mut self) -> Option<String> {
        const WORDS: [&str; 16] = [
            "select", "from", "where", "group", "order", "by", "as", "and", "or", "not", "in",
            "case", "distinct", "limit", "having", "join",
        ];
        let name = match self.all.get(self.at)? {
            Word::Plain(word, name) if !WORDS.contains(&word.as_str()) => name.clone(),
            Word::Quoted(name) => name.clone(),
            _ => return None,
        };
        self.at += 1;
        Some(name)
    }

    fn name_after(&mut self) -> Option<Option<String>> {
        match self.take("as") {
            Some(()) => self.name().map(Some),
            None => Some(None),
        }
    }

    fn number(&mut self) -> Option<f64> {
        let Some(Word::Number(number)) = self.all.get(self.at) else {
            return None;
        };
        self.at += 1;
        Some(*number)
    }

    fn item(&mut self) -> Option<Item> {
        if let Some(Word::Text(text)) = self.all.get(self.at) {
            self.at += 1;
            return Some(Item::Text(text.clone()));
        }
        self.whole(|words| {
            let sign = if words.take("-").is_some() { -1. } else { 1. };
            Some(Item::Number(words.number()? * sign))
        })
    }

    /// Goes over these words if they are next.
    fn same_as(&mut self, text: &str) -> bool {
        let next = Self::cut(text).map(|next| next.all).unwrap_or_default();
        let own = self.all.get(self.at..self.at + next.len());
        let is_next = own.is_some_and(|own| alike(own, &next));
        self.at += if is_next { next.len() } else { 0 };
        is_next
    }

    /// What stands in brackets, whole.
    fn inside(&mut self) -> Option<Vec<Word>> {
        self.take("(")?;
        let from = self.at;
        let mut open = 1;
        while open > 0 {
            match self.all.get(self.at)? {
                Word::Sign(sign) if sign == "(" => open += 1,
                Word::Sign(sign) if sign == ")" => open -= 1,
                _ => {}
            }
            self.at += 1;
        }
        Some(self.all[from..self.at - 1].to_vec())
    }

    /// `sum(Total)`, its share or its running total, with what that says of the other rows.
    fn value(&mut self) -> Option<(Value, Vec<Word>)> {
        let running = self.whole(|words| {
            words.take("sum")?;
            words.take("(")?;
            let value = words.added()?;
            words.take(")")?;
            words.take("over")?;
            let is_sum = matches!(value.sum, Sum::Sum | Sum::Count);
            is_sum.then_some((value, words.inside()?))
        });
        if let Some((value, window)) = running {
            let show = Show::Running;
            return Some((Value { show, ..value }, window));
        }
        let value = self.added()?;
        let share = format!("* 1.0 / {}", value.over(""));
        let is_sum = matches!(value.sum, Sum::Sum | Sum::Count);
        let show = match is_sum && self.same_as(&share) {
            true => Show::Share,
            false => Show::Plain,
        };
        Some((Value { show, ..value }, Vec::new()))
    }

    /// `Client in (select Client from Payments group by Client order by sum(Total) desc limit 10)`
    fn first(&mut self) -> Option<(First, String, Vec<Filter>)> {
        self.whole(|words| {
            let of = words.of_number()?;
            words.take("in")?;
            words.take("(")?;
            words.take("select")?;
            (words.of_number()? == of).then_some(())?;
            words.take("from")?;
            let from = words.name()?;
            let mut filters = Vec::new();
            if words.take("where").is_some() {
                loop {
                    filters.push(words.filter()?);
                    if words.take("and").is_none() {
                        break;
                    }
                }
            }
            words.take("group")?;
            words.take("by")?;
            (words.of_number()? == of).then_some(())?;
            words.take("order")?;
            words.take("by")?;
            let by = words.added()?;
            let is_least = words.take("desc").is_none();
            words.take("limit")?;
            let count = words.number()?;
            words.take(")")?;
            let first = First {
                of,
                count: count as u32,
                by: (by.sum, by.column),
                is_least,
            };
            Some((first, from, filters))
        })
    }

    fn added(&mut self) -> Option<Value> {
        self.whole(|words| {
            let sums = SUMS.iter();
            let (sum, name, ..) = sums
                .copied()
                .find(|(_, name, ..)| words.take(name).is_some())?;
            words.take("(")?;
            let column = match sum == Sum::Count && words.take("*").is_some() {
                true => None,
                false => Some(words.name()?),
            };
            words.take(")")?;
            Some(Value {
                name: format!("{name}({})", column.as_deref().unwrap_or("*")),
                column,
                sum,
                show: Show::Plain,
            })
        })
    }

    /// Words that are always the same around the name of a column.
    fn around(&mut self, text: &str) -> Option<String> {
        self.whole(|words| {
            let mut column = None;
            for word in Words::cut(text)?.all {
                if word == Word::Plain("column".into(), "column".into()) {
                    column = words.name();
                    column.as_ref()?;
                    continue;
                }
                let there = words.all.get(words.at)?;
                let is_same = match (&word, there) {
                    (Word::Plain(a, _), Word::Plain(b, _)) => a == b,
                    (a, b) => a == b,
                };
                is_same.then(|| words.at += 1)?;
            }
            column
        })
    }

    fn of(&mut self) -> Option<Of> {
        let blank = format!("coalesce(column, '{BLANK}')");
        let month = format!("substr('{MONTHS}', strftime('%m', column) * 3 - 2, 3)");
        for (part, text) in [
            (Part::Month, month.as_str()),
            (Part::Quarter, "'Qtr' || ((strftime('%m', column) + 2) / 3)"),
            (Part::Year, "strftime('%Y', column)"),
            (Part::MonthOfYear, "strftime('%Y-%m', column)"),
            (Part::Whole, blank.as_str()),
            (Part::Whole, "column"),
        ] {
            if let Some(column) = self.around(text) {
                return Some(Of {
                    column,
                    part,
                    has_blanks: part == Part::Whole && text != "column",
                });
            }
        }
        None
    }

    /// As it is compared and put in order.
    fn of_number(&mut self) -> Option<Of> {
        for (part, text) in [
            (Part::Month, "strftime('%m', column) + 0"),
            (Part::Quarter, "(strftime('%m', column) + 2) / 3"),
            (Part::Year, "strftime('%Y', column) + 0"),
        ] {
            if let Some(column) = self.around(text) {
                return Some(Of {
                    column,
                    part,
                    has_blanks: false,
                });
            }
        }
        self.of()
            .filter(|of| matches!(of.part, Part::Whole | Part::MonthOfYear))
    }

    fn filter(&mut self) -> Option<Filter> {
        let of = self.of_number()?;
        if self.take("=").is_some() {
            let items = vec![self.item()?];
            return Some(Filter {
                of,
                is_not: false,
                items,
            });
        }
        if self.take("<>").is_some() || self.take("!=").is_some() {
            let items = vec![self.item()?];
            return Some(Filter {
                of,
                is_not: true,
                items,
            });
        }
        let is_not = self.take("not").is_some();
        self.take("in")?;
        self.take("(")?;
        let mut items = Vec::new();
        while self.take(")").is_none() {
            if !items.is_empty() {
                self.take(",")?;
            }
            items.push(self.item()?);
        }
        Some(Filter { of, is_not, items })
    }

    fn order(&mut self, question: &Question) -> Option<Vec<Order>> {
        let (fields, values) = (&question.fields, &question.values);
        let mut order: Vec<Order> = Vec::new();
        while order.len() < fields.len() {
            if !order.is_empty() && self.take(",").is_none() {
                break;
            }
            let field = &fields[order.len()];
            let is_field = |words: &mut Self| {
                // The names of months are in another order than the months.
                let month = |words: &mut Self| words.around("strftime('%m', column)");
                words.is(|words| words.of_number().is_some_and(|of| of == field.of))
                    || field.of.part == Part::Month
                        && words.is(|words| month(words).as_ref() == Some(&field.of.column))
                    || field.of.part != Part::Month
                        && words
                            .is(|words| words.name().is_some_and(|name| same(&name, &field.name)))
            };
            if field.of.has_blanks {
                let empty = format!("{} is null,", question_name(&field.of.column));
                self.same_as(&empty);
            }
            let mut one = Order::default();
            let mut in_all = values
                .iter()
                .map(|value| question.in_all(order.len(), value));
            if fields.len() > 1
                && let Some(at) = in_all.position(|all| self.same_as(&all))
            {
                one.by_value = Some(at);
                one.is_down = self.take("desc").is_some();
                self.take(",")?;
                let own = fields[order.len()].order(Order::default());
                self.same_as(&own.join(", ")).then_some(())?;
                order.push(one);
                continue;
            }
            if !is_field(self) {
                // By a value, which makes sense for the only field.
                let name = self.whole(|words| words.added().map(|value| value.name));
                let name = name.or_else(|| self.name())?;
                let at = values.iter().position(|value| same(&value.name, &name))?;
                (fields.len() == 1).then_some(())?;
                one.by_value = Some(at);
                one.is_down = self.take("desc").is_some();
                _ = !one.is_down && self.take("asc").is_some();
                if self.take(",").is_some() {
                    is_field(self).then_some(())?;
                }
                order.push(one);
                break;
            }
            if self.take("collate").is_some() {
                self.take("nocase")?;
                one.no_case = true;
            }
            one.is_down = self.take("desc").is_some();
            _ = !one.is_down && self.take("asc").is_some();
            order.push(one);
        }
        (order.len() == fields.len()).then_some(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_read_as_it_is_written() {
        let of = |column: &str, part, has_blanks| Of {
            column: column.into(),
            part,
            has_blanks,
        };
        let field = |of: Of, name: &str| Field {
            of,
            name: name.into(),
        };
        let value = |column: Option<&str>, sum, name: &str| Value {
            column: column.map(Into::into),
            sum,
            show: Show::Plain,
            name: name.into(),
        };
        let question = Question {
            from: "Production Dataset".into(),
            fields: vec![
                field(of("Day", Part::Year, false), "Years"),
                field(of("Day", Part::Quarter, false), "Quarters"),
                field(of("Day", Part::Month, false), "Months"),
                field(of("Region", Part::Whole, true), "Region"),
                field(of("Order", Part::Whole, false), "Order"),
            ],
            values: vec![
                value(Some("Total"), Sum::Sum, "Sum of Total"),
                value(None, Sum::Count, "Rows"),
            ],
            filters: vec![
                Filter {
                    of: of("Day", Part::Month, false),
                    is_not: false,
                    items: vec![Item::Number(7.), Item::Number(8.)],
                },
                Filter {
                    of: of("Age Group", Part::Whole, true),
                    is_not: true,
                    items: vec![Item::Text("It's".into()), Item::Number(-2.5)],
                },
            ],
            first: None,
            order: vec![
                Order::default(),
                Order {
                    is_down: true,
                    ..Default::default()
                },
                Order::default(),
                Order::default(),
                Order {
                    no_case: true,
                    ..Default::default()
                },
            ],
        };
        let text = question.write();
        assert_eq!(Question::read(&text), Some(question), "{text}");
        let one = Question::read(
            "select Client, sum(Total) as Due from Payments where Status = 'Open' group by Client order by Due desc",
        );
        let one = one.expect("a pivot table can ask it");
        assert_eq!(
            one.write(),
            "select Client, sum(Total) as Due\nfrom Payments\nwhere Status in ('Open')\n\
             group by Client\norder by Due desc, Client"
        );
        let month = format!(
            "select substr('{MONTHS}', strftime('%m', Day) * 3 - 2, 3) as Month, sum(Total) as Due from Payments group by Month order by"
        );
        assert!(Question::read(&format!("{month} strftime('%m', Day)")).is_some());
        assert_eq!(Question::read(&format!("{month} Month")), None);
        for text in [
            "select *\nfrom Payments\nwhere Status in ('Open')",
            "select *\nfrom Payments\nwhere Status in ()",
            "select Client\nfrom Payments\ngroup by Client",
            "select sum(Total) as Due\nfrom Payments",
            "select Client, sum(Total) * 1.0 / sum(sum(Total)) over () as Share\nfrom Payments\ngroup by Client",
            "select Client, strftime('%Y-%m', Day) as Month, sum(count(*)) over (partition by Client order by strftime('%Y-%m', Day)) as So\n\
             from Payments\ngroup by Client, Month\norder by Client, Month",
            "select Region, Client, avg(Total) as Mean\nfrom Payments\nwhere Status in ('Open')\n  \
             and Client in (select Client from Payments where Status in ('Open') group by Client order by sum(Total) desc limit 10)\n\
             group by Region, Client\norder by Region, sum(sum(Total)) over (partition by Region, Client) / \
             sum(count(Total)) over (partition by Region, Client) desc, Client",
        ] {
            let question = Question::read(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(
                question.write().replace("\n  ", " ").replace("select ", ""),
                text.replace("\n  ", " ").replace("select ", "")
            );
        }
        for other in [
            "select Client, sum(Total * 2) as Due from Payments group by Client",
            "select Client, sum(Total) as Due from Payments where Total > 2 group by Client",
            "select Client, sum(Total) as Due from Payments group by Client limit 3",
            "select Client, sum(Total) as Due from Payments join Terms group by Client",
            "select Client, Day, sum(Total) as Due from Payments group by Client",
        ] {
            assert_eq!(Question::read(other), None, "{other}");
        }
    }
}
