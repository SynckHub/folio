//! What a condition can ask about a cell without writing a formula, and the formula that each of
//! them is. Excel has a kind of rule for each: here all are formulas, and are known by how they
//! are written.

/// Where days lie, from today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Yesterday,
    Today,
    Tomorrow,
    Last7Days,
    Next7Days,
    LastWeek,
    ThisWeek,
    NextWeek,
    LastMonth,
    ThisMonth,
    NextMonth,
    LastYear,
    ThisYear,
    NextYear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Greater,
    AtLeast,
    Less,
    AtMost,
    Between,
    NotBetween,
    Equal,
    NotEqual,
    /// These four have a text, and not a formula.
    Contains,
    NotContains,
    Begins,
    Ends,
    During(Period),
    /// Among all the cells.
    Highest,
    Lowest,
    HighestPart,
    LowestPart,
    AboveAverage,
    BelowAverage,
    Repeated,
    Once,
    Empty,
    Filled,
    Error,
}

impl Period {
    pub const ALL: [Self; 14] = [
        Self::Today,
        Self::Yesterday,
        Self::Tomorrow,
        Self::Last7Days,
        Self::Next7Days,
        Self::ThisWeek,
        Self::LastWeek,
        Self::NextWeek,
        Self::ThisMonth,
        Self::LastMonth,
        Self::NextMonth,
        Self::ThisYear,
        Self::LastYear,
        Self::NextYear,
    ];

    fn formula(self, cell: &str) -> String {
        let day = format!("INT({cell})");
        let days =
            |after: &str, until: &str| format!("AND({day}>TODAY(){after},{day}<=TODAY(){until})");
        // A week starts on Sunday, as in Excel.
        let week = |after: &str, until: &str| {
            days(
                &format!("-WEEKDAY(TODAY()){after}"),
                &format!("-WEEKDAY(TODAY()){until}"),
            )
        };
        let month =
            |then: &str| format!("AND(MONTH({cell})=MONTH({then}),YEAR({cell})=YEAR({then}))");
        let year = |more: &str| format!("YEAR({cell})=YEAR(TODAY()){more}");
        let is_then = match self {
            Self::Yesterday => format!("{day}=TODAY()-1"),
            Self::Today => format!("{day}=TODAY()"),
            Self::Tomorrow => format!("{day}=TODAY()+1"),
            Self::Last7Days => days("-7", ""),
            Self::Next7Days => days("-1", "+6"),
            Self::LastWeek => week("-7", ""),
            Self::ThisWeek => week("", "+7"),
            Self::NextWeek => week("+7", "+14"),
            Self::LastMonth => month("EDATE(TODAY(),-1)"),
            Self::ThisMonth => month("TODAY()"),
            Self::NextMonth => month("EDATE(TODAY(),1)"),
            Self::LastYear => year("-1"),
            Self::ThisYear => year(""),
            Self::NextYear => year("+1"),
        };
        // Heads of columns are texts.
        format!("IF(ISNUMBER({cell}),{is_then},FALSE)")
    }
}

/// The cell that is asked about, and all that it is among, as a formula names them.
#[derive(Clone, Debug, PartialEq)]
pub struct Among {
    pub cell: String,
    pub all: Vec<String>,
}

/// What stands for a value while one is looked for.
const VALUES: [&str; 2] = ["\u{1}", "\u{2}"];

impl Ask {
    /// In the order in which a formula is known by them: `<>` before `<`.
    const ALL: [Self; 22] = [
        Self::NotEqual,
        Self::AtLeast,
        Self::AtMost,
        Self::Greater,
        Self::Less,
        Self::Equal,
        Self::Between,
        Self::NotBetween,
        Self::Contains,
        Self::NotContains,
        Self::Begins,
        Self::Ends,
        Self::Highest,
        Self::Lowest,
        Self::HighestPart,
        Self::LowestPart,
        Self::AboveAverage,
        Self::BelowAverage,
        Self::Repeated,
        Self::Once,
        Self::Filled,
        Self::Error,
    ];

    /// How many values it needs.
    pub fn values(self) -> usize {
        match self {
            Self::Between | Self::NotBetween => 2,
            Self::During(_)
            | Self::AboveAverage
            | Self::BelowAverage
            | Self::Repeated
            | Self::Once
            | Self::Empty
            | Self::Filled
            | Self::Error => 0,
            _ => 1,
        }
    }

    pub fn is_about_text(self) -> bool {
        matches!(
            self,
            Self::Contains | Self::NotContains | Self::Begins | Self::Ends
        )
    }

