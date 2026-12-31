//! Keeps the spelling of what an edit did not change.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::{
    area::{Area, Cells},
    keep::keep,
    look::{Attribute, Look},
    note::{self, Note},
    section::{Section, condition, end_of_look, is_question, places, read_row},
    text,
    thing::is_thing,
    value::Input,
};

/// A section written anew, with the lines of its earlier text wherever they
/// say the same. With `short_records`, those of a table that nobody edited go on
/// having too few places.
pub fn respell(earlier: &str, new: &str, short_records: bool) -> String {
    if new.starts_with("::: report") {
        return respell_report(earlier, new);
    }
    let has_things = new.starts_with("::: grid") || new.starts_with("::: chart");
    if has_things && !earlier.contains([FOLD, THING]) {
        let (old, now) = (fold(earlier), fold(new));
        if old.is_some() || now.is_some() {
            let old = old.as_deref().unwrap_or(earlier);
            let text = respell_lines(old, now.as_deref().unwrap_or(new), false);
            return text.replace(FOLD, "\n").replace(THING, "");
        }
    }
    if new.starts_with("::: text") {
        return respell_text(earlier, new);
    }
    respell_lines(earlier, new, short_records)
}

fn respell_text(earlier: &str, new: &str) -> String {
    let old: Vec<&str> = earlier.split_inclusive('\n').collect();
    let now: Vec<&str> = new.split_inclusive('\n').collect();
    let ([old_start, old @ ..], [start, now @ ..]) = (&old[..], &now[..]) else {
        return new.into();
    };
    let start = match meaning(old_start, false) == meaning(start, false) {
        true => old_start,
        false => start,
    };
    [&[*start][..], &text::respell(old, now)].concat().concat()
}

/// Stands for the end of a line inside of what lies on the cells.
const FOLD: char = '\u{1}';
/// Stands before each of them.
const THING: char = '\u{2}';

fn is_folded(line: &str) -> bool {
    line.starts_with(THING)
}

/// The text with each thing that lies on the cells in one line, so that it stays whole. `None` if
/// there is none.
fn fold(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let bare: Vec<&str> = lines
        .iter()
        .map(|line| line.trim_end_matches(['\r', '\n']))
        .collect();
    let mut folded = String::new();
    let mut at = 0;
    let mut has_one = false;
    while at < lines.len() {
        let thing = is_thing(lines[at]).then(|| slide_format::read_thing(&bare[at..], 0));
        let count = thing.flatten().map_or(1, |(_, count)| count);
        if is_thing(lines[at]) {
            has_one = true;
            folded.push(THING);
        }
        let own = lines[at..at + count].concat();
        match own.strip_suffix('\n') {
            Some(own) => {
                folded += &own.replace('\n', &FOLD.to_string());
                folded.push('\n');
            }
            None => folded += &own.replace('\n', &FOLD.to_string()),
        }
        at += count;
    }
    has_one.then_some(folded)
}

