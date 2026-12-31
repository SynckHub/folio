//! What an assistant wrote that Folio would print as it stands: Markdown, HTML
//! and codes it made up. It learns this right after the edit and corrects it.
use std::{
    collections::{HashMap, HashSet},
    io, iter,
    sync::LazyLock,
};

use folio_format::{
    Document, Evaluation, FieldValue, Fields, FormulaResult, HouseStyle, Kind, LevelLook, Lists,
    Measure, Node, Resources, numbers_of_lines, parse,
};
use regex::Regex;
use sheet_links::windows::{Windows, WithSheets};
use slide_format::Deck;

use crate::{
    explorer::properties::{page_choices, page_default, page_label, written, written_hint},
    l10n::tr,
};

/// A field stands in a file, whose name is the first word of its own.
pub fn has_file(name: &str) -> Result<(), String> {
    if name.contains('.') || page_label(name).is_some() {
        return Ok(());
    }
    Err(format!(
        "{name} is not a setting, and a field starts with the name of its file. Call it deal.{name}, or another subject than deal, in the text and here."
    ))
}

/// Give a page setting or a field a value. `is_used` says whether a document
/// has a field with a name.
pub fn set(
    fields: &mut Fields,
    name: &str,
    value: &str,
    is_used: impl FnOnce(&str) -> bool,
) -> Result<String, String> {
    let value = value.trim();
    // An empty one is as if it was not there.
    let takes = match name {
        _ if value.is_empty() => None,
        "list_spacing" => {
            let points = Measure::read_points(value, &HouseStyle::PARAGRAPH_SPACINGS);
            let takes = "a number from 0 to 72, with at most one decimal";
            points.is_none().then_some(takes)
        }
        "hyphenation" => (value != "none").then_some("none, or empty for words that are broken"),
        _ if LevelLook::is_field(name) => LevelLook::whole(value)
            .is_none()
            .then_some("words such as size=20 color=accent bold=no align=center above=12 below=6"),
        _ => None,
    };
    if let Some(takes) = takes {
        return Err(format!("{name} is {takes}."));
    }
    let value = if let Some(choices) = page_choices(name) {
        let listed = choices.iter().any(|(choice, _)| *choice == value);
        let value = if listed {
            value.to_owned()
        } else if let Some(value) = written(name, value, fields) {
            value
        } else {
            let choices: Vec<_> = choices
                .iter()
                .map(|(choice, _)| format!("“{choice}”"))
                .collect();
            let hint = written_hint(name).map_or_else(String::new, |hint| format!(" {}", tr(hint)));
            return Err(format!("{name} is one of {}.{hint}", choices.join(", ")));
        };
        let now = fields.get(name).and_then(FieldValue::display);
        if now.unwrap_or(page_default(name)) == value {
            return Ok(format!("{name} already has that value."));
        }
        FieldValue::text(&value)
    } else {
        let field = fields.get(name);
        if field.is_some_and(|field| field.formula().is_some()) {
            return Err(format!(
                "{name} is calculated from other fields. Set those."
            ));
        }
        if let Some(source) = field.and_then(FieldValue::source) {
            return Err(format!(
                "{name} is what the sheets have in {source}. Change it there, and it follows."
            ));
        }
        if field.is_none() && page_label(name).is_none() && !is_used(name) {
            return Err(format!(
                "There is no setting named {name}, and no field with that name in the document."
            ));
        }
        has_file(name)?;
        let kind = field.map(|field| field.kind().clone()).unwrap_or_default();
        let form = kind.takes();
        FieldValue::from_input(kind, value).map_err(|_| format!("{name} is {form}."))?
    };
    // One that had no value has it at once.
    let had = fields
        .get(name)
        .is_some_and(|field| field.display().is_some());
    let is_there = !had && page_label(name).is_none();
    match fields.set_field(name, value) {
        Ok(true) => Ok(if is_there { "Set." } else { "Suggested." }.to_owned()),
        Ok(false) => Ok(format!("{name} already has that value.")),
        Err(_) => Err(format!("{name} cannot be the name of a field.")),
    }
}