    /// With values as a formula has them, or the text itself for those that have one.
    pub fn formula(self, among: &Among, [a, b]: [&str; 2]) -> String {
        let cell = &among.cell;
        let all = among.all.join(",");
        let place = match among.all.len() {
            1 => all.clone(),
            _ => format!("({all})"),
        };
        let text = a.replace('"', "\"\"");
        let length = a.chars().count();
        let extreme = |function: &str, sign: &str, is_part: bool| {
            let count = match is_part {
                true => format!("MAX(1,INT(COUNT({all})*{a}/100))"),
                false => format!("MIN({a},COUNT({all}))"),
            };
            format!("AND(ISNUMBER({cell}),{cell}{sign}{function}({place},{count}))")
        };
        let count = || {
            let counts = among.all.iter();
            let counts = counts.map(|all| format!("COUNTIF({all},{cell})"));
            counts.collect::<Vec<_>>().join("+")
        };
        match self {
            Self::Greater => format!("{cell}>{a}"),
            Self::AtLeast => format!("{cell}>={a}"),
            Self::Less => format!("{cell}<{a}"),
            Self::AtMost => format!("{cell}<={a}"),
            Self::Between => format!("AND({cell}>={a},{cell}<={b})"),
            Self::NotBetween => format!("OR({cell}<{a},{cell}>{b})"),
            Self::Equal => format!("{cell}={a}"),
            Self::NotEqual => format!("{cell}<>{a}"),
            Self::Contains => format!("ISNUMBER(SEARCH(\"{text}\",{cell}))"),
            Self::NotContains => format!("ISERROR(SEARCH(\"{text}\",{cell}))"),
            Self::Begins => format!("LEFT({cell},{length})=\"{text}\""),
            Self::Ends => format!("RIGHT({cell},{length})=\"{text}\""),
            Self::During(period) => period.formula(cell),
            Self::Highest => extreme("LARGE", ">=", false),
            Self::Lowest => extreme("SMALL", "<=", false),
            Self::HighestPart => extreme("LARGE", ">=", true),
            Self::LowestPart => extreme("SMALL", "<=", true),
            Self::AboveAverage => format!("AND(ISNUMBER({cell}),{cell}>AVERAGE({all}))"),
            Self::BelowAverage => format!("AND(ISNUMBER({cell}),{cell}<AVERAGE({all}))"),
            Self::Repeated => format!("AND({cell}<>\"\",{}>1)", count()),
            Self::Once => format!("AND({cell}<>\"\",{}=1)", count()),
            Self::Empty => format!("{cell}=\"\""),
            Self::Filled => format!("{cell}<>\"\""),
            Self::Error => format!("ISERROR({cell})"),
        }
    }

    /// The question that a formula is, with its values, if it is one of these.
    pub fn read(formula: &str, among: &Among) -> Option<(Self, [String; 2])> {
        let none = || [String::new(), String::new()];
        let whole = |ask: &Self| ask.formula(among, [""; 2]) == formula;
        let periods = Period::ALL.map(Self::During);
        let plain = [Self::Empty, Self::Filled].into_iter().chain(periods);
        if let Some(ask) = plain.into_iter().find(whole) {
            return Some((ask, none()));
        }
        Self::ALL.into_iter().find_map(|ask| {
            if ask.values() == 0 {
                return whole(&ask).then(|| (ask, none()));
            }
            let shape = ask.formula(among, VALUES);
            // How long the text is stands before it.
            if let Self::Begins | Self::Ends = ask {
                let shape = shape.replacen(",1)=", ",\u{3})=", 1);
                let (start, _) = shape.split_once('\u{3}')?;
                let (length, rest) = formula.strip_prefix(start)?.split_once(")=\"")?;
                let text = one_text(rest.strip_suffix('"')?)?;
                let is_same = length == text.chars().count().to_string();
                return is_same.then(|| (ask, [text, String::new()]));
            }
            let (start, rest) = shape.split_once(VALUES[0])?;
            let inside = formula.strip_prefix(start)?;
            let [first, second] = match rest.split_once(VALUES[1]) {
                Some((middle, end)) => {
                    let (first, second) = inside.strip_suffix(end)?.split_once(middle)?;
                    [first, second]
                }
                None => [inside.strip_suffix(rest)?, ""],
            };
            if ask.is_about_text() {
                return Some((ask, [one_text(first)?, String::new()]));
            }
            let is_one = is_one_value(first) && (ask.values() == 1 || is_one_value(second));
            is_one.then(|| (ask, [first.to_owned(), second.to_owned()]))
        })
    }
}