fn respell_lines(earlier: &str, new: &str, short_records: bool) -> String {
    let with_looks = with_looks(earlier, new);
    let new = with_looks.as_deref().unwrap_or(new);
    let earlier: Vec<&str> = earlier.split_inclusive('\n').collect();
    let lines: Vec<&str> = new.split_inclusive('\n').collect();
    let there: HashSet<&str> = earlier.iter().copied().collect();
    // The records of a table say how many places they have.
    let is_a = |kind: &str| lines.first().is_some_and(|line| line.starts_with(kind));
    let (is_table, is_grid) = (is_a("::: table"), is_a("::: grid"));
    let short_records = is_table && short_records;
    if !short_records && lines.iter().all(|line| there.contains(line)) {
        return with_head(&earlier, &lines);
    }
    let now: HashSet<&str> = lines.iter().copied().collect();
    let meaning = |line: &str| meaning(line, is_table && !short_records);
    // A row with more places would make the grid larger.
    let widest = is_grid.then(|| {
        let said = lines.first().and_then(|line| columns_of(line));
        let rows = lines.iter().filter_map(|line| places_of(line));
        rows.chain(said).max().unwrap_or(0)
    });
    let is_too_wide = |line: &str| {
        widest.is_some_and(|widest| places_of(line).is_some_and(|places| places > widest))
    };
    let mut spelled: HashMap<Meaning, &str> = HashMap::new();
    let mut records: HashMap<Meaning, VecDeque<&str>> = HashMap::new();
    for line in &earlier {
        if short_records && places_of(line).is_some() {
            records.entry(meaning(line)).or_default().push_back(line);
        }
    }
    for line in earlier.iter().rev().filter(|line| !now.contains(*line)) {
        if !is_too_wide(line) {
            spelled.insert(meaning(line), line);
        }
    }
    let lines: Vec<&str> = lines
        .iter()
        .map(|line| {
            if short_records && places_of(line).is_some() {
                // Two that say the same can have other places, so each takes one.
                let there = records.get_mut(&meaning(line));
                return there.and_then(VecDeque::pop_front).unwrap_or(line);
            }
            // An empty place at the end of a row of a grid says how wide it is.
            let is_wide = |line: &str| {
                is_grid && places_of(line).is_some_and(|places| places > meaning(line).1.len())
            };
            if there.contains(line) || line.trim().is_empty() || is_wide(line) {
                return *line;
            }
            spelled.get(&meaning(line)).copied().unwrap_or(line)
        })
        .collect();
    with_head(&earlier, &lines)
}

/// The places of a line with a row.
fn places_of(line: &str) -> Option<usize> {
    let row = line.trim().strip_prefix('|')?;
    Some(places(&read_row(row)))
}

/// The number of columns that a grid starts with.
fn columns_of(line: &str) -> Option<usize> {
    let look = Look::parse(line[line.find('{')?..].trim(), |_| true).ok()?;
    Some(look.number(Attribute::Columns)? as usize)
}