/// The clause numbers that the last of these documents of a folio prints,
/// whole, by the index of their line. They go on from the documents before it.
pub fn numbers(documents: &[Document], lists: &Lists, fields: &Fields) -> HashMap<usize, String> {
    let numbers = numbers_of_lines(documents, lists, &fields.numbering_style());
    numbers.into_iter().last().unwrap_or_default()
}

const BARE: &str = "The lower half of the slide is empty. Fill it, unless it is meant so: larger text (size=24), or a row with {height=70%} and in it texts with a fill and vertical=middle.";

/// What is wrong on the slides of a presentation, and where.
pub fn slides(deck: &Deck, fields: &Fields, windows: &Windows) -> Vec<(String, String)> {
    let slides = deck.slides_of_lines();
    let from = &WithSheets {
        from: &Unseen(fields),
        windows,
        lists: &Lists::new(),
        alone: None,
    };
    let problems = folio_print::check_slides(deck, from).into_iter();
    let problems = problems.map(|problem| (problem.line, problem.message));
    let bare = folio_print::bare_slides(deck, from).into_iter();
    let bare = bare.map(|line| (line, BARE.to_owned()));
    let all = problems.chain(bare).map(|(line, message)| {
        let slide = slides.get(&line.saturating_sub(1));
        let slide = slide.map_or(String::new(), |slide| format!(" [{slide}]"));
        (format!("line {line}{slide}"), message)
    });
    all.collect()
}

/// The assistant has the fields, and only the names of the pictures.
struct Unseen<'a>(&'a Fields);

impl Resources for Unseen<'_> {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::PermissionDenied.into())
    }

    fn fields(&self) -> Option<&Fields> {
        Some(self.0)
    }
}

/// The names that a document gives its lines.
pub fn labels(text: &str) -> Vec<String> {
    let document = parse(text);
    document
        .labels()
        .map(|(label, _)| label.to_owned())
        .collect()
}

/// The problems that an edit brought in, for the assistant to correct. What the
/// user wrote is not its concern. `elsewhere` are the names that the other
/// documents of the folio have.
pub fn check(before: &str, after: &str, fields: &Fields, elsewhere: &[String]) -> String {
    let (before, after) = (parse(before), parse(after));
    // Numbers typed by hand are the user's way of numbering, or a slip.
    let typed = nodes(&before).any(|node| node.kind() == Kind::LiteralNumber);
    let numbers = nodes(&after)
        .filter(|node| !typed && node.kind() == Kind::LiteralNumber)
        .map(|node| Problem::new(&after, node, TYPED_NUMBER));
    let mut known = HashMap::<_, usize>::new();
    for problem in problems(&before, fields, elsewhere) {
        *known.entry(problem).or_default() += 1;
    }
    let mut new = problems(&after, fields, elsewhere);
    new.extend(numbers);
    new.retain(|problem| !take(known.get_mut(problem)));
    // One in a line that the edit changed was there before as well.
    let mut kept = HashMap::<_, usize>::new();
    for (problem, count) in known {
        *kept.entry(problem.advice).or_default() += count;
    }
    new.retain(|problem| !take(kept.get_mut(&problem.advice)));

    if new.is_empty() {
        return String::new();
    }
    let heading = "\nThis is not how Folio writes it. Correct it with another edit:";
    heading.to_owned() + &list(new)
}

/// Everything in a document that is wrong or not filled in yet.
pub fn review(text: &str, fields: &Fields, elsewhere: &[String]) -> String {
    let document = parse(text);
    let mut found = problems(&document, fields, elsewhere);
    let mut told = HashSet::new();
    for field in document.fields() {
        let is_open = fields.value(field.name).is_none()
            && fields.get(field.name).is_none_or(|f| f.formula().is_none());
        if is_open && told.insert(field.name) {
            let advice = format!("The field {{{{{}}}}} has no value yet.", field.name);
            found.push(Problem::new(&document, field.node, advice));
        }
    }
    list(found)
}