/// What is between the quotes of a text, if it is only one.
fn one_text(inside: &str) -> Option<String> {
    let text = inside.replace("\"\"", "\"");
    (text.replace('"', "\"\"") == inside).then_some(text)
}

/// Where a comma or a comparison is in a formula that is not inside of something: of a text, of
/// brackets or of the name of a column.
fn signs(text: &str) -> Vec<(usize, char)> {
    let mut found = Vec::new();
    let (mut depth, mut is_text, mut is_name) = (0, false, false);
    for (at, c) in text.char_indices() {
        match c {
            ']' if is_name => is_name = false,
            _ if is_name => {}
            '"' => is_text = !is_text,
            _ if is_text => {}
            '[' => is_name = true,
            '(' | '{' => depth += 1,
            ')' | '}' => depth -= 1,
            ',' | '=' | '<' | '>' if depth == 0 => found.push((at, c)),
            _ => {}
        }
    }
    found
}

/// Whether nothing but a value is there: no comparison, and nothing more after a comma.
fn is_one_value(text: &str) -> bool {
    !text.is_empty() && signs(text).is_empty()
}

/// The formula that leaves out a cell with a value that is not one of these, or that is, as
/// `is_out` says. The values are as a formula has them.
pub fn leaves_out(cell: &str, values: &[String], is_out: bool) -> String {
    let (sign, function) = match is_out {
        true => ("=", "OR"),
        false => ("<>", "AND"),
    };
    let each: Vec<_> = values.iter().map(|v| format!("{cell}{sign}{v}")).collect();
    match &each[..] {
        [one] => one.clone(),
        all => format!("{function}({})", all.join(",")),
    }
}

/// The other way.
pub fn values_left_out(formula: &str, cell: &str) -> Option<(Vec<String>, bool)> {
    let inside = |function: &str| formula.strip_prefix(function)?.strip_suffix(')');
    let (parts, is_out) = match (inside("AND("), inside("OR(")) {
        (Some(parts), _) => (parts, false),
        (_, Some(parts)) => (parts, true),
        _ => (formula, !formula.starts_with(&format!("{cell}<>"))),
    };
    let start = format!("{cell}{}", if is_out { "=" } else { "<>" });
    let mut commas = signs(parts);
    commas.retain(|(_, c)| *c == ',');
    let ends = commas.iter().map(|(at, _)| *at).chain([parts.len()]);
    let mut from = 0;
    let values = ends.map(|end| {
        let part = &parts[std::mem::replace(&mut from, end + 1)..end];
        let value = part.strip_prefix(&start)?;
        is_one_value(value).then(|| value.to_owned())
    });
    let values: Vec<String> = values.collect::<Option<_>>()?;
    Some((values, is_out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_formula_is_known_by_what_it_asks() {
        let among = Among {
            cell: "$D4".into(),
            all: vec!["$D$4:$D$9".into()],
        };
        let periods = Period::ALL.map(Ask::During);
        let all = Ask::ALL.into_iter().chain(periods).chain([Ask::Empty]);
        for ask in all {
            let values = match (ask.is_about_text(), ask.values()) {
                (true, _) => ["é \"(,", ""],
                (_, 0) => ["", ""],
                (_, 1) => ["DATE(2026,1,31)", ""],
                _ => ["\"a,b\"", "Rate!A1*2"],
            };
            let formula = ask.formula(&among, values);
            let read = Ask::read(&formula, &among);
            assert_eq!(read, Some((ask, values.map(String::from))), "{formula}");
        }
        for formula in [
            "$D40>1",
            "AND($D4>=1,$D4<=2,$D4<>1.5)",
            "$D4>1>2",
            "$D4>",
            "D4>1",
        ] {
            assert_eq!(Ask::read(formula, &among), None, "{formula}");
        }
    }

    #[test]
    fn values_that_are_left_out_are_read_again() {
        let values = ["\"a, \"\"b\"\")\"", "-5", "DATE(2026,1,2)", "\"\"", "TRUE"];
        for cell in ["$D4", "[Size 10\", in]"] {
            for count in 1..=values.len() {
                for is_out in [true, false] {
                    let values: Vec<_> = values[..count].iter().map(|v| v.to_string()).collect();
                    let formula = leaves_out(cell, &values, is_out);
                    let read = values_left_out(&formula, cell);
                    assert_eq!(read, Some((values, is_out)), "{formula}");
                }
            }
        }
        assert_eq!(values_left_out("OR(A1=1,B1=2)", "A1"), None);
        assert_eq!(values_left_out("NOT(A1=1)", "A1"), None);
    }
}