/// The lines of a report stay where they are, because their order says nothing,
/// except among the looks with a condition. What is new comes after the line that
/// it follows in the new text.
fn respell_report(earlier: &str, new: &str) -> String {
    type Parts<'a> = (&'a str, Vec<&'a str>, Vec<&'a str>);
    // The start, the lines above the question, and the question.
    fn parts(text: &str) -> Option<Parts<'_>> {
        let mut head = text.split_inclusive('\n');
        let start = head.next()?;
        let mut head: Vec<&str> = head.collect();
        let question = head.iter().position(|line| is_question(line))?;
        let question = head.split_off(question);
        Some((start, head, question))
    }
    let (Some(old), Some(now)) = (parts(earlier), parts(new)) else {
        return new.into();
    };
    let is_said = |line: &&str| !line.trim().is_empty();
    let lines: Vec<&str> = now.1.iter().copied().filter(is_said).collect();
    let ruled = |lines: &[&str]| -> Vec<(usize, Meaning)> {
        let lines = lines.iter().enumerate();
        let rules = lines.filter(|(_, line)| is_rule_of_report(line));
        rules
            .map(|(number, line)| (number, meaning(line, false)))
            .collect()
    };
    let rules = ruled(&lines);
    let same_rules = in_order(&ruled(&old.1), &rules);
    // The lines that stay, each with the number of the new one that it is.
    let mut head: Vec<(&str, Option<usize>)> = Vec::new();
    for (place, &line) in old.1.iter().enumerate() {
        if is_rule_of_report(line) {
            let same = same_rules.iter().find(|(old, _)| *old == place);
            head.extend(same.map(|(_, new)| (line, Some(*new))));
            continue;
        }
        if line.trim().is_empty() {
            head.push((line, None));
            continue;
        }
        let (name, what) = line_of_report(line);
        let is_new = |number: &usize| {
            !is_rule_of_report(lines[*number]) && !head.iter().any(|(_, new)| *new == Some(*number))
        };
        let mut numbers = (0..lines.len()).filter(is_new);
        let same = numbers.find(|n| line_of_report(lines[*n]).0.eq_ignore_ascii_case(&name));
        if let Some(number) = same {
            let is_same = line_of_report(lines[number]) == (name, what);
            head.push((if is_same { line } else { lines[number] }, same));
        }
    }
    let first = head.iter().position(|(_, new)| new.is_some());
    let head = match first {
        None if lines.is_empty() && !old.1.iter().any(is_said) => old.1,
        None => now.1,
        Some(mut at) => {
            // The others come after the one that they come after now.
            for (number, line) in lines.iter().enumerate() {
                match head.iter().position(|(_, new)| *new == Some(number)) {
                    Some(there) => at = there + 1,
                    None => {
                        // The first of the looks with a condition can be new.
                        if rules.first().is_some_and(|(first, _)| *first == number) {
                            let is_rule = |(_, new): &(&str, Option<usize>)| {
                                rules.iter().any(|(rule, _)| *new == Some(*rule))
                            };
                            at = head
                                .iter()
                                .position(is_rule)
                                .map_or(at, |next| at.min(next));
                        }
                        head.insert(at, (line, Some(number)));
                        at += 1;
                    }
                }
            }
            head.into_iter().map(|(line, _)| line).collect()
        }
    };
    let start = match meaning(old.0, false) == meaning(now.0, false) {
        true => old.0,
        false => now.0,
    };
    if [&old.2, &now.2]
        .iter()
        .all(|question| Note::starts(question[0]))
    {
        return [start, &head.concat(), &note::respell(&old.2, &now.2)].concat();
    }
    let words = |lines: &[&str]| match lines[0].trim().strip_prefix('=') {
        Some(formula) => format!("={}", squeezed(formula, true)),
        None => {
            let lines = lines.iter().filter(|line| line.trim() != ":::");
            let lines: Vec<&str> = lines.map(|line| line.trim_end()).collect();
            lines.join("\n").trim_end_matches([';', '\n', ' ']).into()
        }
    };
    let question = match words(&old.2) == words(&now.2) {
        true => old.2,
        // The last line of a file can have no end.
        false => [&now.2[..now.2.len() - 1], &old.2[old.2.len() - 1..]].concat(),
    };
    [vec![start], head, question].concat().concat()
}

/// Whether a line above a question is a look with a condition.
fn is_rule_of_report(line: &str) -> bool {
    let line = line.trim();
    // The name in brackets of a column can hold anything.
    let start = match line.starts_with('[') {
        true => line.find(']').unwrap_or(line.len()),
        false => 0,
    };
    let looks = line[start..].match_indices('{');
    let mut looks = looks.map(|(at, _)| condition(&line[start + at..]));
    looks.next().is_some_and(|look| look.is_some())
}