/// Each on a line, and alike ones once.
fn list(problems: Vec<Problem>) -> String {
    let mut found: Vec<(Problem, usize)> = Vec::new();
    for problem in problems {
        let alike = found
            .iter_mut()
            .find(|(one, _)| one.advice == problem.advice);
        match alike {
            Some((_, more)) => *more += 1,
            None => found.push((problem, 0)),
        }
    }
    let mut answer = String::new();
    for (Problem { advice, line }, more) in found {
        answer.push_str(&format!("\n- {advice} The line: “{line}”"));
        if more > 0 {
            answer.push_str(&format!(" and {more} more"));
        }
        answer.push('.');
    }
    answer
}

/// Count one off, if any are left.
fn take(left: Option<&mut usize>) -> bool {
    match left {
        Some(count) if *count > 0 => {
            *count -= 1;
            true
        }
        _ => false,
    }
}

#[derive(Eq, Hash, PartialEq)]
struct Problem {
    advice: String,
    line: String,
}

impl Problem {
    fn new(document: &Document, node: Node<'_>, advice: impl Into<String>) -> Self {
        Self::at(document, node.span().start, advice)
    }

    fn at(document: &Document, at: usize, advice: impl Into<String>) -> Self {
        let source = document.source();
        let start = source[..at].rfind('\n').map_or(0, |end| end + 1);
        let line = source[start..].lines().next().unwrap_or_default().trim();
        let mut chars = line.char_indices();
        let line = match chars.nth(80) {
            Some((end, _)) => format!("{}…", &line[..end]),
            None => line.to_owned(),
        };
        Self {
            advice: advice.into(),
            line,
        }
    }
}

const TYPED_NUMBER: &str = "A number typed by hand does not follow the others: start the line with “#.”. If it is not a clause number, put a backslash before it.";
const JOINED: &str = "“|<” joins a cell to the one on its left, and “|^” to one of the same width above it. There is none here.";
const COLUMN: &str =
    "A column is placed by {align=center} or {align=right} at the end of its “|=” heading cell.";
const LOST_CLAUSE: &str =
    "The empty line above took this out of its clause: remove that empty line.";

/// A whole line, by its text.
static LINES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    rules(&[
        (
            r"^(?:-{3,}|\*{3}|_{3}|={3,}|- - -|\* \* \*)$",
            "A line across the page is “[line]”.",
        ),
        (r"^[*+•] ", "A bullet starts with “- ”."),
        (
            r"^[*_\s]*(?:[¹²³⁰⁴-⁹]|\^\d+\^)",
            "Folio numbers the footnotes and prints them at the foot of the page: write “[footnote: its text]” in the sentence, where the number belongs.",
        ),
        (
            r"(?i)^(?:\[{1,2}|\\)(?:page ?-?break|new ?page|clear ?page|contents|toc|table of contents|(?:horizontal ?)?line)\]{0,2}$",
            "These are written exactly “[page break]”, “[contents]” and “[line]”, alone on the line with no space in front.",
        ),
    ])
});

/// Any text that is not inside code.
static TEXTS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    rules(&[
        (
            r"\{\s*(?:[.#:][^{}]*|[^{}]*=[^{}]*)\}",
            "This group in braces prints as it stands. The end of a line takes only {align=center}, {align=right}, {align=justify}, {color=red}, {font=Georgia}, {size=14} and {#name}, a name of lowercase letters, digits and “-”; [words]{color=red} is for some words; in a table, {align=center}, {align=right} and {width=30%} go at the end of a “|=” heading cell, for the whole column, and {fill=accent-20}, {color=red}, {top=thin} and {border=none} at the end of any cell, for that cell, or after the last “|” of a row, for the whole row. Every word has a “=”, with no space beside it, or is a #name.",
        ),
        (
            r"\[\^[^\]]*\]",
            "A footnote is written in its sentence, where its number belongs: “[footnote: its text]”.",
        ),
        (
            r"\{\{|\}\}",
            "A field is “{{name}}”: lowercase letters, digits, “_” and dots, with no spaces.",
        ),
        (
            r"(?i)</?(?:a|b|i|u|s|p|br|hr|em|strong|center|div|span|font|sup|sub|table|tr|td|th|ul|ol|li|h[1-6]|img)\b[^<>]*>|<!--|&(?:nbsp|amp|lt|gt|quot|[mn]dash|copy|#\d+);",
            "HTML prints as it stands.",
        ),
        (
            r"(?:^|[^\w\\])_[^_\s](?:[^_]*[^_\s])?_(?:$|\W)",
            "Italic is *words*, and __words__ is underlined.",
        ),
        (
            // The address after it may be a link of its own.
            r"\[[^\]]*\]\((?:[^)]*\)|$)",
            "This link prints as it stands. It is “[words](address)”, or “[](#name)” for a clause number, with no space in the address.",
        ),
        (
            r"^\s*\[[ xX]\] ",
            "A checkbox is ☐ or ☑ at the start of the line, in place of “- [ ]”.",
        ),
    ])
});