/// The most of these that are in both, in the same order, by their places.
fn in_order<T: PartialEq>(old: &[(usize, T)], new: &[(usize, T)]) -> Vec<(usize, usize)> {
    // How many are the same from each place on.
    let mut same = vec![vec![0; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            same[i][j] = match old[i].1 == new[j].1 {
                true => same[i + 1][j + 1] + 1,
                false => same[i + 1][j].max(same[i][j + 1]),
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut pairs = Vec::new();
    while i < old.len() && j < new.len() {
        if old[i].1 == new[j].1 {
            pairs.push((old[i].0, new[j].0));
            (i, j) = (i + 1, j + 1);
        } else if same[i + 1][j] >= same[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// What a line above a question is about, and what it says of it.
fn line_of_report(line: &str) -> (String, String) {
    let line = line.trim();
    let end = line.find(|c: char| c.is_whitespace() || c == '{');
    let (word, rest) = line.split_at(end.unwrap_or(line.len()));
    let is_word = word == "across" && !rest.trim().starts_with('{');
    let (name, rest) = match is_word {
        // No column has a space at its end.
        true => (format!("{word} "), rest.trim()),
        false => {
            let look = line.find('{').unwrap_or(line.len());
            let name = line[..look].trim().trim_matches(['[', ']']).trim();
            (name.into(), &line[look..])
        }
    };
    let look = rest.find('{').unwrap_or(rest.len());
    let written = Look::parse(&rest[look..], |_| true).map(|look| look.write());
    let written = written.unwrap_or_else(|_| rest[look..].into());
    let before = rest[..look].trim().trim_matches(['[', ']']);
    (name, format!("{before}{written}"))
}

/// The new text of a grid with the earlier lines for the looks, if they need
/// only a small change.
fn with_looks(earlier: &str, new: &str) -> Option<String> {
    let looks = |text: &str| {
        // The rows do not matter.
        let lines = text.lines();
        let lines: Vec<&str> = lines
            .filter(|line| !line.trim_start().starts_with('|') && !is_folded(line))
            .collect();
        if !lines.first()?.starts_with("::: grid") {
            return None;
        }
        match Section::parse(&lines) {
            Ok(Section::Grid(grid)) => Some(grid.looks),
            _ => None,
        }
    };
    let (old_looks, new_looks) = (looks(earlier)?, looks(new)?);
    if old_looks == new_looks {
        return None;
    }
    let kept = keep(&old_looks, &new_looks, &with_format(&old_looks, new)?)?;
    let old: Vec<&str> = earlier
        .split_inclusive('\n')
        .filter(|line| is_look(line))
        .collect();
    let newline = if new.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = String::new();
    for (index, line) in new.split_inclusive('\n').enumerate() {
        if !is_look(line) {
            text += line;
        }
        // The looks come first.
        if index == 0 {
            for line in &kept {
                match line.earlier {
                    Some(index) => text += old.get(index)?,
                    None => text += &format!("{} {}{newline}", line.area, line.look.write()),
                }
            }
        }
    }
    Some(text)
}

/// The cells whose number is written with a format, where the looks can hide it.
/// `None` if there are too many of them.
fn with_format(looks: &[(Area, Look)], text: &str) -> Option<Vec<(u32, u32)>> {
    const MOST: usize = 20;
    let hides = |(_, look): &&(Area, Look)| {
        look.get(Attribute::Format) == Some(Attribute::Format.default())
    };
    let hidden: Vec<Area> = looks.iter().filter(hides).map(|(area, _)| *area).collect();
    if hidden.is_empty() {
        return Some(Vec::new());
    }
    let lines: Vec<&str> = text.lines().collect();
    let Ok(Section::Grid(grid)) = Section::parse(&lines) else {
        return None;
    };
    let hidden: Vec<Cells> = hidden
        .iter()
        .filter_map(|area| area.within(grid.rows, grid.columns))
        .collect();
    let rows = (1u32..).zip(&grid.cells);
    let cells =
        rows.flat_map(|(row, cells)| (1u32..).zip(cells).map(move |(c, cell)| (row, c, cell)));
    let found: Vec<_> = cells
        .filter(|(row, column, cell)| {
            matches!(cell, Input::Number(_, Some(_)))
                && hidden.iter().any(|cells| cells.contains(*row, *column))
        })
        .map(|(row, column, _)| (row, column))
        .take(MOST + 1)
        .collect();
    (found.len() <= MOST).then_some(found)
}

/// Whether a line of a grid says how cells look.
fn is_look(line: &str) -> bool {
    let line = line.trim();
    let end = line.find(|c: char| c.is_whitespace() || c == '{' || c == '=');
    end.is_some_and(|end| {
        let rest = line[end..].trim_start();
        Area::parse(&line[..end]).is_some() && rest.starts_with('{') && condition(rest).is_none()
    })
}

/// Whether a line is a look with a condition.
fn is_rule(line: &str) -> bool {
    let line = line.trim();
    // After a `?` or a `=`, it is a part of a question or of a formula.
    let start = line.find(['{', '=', '?']).unwrap_or(line.len());
    condition(&line[start..]).is_some()
}

/// The lines, with those above the rows in the order that they had, if they
/// are the same ones.
fn with_head(earlier: &[&str], lines: &[&str]) -> String {
    let head = |lines: &[&str]| {
        let is_row = |line: &&str| line.trim_start().starts_with('|') || line.trim() == ":::";
        lines.iter().position(is_row).unwrap_or(lines.len())
    };
    let (old, new) = (head(earlier), head(lines));
    let is_grid = lines.first().is_some_and(|line| line.contains("grid"));
    let things = |lines: &[&str]| lines.iter().filter(|line| is_folded(line)).count();
    let (old_things, new_things) = (things(&earlier[..old]), things(&lines[..new]));
    // The order counts among the columns, and among the looks. Not between a
    // look and a check.
    let group = |line: &&str| {
        let line = line.trim_start();
        let word = line.split_whitespace().next().unwrap_or_default();
        match word {
            _ if is_rule(line) => 8,
            "check" => 1,
            "name" if is_grid => 2,
            "loop" if is_grid => 3,
            "vary" if is_grid => 4,
            "array" if is_grid => 5,
            "print" if is_grid => 9,
            _ if is_grid && line.find('=') < line.find('{').or(Some(usize::MAX)) => 6,
            _ => 7,
        }
    };
    let sorted = |lines: &[&str]| {
        let lines = lines.iter().filter(|line| !line.trim().is_empty());
        let lines = lines.filter(|line| !is_folded(line));
        let mut lines: Vec<String> = lines.map(|line| line.to_string()).collect();
        lines.sort_by_key(|line| group(&line.as_str()));
        lines
    };
    let is_same = sorted(&earlier[..old]) == sorted(&lines[..new]);
    let mut head = match is_same && old > 0 {
        true => earlier[..old].to_vec(),
        false => lines[..new].to_vec(),
    };
    if is_same && old > 0 && old_things + new_things > 0 {
        // What lies on the cells stands where it stood, with what it says now.
        let now = lines[..new].iter().filter(|line| is_folded(line)).copied();
        if old_things == new_things {
            let places = head.iter_mut().filter(|line| is_folded(line));
            places.zip(now).for_each(|(place, line)| *place = line);
        } else {
            let first = head.iter().position(|line| is_folded(line));
            head.retain(|line| !is_folded(line));
            match first {
                Some(first) => _ = head.splice(first..first, now),
                None => head = lines[..new].to_vec(),
            }
        }
    }
    // The first rows of all stand apart from what is above them.
    let has_rows = |lines: &[&str], at: usize| lines.get(at).is_some_and(|line| line.contains('|'));
    let is_empty = |line: &&&str| line.trim().is_empty();
    if !has_rows(earlier, old)
        && has_rows(lines, new)
        && head.last().is_some_and(|line| !line.trim().is_empty())
    {
        head.extend(lines[..new].last().filter(is_empty));
    }
    head.iter().chain(&lines[new..]).copied().collect()
}

/// Whether a line is a row, and what it says. A column can be called what a record says.
type Meaning = (bool, Vec<String>);

/// What a line says, in one spelling for all that say the same.
fn meaning(line: &str, is_table: bool) -> Meaning {
    let is_row = line.trim_start().starts_with('|');
    (is_row, words_of(line, is_table))
}

fn words_of(line: &str, is_table: bool) -> Vec<String> {
    if is_folded(line) {
        return vec![line.into()];
    }
    let line = line.trim();
    if let Some(row) = line.strip_prefix('|') {
        let mut cells: Vec<String> = read_row(row)
            .into_iter()
            .map(|cell| match cell.strip_prefix('=') {
                Some(formula) => format!("={}", squeezed(formula, true)),
                None => cell,
            })
            .collect();
        let places = places(&cells);
        while cells.last().is_some_and(String::is_empty) {
            cells.pop();
        }
        if is_table {
            cells.resize(places, String::new());
        }
        return cells;
    }
    let is_section = line.starts_with(":::");
    let ends_name = |c: char| c == '{' || c == '=' || is_table && c == '?';
    let start = line.find(ends_name).unwrap_or(line.len());
    let (name, mut rest) = line.split_at(start);
    let mut parts = vec![squeezed(name, false)];
    if rest.starts_with('{') {
        let end = end_of_look(rest).unwrap_or(rest.len());
        let look = Look::parse(&rest[..end], |_| true);
        parts.push(look.map_or_else(|_| rest[..end].into(), |look| look.write()));
        if let Some((_, when)) = condition(rest) {
            parts.push(format!("when {}", squeezed(when, true)));
            return parts;
        }
        rest = rest[end..].trim();
    }
    // The words of a question count as they are.
    if let Some(question) = rest.strip_prefix('?').filter(|_| is_table && !is_section) {
        parts.push(format!("?{}", question.trim()));
        return parts;
    }
    match rest.strip_prefix('=') {
        Some(formula) if !is_section => parts.push(format!("={}", squeezed(formula, true))),
        _ if line.starts_with("check ") => parts = vec![squeezed(line, true)],
        _ => parts.push(rest.into()),
    }
    if line.starts_with("check ") {
        parts = vec![squeezed(line, true)];
    }
    parts
}

/// Without the spaces that mean nothing: those beside a sign.
fn squeezed(text: &str, is_formula: bool) -> String {
    let mut out = String::new();
    let mut quote = None;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if quote.is_none() && c.is_whitespace() {
            let is_word = |c: Option<char>| {
                c.is_some_and(|c| c.is_alphanumeric() || "_.'\"$)]#%".contains(c))
            };
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            let after = chars.peek().copied();
            let starts = after.is_some_and(|c| c.is_alphanumeric() || "_.'\"$([#".contains(c));
            if is_word(out.chars().next_back()) && starts {
                out.push(' ');
            }
            continue;
        }
        if matches!(c, '"' | '\'') {
            match quote {
                Some(open) if open == c => quote = None,
                None => quote = Some(c),
                _ => {}
            }
        }
        if is_formula && quote.is_none() {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::respell;

    /// Also when a cell or another one of them changes, comes or goes.
    #[test]
    fn what_lies_on_the_cells_keeps_its_lines() {
        let chart = "[window A1:B4]  {at=D2:H9   show=line}\n    [series B2:B4] {color=red}\n";
        let text = "[text] {at=A9:B12}\n  A1 {bold}\n\n   | no row\n";
        let earlier =
            format!("::: grid A {{rows=12 columns=8}}\n{chart}\nA1  {{bold}}\n{text}| 1\n:::\n");
        let written = |things: &str, cell: &str| {
            format!("::: grid A {{rows=12 columns=8}}\nA1 {{bold}}\n\n{things}\n| {cell}\n:::\n")
        };
        let both = format!("{chart}{text}");
        let now = respell(&earlier, &written(&both, "2"), false);
        assert_eq!(now, earlier.replace("| 1\n", "| 2\n"));
        let moved = chart.replace("D2:H9", "E3:I10");
        let now = respell(&earlier, &written(&both.replace(chart, &moved), "1"), false);
        assert_eq!(now, earlier.replace(chart, &moved));
        let now = respell(&earlier, &written(text, "1"), false);
        assert_eq!(
            now,
            earlier
                .replace(chart, text)
                .replacen(&format!("bold}}\n{text}"), "bold}\n", 1)
        );
        let crlf = |text: &str| text.replace('\n', "\r\n");
        let now = respell(&crlf(&earlier), &crlf(&written(&both, "2")), false);
        assert_eq!(now, crlf(&earlier.replace("| 1\n", "| 2\n")));
    }

    #[test]
    fn what_says_the_same_keeps_its_spelling() {
        let earlier = "::: grid  A {columns=2 rows=2}
check  B2 > sum( A1:A2 )
A {width=80}

B1:B2 = A1  * 2
|1|
|  2 | | 'x
:::
";
        let new = "::: grid A {rows=2 columns=2}
A {width=80}

B1:B2 = A1*2
check B2>SUM(A1:A2)

| 1
| 2 | | x y
:::
";
        let expected = "::: grid  A {columns=2 rows=2}
check  B2 > sum( A1:A2 )
A {width=80}

B1:B2 = A1  * 2
|1|
| 2 | | x y
:::
";
        assert_eq!(respell(earlier, new, false), expected);
        assert_eq!(respell(expected, expected, false), expected);
        // The looks too, in whatever lines they are.
        let earlier =
            "::: grid A {rows=2 columns=2}\nA  {width=80}\nB {width=80 bold}\n\n| 1\n:::\n";
        let new = "::: grid A {rows=2 columns=2}\nA:B {width=80}\nB {bold}\n\n| 2\n:::\n";
        let expected = earlier.replace("| 1", "| 2");
        assert_eq!(respell(earlier, new, false), expected);
        let new = new.replace("B {bold}\n", "B {bold}\nA1 {italic}\n");
        let expected = expected.replace("bold}\n", "bold}\nA1 {italic}\n");
        assert_eq!(respell(earlier, &new, false), expected);
        // A format is hidden only where there is one.
        let earlier = "::: grid A {rows=2 columns=2}\n1:1 {format=none bold}\n\n| x | y\n:::\n";
        let new = "::: grid A {rows=2 columns=2}\n1:1 {bold}\n\n| x | z\n:::\n";
        assert_eq!(respell(earlier, new, false), earlier.replace('y', "z"));
        let new = new.replace('z', "10%");
        assert_eq!(respell(earlier, &new, false), new);
        // Looks with a condition, and colours by their values.
        let earlier = "::: grid A {rows=2 columns=2}\nA1:A2 {bold scale=\"red  green\"}\nA1 {italic}\n\
            A1:A2  {fill=red}  when A1 > 1\nB1 {bold} WHEN a1\n\n| 1\n:::\n";
        let new = "::: grid A {rows=2 columns=2}\nA1 {italic}\nA1:A2 {bold scale=\"#c62828 #2e7d32\"}\n\
            B {width=9}\nA1:A2 {fill=#c62828} when A1>1\nB1 {bold} when A1\n\n| 2\n:::\n";
        let expected = earlier.replace("| 1", "| 2");
        let expected = expected.replace("A1:A2  {", "B {width=9}\nA1:A2  {");
        assert_eq!(respell(earlier, new, false), expected);
        // A record without all its places gets them.
        let earlier = "::: table A\na\nb\n\n|1\n|2 | 3|\n|4||\n:::\n";
        let new = "::: table A\na\nb\n\n| 1 | |\n| 2 | 3\n| 4 | |\n:::\n";
        let expected = "::: table A\na\nb\n\n| 1 | |\n|2 | 3|\n|4||\n:::\n";
        assert_eq!(respell(earlier, new, false), expected);
        // Unless nobody edited it, and it is to stay as it is. A new one that
        // says the same has them.
        let new = "::: table A\na\nb\n\n| 1 | |\n| 1 | |\n| 2 | 4\n| 4 | |\n:::\n";
        let expected = "::: table A\na\nb\n\n|1\n| 1 | |\n| 2 | 4\n|4||\n:::\n";
        assert_eq!(respell(earlier, new, true), expected);
        // The words of a question are not those of a formula.
        let earlier = "::: table A\na\nb  {bold width=9}  ?  Is a = b ?\n:::\n";
        let new = "::: table A\na\nb {width=9 bold} ? Is a = b ?\nc\n:::\n";
        let expected = "::: table A\na\nb  {bold width=9}  ?  Is a = b ?\nc\n:::\n";
        assert_eq!(respell(earlier, new, false), expected);
        // The order of the columns says something.
        let new = "::: table A\nb\na\ncheck a>0\n:::\n";
        assert_eq!(
            respell("::: table A\ncheck a>0\na\nb\n:::\n", new, false),
            new
        );
    }

    #[test]
    fn a_report_keeps_its_lines_where_they_are() {
        let earlier = "::: report  R
Price  {width=90  bold}
[across] {bold}
Sales  {format=\"0\"}

across  [Month]

select a,  b;
:::";
        let new = "::: report R
Sales {format=\"0.0\"}
[across] {bold}
[chart x] {bold}
Price {bold width=80}
across Month

select a,  b
:::
";
        let expected = "::: report  R
Price {bold width=80}
[across] {bold}
[chart x] {bold}
Sales {format=\"0.0\"}

across  [Month]

select a,  b;
:::";
        assert_eq!(respell(earlier, new, false), expected);
        let question = expected.replace("select a,  b;", "= A!A1:B2");
        let new = new.replace("select a,  b", "= A!A1:B2");
        assert_eq!(respell(expected, &new, false), question);
        let spaced = question.replace("= A!A1:B2", "=A!A1 : B2");
        assert_eq!(respell(&spaced, &new, false), spaced);
        // The order of the looks with a condition says something.
        let report = |lines: &str| format!("::: report R\n{lines}\nselect a\n:::\n");
        let earlier = report(
            "a  {bold} when a>1\nacross Month\n{fill=red}  when a > 2\n[b/c] {bold}  when 1\n",
        );
        for (new, expected) in [
            (
                "a {bold} when a>1\na {italic} when a>3\n{fill=#c62828} when a>2\n[b/c] {bold} when 1\nacross Month\n",
                "a  {bold} when a>1\na {italic} when a>3\nacross Month\n{fill=red}  when a > 2\n[b/c] {bold}  when 1\n",
            ),
            (
                "{fill=#c62828} when a>2\n[b/c] {bold} when 1\na {bold} when a>1\nacross Month\n",
                "across Month\n{fill=red}  when a > 2\n[b/c] {bold}  when 1\na {bold} when a>1\n",
            ),
            (
                "b {width=9}\nb {bold} when b>1\n[b/c] {bold} when 1\nacross Month\n",
                "b {width=9}\nb {bold} when b>1\nacross Month\n[b/c] {bold}  when 1\n",
            ),
        ] {
            assert_eq!(respell(&earlier, &report(new), false), report(expected));
        }
        let plain = "::: report R\n\nselect 1\n:::\n";
        let named = "::: report S\nselect 1\n:::\n";
        assert_eq!(
            respell(plain, named, false),
            "::: report S\n\nselect 1\n:::\n"
        );
    }

    #[test]
    fn what_differs_is_written_anew() {
        for (old, new) in [
            ("| a b\n", "| ab\n"),
            ("| a - b\n", "| a-b\n"),
            ("| =\"a b\"\n", "| =\"ab\"\n"),
            ("| ='A B'!A1\n", "| ='AB'!A1\n"),
            ("| =A1:A2 B1\n", "| =A1:A2B1\n"),
            ("Unit price\n", "Unitprice\n"),
            ("name rate = B1\n", "name Rate = B1\n"),
            ("A {bold}\n", "A {bold color=#ff0000}\n"),
        ] {
            assert_eq!(respell(old, new, false), new);
        }
        let table = |question: &str| format!("::: table A\na ? {question}\nb\n:::\n");
        // A new column has the name that is all that a record said.
        let new = "::: table A\na\nBea\n\n| x |\n:::\n";
        assert_eq!(
            respell("::: table A\na\n\n| Bea |\n| x |\n:::\n", new, false),
            new
        );
        let new = table("Is a=b?");
        assert_eq!(respell(&table("Is a = b?"), &new, false), new);
        // The first records stand apart from the columns.
        let new = "::: table A\na\n\n| x\n:::\n";
        assert_eq!(respell("::: table A\na\n:::\n", new, false), new);
        // The question for the records keeps its spelling, and another one takes its place.
        let table = |question: &str, more: &str| {
            format!("::: table A\n{question}\na   {{bold}}\n\n| 1\n{more}:::\n")
        };
        let old = table("  ?Each [B]", "");
        let new = |question: &str, more: &str| table(question, more).replace("a   ", "a ");
        assert_eq!(
            respell(&old, &new("? Each [B]", "| 2\n"), false),
            table("  ?Each [B]", "| 2\n")
        );
        assert_eq!(
            respell(&old, &new("? All [B]", ""), false),
            table("? All [B]", "")
        );
    }
}