fn rules(rules: &[(&str, &'static str)]) -> Vec<(Regex, &'static str)> {
    let rule = |&(pattern, advice): &(&str, _)| (Regex::new(pattern).unwrap(), advice);
    rules.iter().map(rule).collect()
}

fn nodes(document: &Document) -> impl Iterator<Item = Node<'_>> {
    document
        .blocks()
        .flat_map(|block| iter::once(block).chain(block.descendants()))
}

fn problems(document: &Document, fields: &Fields, elsewhere: &[String]) -> Vec<Problem> {
    let mut found = Vec::new();
    let mut add = |node, advice: &str| found.push(Problem::new(document, node, advice));
    for block in document.blocks() {
        let indented = block.text().starts_with([' ', '\t']);
        if indented && matches!(block.kind(), Kind::Clause | Kind::Bullet) {
            add(block, LOST_CLAUSE);
        }
    }
    let mut code = 0;
    for node in nodes(document) {
        let rules = match node.kind() {
            Kind::Code => {
                code = node.span().end;
                continue;
            }
            Kind::Row if separates(node) => {
                add(
                    node,
                    "A table has no line of dashes: remove it, and start each heading cell with “|=”.",
                );
                continue;
            }
            Kind::Cell | Kind::HeaderCell => {
                // Made up to place a column. A space makes it a sign.
                let cell = node.text().trim_start_matches('=');
                if matches!(cell.trim(), "<" | "^") {
                    add(node, JOINED);
                } else if cell.starts_with(['>', '<', '^', ':']) {
                    add(node, COLUMN);
                }
                continue;
            }
            Kind::Paragraph => &LINES,
            Kind::Text if node.span().start >= code => &TEXTS,
            _ => continue,
        };
        for (pattern, advice) in rules.iter() {
            if pattern.is_match(node.text().trim()) {
                add(node, advice);
            }
        }
    }

    let mut labels: HashSet<&str> = elsewhere.iter().map(String::as_str).collect();
    for (label, node) in document.labels() {
        if !labels.insert(label) {
            add(node, &format!("The name {{#{label}}} is there twice."));
        }
    }
    // Each is told once, wherever it is used.
    for reference in document.cross_references() {
        if labels.insert(reference.target) {
            let label = reference.target;
            add(
                reference.node,
                &format!("Nothing is named {{#{label}}} yet: name the line it refers to."),
            );
        }
    }
    let unknown = document.unknown_words().into_iter();
    found.extend(unknown.map(|(span, why)| Problem::at(document, span.start, format!("{why}."))));
    let mut add = |node, advice: &str| found.push(Problem::new(document, node, advice));
    let mut evaluation = Evaluation::new(fields);
    for formula in document.formulas() {
        if let FormulaResult::Error(error) = evaluation.inline(formula.body) {
            add(formula.node, &format!("The calculation fails: {error}."));
        }
    }
    found
}

/// Markdown's line of dashes under a table's headings.
fn separates(row: Node<'_>) -> bool {
    let dashes = |cell: Node<'_>| {
        let text = cell.text().trim();
        text.contains("--") && text.chars().all(|mark| matches!(mark, '-' | ':'))
    };
    let mut cells = row.children().filter(|node| node.kind() == Kind::Cell);
    cells.next().is_some_and(dashes) && cells.all(dashes)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::*;

    fn some_fields() -> Fields {
        let fields = br#"{"buyer.name": "Ana", "deal.price": {"type": "number", "value": "3"},
            "deal.total": {"type": "number", "value": "9", "from": "Terms!Total"}}"#;
        Fields::from_json(fields).unwrap()
    }

    fn set(fields: &mut Fields, name: &str, value: &str) -> Result<String, String> {
        super::set(fields, name, value, |name| {
            ["payer", "deal.payer"].contains(&name)
        })
    }

    fn check(before: &str, after: &str) -> String {
        super::check(before, after, &some_fields(), &[])
    }

    #[test]
    fn only_settings_and_fields_that_are_there_take_a_value() {
        let mut fields = some_fields();
        for (name, value) in [
            ("paper", "letter"),
            ("line_numbers", "page"),
            ("line_numbers", ""),
            ("footer", "{{page}} of {{pages}}"),
            ("buyer.name", "Bea"),
            ("deal.payer", "Cai"),
            ("deal.price", "1,250.5"),
        ] {
            let said = set(&mut fields, name, value);
            // The only one that had no value.
            let done = if name == "deal.payer" {
                "Set."
            } else {
                "Suggested."
            };
            assert_eq!(said.as_deref(), Ok(done), "{name}");
        }
        assert!(
            set(&mut fields, "paper", "letter")
                .unwrap()
                .contains("already")
        );
        for (name, value, advice) in [
            ("paper", "a9", "“a4”, “letter”"),
            ("line_numbers", "yes", "“written”"),
            ("deal.price", "three", "a number"),
            ("payer", "Cai", "Call it deal.payer"),
            ("paper_size", "letter", "no setting named paper_size"),
            ("Paper", "letter", "no setting named Paper"),
            ("deal.total", "10", "the sheets have in Terms!Total"),
        ] {
            let refused = set(&mut fields, name, value).unwrap_err();
            assert!(refused.contains(advice), "{refused}");
        }
        let value = |name| fields.value(name).unwrap_or_default();
        assert_eq!(value("paper"), "letter");
        assert_eq!(value("line_numbers"), "");
        assert_eq!(value("deal.payer"), "Cai");
        assert_eq!(value("deal.price"), "1,250.5");
    }

    /// The help says exactly which values there are.
    #[test]
    fn the_help_lists_every_page_setting() {
        for (name, right, wrong) in [
            ("heading_2", "size=16 above=12", "size=big"),
            ("item_1", "indent=0.5", "wide=3"),
            ("list_spacing", "6.5", "6.25"),
            ("print", "everything", "sheets"),
        ] {
            let mut fields = some_fields();
            assert_eq!(set(&mut fields, name, right).as_deref(), Ok("Suggested."));
            assert!(set(&mut fields, name, wrong).is_err(), "{name}");
        }
        for name in [
            "paper",
            "margins",
            "output",
            "sides",
            "font",
            "font_color",
            "line_spacing",
            "paragraph_spacing",
            "heading_font",
            "heading_color",
            "numbering",
            "line_numbers",
            "line_number_size",
            "line_number_ink",
            "line_number_step",
        ] {
            let help = include_str!("agent_help.txt");
            let at = help.match_indices(name).find_map(|(at, _)| {
                let rest = help[at + name.len()..].split_once('"')?.0;
                (!rest.contains('.')).then_some(at)
            });
            let listed = &help[at.unwrap()..];
            for (value, _) in page_choices(name).unwrap() {
                let end = listed.find('\n').unwrap();
                assert!(
                    listed[..end].contains(&format!("\"{value}\"")),
                    "{name} {value}"
                );
            }
        }
    }

    #[test]
    fn a_text_size_is_any_number_a_page_can_hold() {
        let mut fields = some_fields();
        assert!(
            set(&mut fields, "font_size", "12")
                .unwrap()
                .contains("already")
        );
        set(&mut fields, "font_size", "13.5").unwrap();
        assert_eq!(fields.value("font_size"), Some("13.5"));
        for wrong in ["5", "73", "NaN", "big"] {
            let error = set(&mut fields, "font_size", wrong).unwrap_err();
            assert!(error.contains("From 6 to 72"), "{error}");
        }
        set(&mut fields, "margins", "25 mm").unwrap();
        assert_eq!(fields.value("margins"), Some("2.5 cm"));
        assert!(set(&mut fields, "margins", "9 cm").is_err());
        for (name, text, kept) in [
            ("margins", "normal, left 40 mm", "normal, left 4 cm"),
            ("paper", "24 x 17 cm", "17 cm x 24 cm"),
            ("paragraph_spacing", "7,5 pt", "7.5"),
            ("paragraph_spacing", "9.19", "9.2"),
            ("line_spacing", "1.156", "1.16"),
            ("heading_color", "1F4E79", "#1f4e79"),
        ] {
            set(&mut fields, name, text).unwrap();
            assert_eq!(fields.value(name), Some(kept));
        }
    }

    #[test]
    fn a_setting_that_holds_the_value_is_no_suggestion() {
        let mut fields = some_fields();
        let said = set(&mut fields, "paper", "a4").unwrap();
        assert!(said.contains("already"), "{said}");
        assert_eq!(fields, some_fields());
    }

    #[test]
    fn clauses_have_the_number_they_print() {
        let mut fields = some_fields();
        let text = "# Sale\n\n#. Price\n   #. Amount\n      #. Euros\n      #. Dollars\n         #. Notes\n   #. Date\n\nText\n\n#. End\n";
        let texts = [text.to_owned()];
        let mut found = Vec::from_iter(numbers(
            &texts.each_ref().map(|text| parse(text)),
            &Lists::new(),
            &fields,
        ));
        found.sort();
        let expected = [
            (2, "1"),
            (3, "1.1"),
            (4, "1.1(a)"),
            (5, "1.1(b)"),
            (6, "1.1(b)(i)"),
            (7, "1.2"),
            (11, "2"),
        ];
        assert_eq!(
            found,
            expected.map(|(line, number)| (line, number.to_owned()))
        );
        set(&mut fields, "numbering", "decimal").unwrap();
        assert_eq!(
            numbers(
                &texts.each_ref().map(|text| parse(text)),
                &Lists::new(),
                &fields
            )[&5],
            "1.1.2"
        );
        // The next document goes on.
        let texts = [text.to_owned(), "\n#. Annex\n".to_owned()];
        assert_eq!(
            numbers(
                &texts.each_ref().map(|text| parse(text)),
                &Lists::new(),
                &fields
            ),
            HashMap::from([(1, "3".to_owned())])
        );
    }

    #[test]
    fn markdown_and_invented_codes_are_pointed_out() {
        for (wrote, advice) in [
            ("# Invoice {.center}", "{align=center}"),
            ("# Invoice {align=middle}", "`align=center`"),
            ("Text {colour=red}", "`colour=red` does nothing"),
            ("| Total | 3 | {fill=beige}", "`accent-20`"),
            ("|= Fee {.right} |\n| 3 |", "{align=right}"),
            ("Text {.CENTER}", "{align=center}"),
            ("|= A |= B |\n| --- | ---: |\n| 1 | 2 |", "line of dashes"),
            ("|=> Fee |\n| 3 |", "{align=right}"),
            ("|= Fee |\n|> 3 |", "{align=right}"),
            ("|= Fee |\n|< | 3 |", "joins a cell"),
            ("Above\n---\nBelow", "[line]"),
            ("***", "[line]"),
            ("* Point", "“- ”"),
            ("- [ ] Read it", "☐"),
            ("- [x] Read it", "☐"),
            ("1. Sale", "“#.”"),
            ("a<br>b", "HTML"),
            ("a&nbsp;b", "HTML"),
            ("An _important_ word", "*words*"),
            ("Total¹\n\n¹ No VAT.", "[footnote: "),
            ("*¹ No VAT.*", "[footnote: "),
            ("[TOC]", "[contents]"),
            ("\\newpage", "[page break]"),
            ("[Page Break]", "[page break]"),
            ("#. Sale\n\n   #. Price", "empty line above"),
            ("[the law](https://example.test/a b)", "no space"),
            ("{{ buyer.name }}", "no spaces"),
            ("Clause [](#sale)", "{#sale}"),
            ("#. A {#a}\n#. B {#a}", "twice"),
            ("Fee[^vat]", "[footnote: "),
            ("{{= price * none }}", "calculation fails"),
        ] {
            let said = check("", wrote);
            assert!(said.contains(advice), "{wrote:?}: {said:?}");
            assert_eq!(said.matches("\n- ").count(), 1, "{wrote:?}: {said}");
        }
    }

    #[test]
    fn folio_text_is_left_alone() {
        for wrote in [
            "",
            "# Sale {align=center #sale}\n\nClause [](#sale) for {{buyer.name}}.\n",
            "#. Sale\n   #. Price\n      #. Date\n\n#. Law {start=5}",
            "{{= deal.price * 2 | words}} and {{new.field}}",
            "`{align=right}` and `<br>`\n```\n---\n1. Code\n```",
            "Area of 30 m² and 2 < 3 > 1, by snake_case_name on [date] (or later)",
            "Signed: ______________ {align=right}\n________________",
            "\\1. January and \\{.x\\}",
            "[page break]\n[line]\n[contents]\n- ☐ Read https://example.test/a_b_c",
            "{not a group} {like this}",
            "|= Days |\n| > 30 |\n| < 5 |",
            "|= Fees |< |\n| One \\ Two | 3 |\n|^ | 4 |",
        ] {
            assert_eq!(check("", wrote), "", "{wrote:?}");
        }
    }

    #[test]
    fn the_templates_are_as_folio_writes_them() {
        let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
        let mut checked = 0;
        for template in fs::read_dir(templates).unwrap() {
            let template = template.unwrap().path();
            if !template.is_dir() {
                continue;
            }
            // Its documents refer to each other.
            let files = fs::read_dir(&template)
                .unwrap()
                .map(|file| file.unwrap().path());
            let texts = files.filter(|file| file.extension().is_some_and(|kind| kind == "fdoc"));
            let texts = texts.map(|file| fs::read_to_string(file).unwrap());
            let text = texts.collect::<Vec<_>>().join("\n");
            let files = fs::read_dir(template.join("fields")).unwrap();
            let files = files.map(|file| file.unwrap().path());
            let files = files.map(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                (format!("fields/{name}"), fs::read(&path).unwrap())
            });
            let settings = fs::read(template.join("settings.json")).unwrap();
            let files: Vec<_> = files
                .chain([("settings.json".to_owned(), settings)])
                .collect();
            let files = files.iter().map(|(name, bytes)| (&**name, &**bytes));
            let fields = Fields::from_entries(files).unwrap();
            assert_eq!(super::check("", &text, &fields, &[]), "", "{template:?}");
            checked += 1;
        }
        assert!(checked > 4);
    }

    #[test]
    fn only_what_the_edit_brought_in_counts() {
        let user = "1. Sale _now_\n---\nClause [](#gone)\n";
        let check = |after: &str| check(user, after);
        assert_eq!(check(user), "");
        assert_eq!(check(&format!("New\n{user}2. Price\n")), "");
        // The same slip again is a new one, and alike ones are told once.
        let said = check(&format!("{user}---\nMore\n---\n"));
        assert_eq!(said.matches("[line]").count(), 1);
        assert!(said.ends_with("“---” and 1 more."), "{said}");
        // A line may change around what it refers to in another document.
        let said = check(&user.replace("Clause", "See clause"));
        assert_eq!(said, "");
        assert_eq!(check(&format!("{user}\nAlso [](#gone).\n")), "");
        // What another document names is there.
        let elsewhere = ["annex".to_owned()];
        let said = super::check("", "See [](#annex).", &some_fields(), &elsewhere);
        assert_eq!(said, "");
        let said = super::check("", "# Annex {#annex}", &some_fields(), &elsewhere);
        assert!(said.contains("twice"), "{said}");
    }

    #[test]
    fn the_guide_shows_folio_text() {
        let guide = include_str!("agent_format.txt");
        let example = guide.split_once("whole and exact:\n\n").unwrap().1;
        let example = example.split_once("\n\nEnd of the example.").unwrap().0;
        assert_eq!(check("", example), "");
        let document = parse(example);
        let has = |kind| nodes(&document).any(|node| node.kind() == kind);
        for kind in [
            Kind::HeaderRow,
            Kind::PageBreak,
            Kind::HorizontalLine,
            Kind::Contents,
            Kind::Footnote,
            Kind::AutomaticNumber,
        ] {
            assert!(has(kind), "{kind:?}");
        }
        assert_eq!(document.labels().count(), 3);
    }
}
