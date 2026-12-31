//! Finds how a text comes from those beside it, from one or a few that somebody wrote: from
//! `Smith, John` and `J. Smith` that it is the first letter of the last word, `. ` and the first
//! word.
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap},
};

/// Longer ones are written with a formula.
const LONGEST: usize = 200;
/// So many ways are tried before it gives up.
const MOST: usize = 20_000;

/// A part of a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    Whole,
    /// One of its words, from the start or from the end.
    Word(usize, bool),
    /// The first letters of a word.
    Letters(usize, usize),
    /// A number, also with signs between its digits.
    Number(usize),
    /// What is before or after the first or the last one of a sign.
    Before(char, bool),
    After(char, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Case {
    Same,
    Upper,
    Lower,
    /// Each word begins with a capital.
    Title,
}

/// What the text is made of, one after the other.
#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Text(String),
    Of(usize, Part, Case),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Way(Vec<Piece>);

fn words(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

impl Part {
    fn of(self, text: &str) -> Option<&str> {
        let at = |sign: char, is_last: bool| match is_last {
            true => text.rfind(sign),
            false => text.find(sign),
        };
        let part = match self {
            Self::Whole => text.trim(),
            Self::Word(at, false) => words(text).nth(at)?,
            Self::Word(at, true) => words(text).nth_back(at)?,
            Self::Letters(at, count) => {
                let word = words(text).nth(at)?;
                let (end, letter) = word.char_indices().nth(count - 1)?;
                &word[..end + letter.len_utf8()]
            }
            Self::Number(at) => text
                .split(|letter: char| !letter.is_ascii_digit() && !matches!(letter, '.' | ','))
                .map(|number| number.trim_matches(['.', ',']))
                .filter(|number| !number.is_empty())
                .nth(at)?,
            Self::Before(sign, is_last) => text[..at(sign, is_last)?].trim(),
            Self::After(sign, is_last) => text[at(sign, is_last)? + sign.len_utf8()..].trim(),
        };
        (!part.is_empty()).then_some(part)
    }

    /// Those that a text has.
    fn all(text: &str) -> Vec<Self> {
        let count = words(text).count().min(8);
        let mut all = vec![Self::Whole];
        all.extend((0..count).map(|at| Self::Word(at, false)));
        all.extend((0..count).map(|at| Self::Word(at, true)));
        for at in 0..count {
            all.extend((1..=4).map(|letters| Self::Letters(at, letters)));
        }
        all.extend((0..4).map(Self::Number));
        let mut signs: Vec<char> = text.chars().filter(|c| !c.is_alphanumeric()).collect();
        signs.sort_unstable();
        signs.dedup();
        for sign in signs.into_iter().take(8) {
            for is_last in [false, true] {
                all.push(Self::Before(sign, is_last));
                all.push(Self::After(sign, is_last));
            }
        }
        all.retain(|part| part.of(text).is_some());
        all
    }

    fn cost(self) -> u32 {
        match self {
            Self::Whole => 8,
            // The second of two is rather the last one.
            Self::Word(at, is_last) => 10 + 2 * at as u32 + u32::from(is_last),
            Self::Letters(at, count) => 10 + at as u32 + count as u32,
            Self::Number(at) => 12 + at as u32,
            Self::Before(_, is_last) | Self::After(_, is_last) => 11 + u32::from(is_last),
        }
    }
}

impl Case {
    const ALL: [Self; 4] = [Self::Same, Self::Upper, Self::Lower, Self::Title];

    fn of(self, text: &str) -> String {
        match self {
            Self::Same => text.to_owned(),
            Self::Upper => text.to_uppercase(),
            Self::Lower => text.to_lowercase(),
            Self::Title => {
                let mut is_inside = false;
                let mut title = String::with_capacity(text.len());
                for letter in text.chars() {
                    match is_inside {
                        true => title.extend(letter.to_lowercase()),
                        false => title.extend(letter.to_uppercase()),
                    }
                    is_inside = letter.is_alphanumeric() || letter == '\'';
                }
                title
            }
        }
    }
}

impl Way {
    /// The text for one that has these beside it. Nothing if a part of it is missing.
    pub fn apply(&self, beside: &[String]) -> Option<String> {
        let mut text = String::new();
        for piece in &self.0 {
            match piece {
                Piece::Text(own) => text += own,
                Piece::Of(column, part, case) => text += &case.of(part.of(beside.get(*column)?)?),
            }
        }
        Some(text)
    }

    /// The simplest way that gives all the examples: what is beside each, and what was written.
    pub fn find(examples: &[(Vec<String>, String)]) -> Option<Self> {
        let (beside, text) = examples.first()?;
        if examples
            .iter()
            .any(|(_, text)| text.is_empty() || text.len() > LONGEST)
        {
            return None;
        }
        // What each part is in each example, without those that are nowhere in the first text.
        let mut parts: Vec<(Piece, u32, Vec<String>)> = Vec::new();
        for (column, source) in beside.iter().enumerate() {
            for part in Part::all(source) {
                for case in Case::ALL {
                    let piece = Piece::Of(column, part, case);
                    let way = Way(vec![piece.clone()]);
                    let given = examples.iter().map(|(beside, _)| way.apply(beside));
                    let Some(given) = given.collect::<Option<Vec<_>>>() else {
                        continue;
                    };
                    if !text.contains(&given[0]) {
                        continue;
                    }
                    let cost = part.cost() + if case == Case::Same { 0 } else { 2 };
                    let same = parts.iter_mut().find(|(_, _, there)| *there == given);
                    match same {
                        Some(there) if there.1 <= cost => {}
                        Some(there) => (there.0, there.1) = (piece, cost),
                        None => parts.push((piece, cost, given)),
                    }
                }
            }
        }
        Self::cheapest(examples, &parts)
    }

    /// Goes from the starts of all the texts to their ends, by the cheapest steps.
    fn cheapest(
        examples: &[(Vec<String>, String)],
        parts: &[(Piece, u32, Vec<String>)],
    ) -> Option<Self> {
        /// How far each text is written, and whether the last step was a text of its own.
        type State = (Vec<usize>, bool);
        #[derive(PartialEq, Eq)]
        struct Open(u32, State);
        impl Ord for Open {
            fn cmp(&self, other: &Self) -> Ordering {
                other.0.cmp(&self.0).then_with(|| other.1.cmp(&self.1))
            }
        }
        impl PartialOrd for Open {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        let start: State = (vec![0; examples.len()], false);
        // How one came to each, and at what cost.
        let mut best: HashMap<State, (u32, Option<(State, Piece)>)> = HashMap::new();
        best.insert(start.clone(), (0, None));
        let mut open = BinaryHeap::from([Open(0, start)]);
        let mut end = None;
        while let Some(Open(cost, state)) = open.pop() {
            if best[&state].0 < cost {
                continue;
            }
            let rests = || {
                examples
                    .iter()
                    .zip(&state.0)
                    .map(|((_, text), at)| &text[*at..])
            };
            if rests().all(str::is_empty) {
                end = Some(state);
                break;
            }
            if best.len() > MOST {
                return None;
            }
            let mut steps = Vec::new();
            // The same letter in all of them.
            let letter = rests().next().and_then(|rest| rest.chars().next());
            if let Some(letter) = letter.filter(|l| rests().all(|rest| rest.starts_with(*l))) {
                let is_word = letter.is_alphanumeric();
                let begins = match (is_word, state.1) {
                    (true, false) => 20,
                    (false, false) => 1,
                    (_, true) => 0,
                };
                let to = state.0.iter().map(|at| at + letter.len_utf8()).collect();
                let cost = begins + if is_word { 4 } else { 2 };
                steps.push((cost, (to, is_word), Piece::Text(letter.to_string())));
            }
            for (piece, cost, given) in parts {
                let fits = rests()
                    .zip(given)
                    .all(|(rest, given)| rest.starts_with(&**given));
                if fits {
                    let to = state
                        .0
                        .iter()
                        .zip(given)
                        .map(|(at, given)| at + given.len());
                    steps.push((*cost, (to.collect(), false), piece.clone()));
                }
            }
            for (step, to, piece) in steps {
                let cost = cost + step;
                if best.get(&to).is_none_or(|(there, _)| cost < *there) {
                    best.insert(to.clone(), (cost, Some((state.clone(), piece))));
                    open.push(Open(cost, to));
                }
            }
        }
        let mut state = end?;
        let mut pieces = Vec::new();
        while let Some((_, Some((from, piece)))) = best.remove(&state) {
            match (piece, pieces.last_mut()) {
                (Piece::Text(letter), Some(Piece::Text(text))) => text.insert_str(0, &letter),
                (piece, _) => pieces.push(piece),
            }
            state = from;
        }
        pieces.reverse();
        let reads = pieces.iter().any(|piece| matches!(piece, Piece::Of(..)));
        reads.then_some(Self(pieces))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_is_found_from_one_or_two_examples() {
        let row = |beside: &[&str]| {
            beside
                .iter()
                .map(|text| text.to_string())
                .collect::<Vec<_>>()
        };
        let cases: &[(&[(&[&str], &str)], &[&str], Option<&str>)] = &[
            (
                &[(&["John Smith"], "John")],
                &["Ana María Ruiz"],
                Some("Ana"),
            ),
            (
                &[(&["John Smith"], "Smith, John")],
                &["Eve Holt"],
                Some("Holt, Eve"),
            ),
            (
                &[(&["John", "Smith"], "J. Smith")],
                &["Ana", "Ruiz"],
                Some("A. Ruiz"),
            ),
            (&[(&["John Smith"], "JS")], &["ana ruiz"], Some("ar")),
            (
                &[(&["John", "Smith"], "john.smith@firm.com")],
                &["Ana", "Ruiz"],
                Some("ana.ruiz@firm.com"),
            ),
            (
                &[(&["ana@firm.com"], "firm.com")],
                &["eve@law.co.uk"],
                Some("law.co.uk"),
            ),
            (
                &[(&["INV-2026-0041"], "0041")],
                &["INV-2025-0007"],
                Some("0007"),
            ),
            (&[(&["£1,200 due"], "1,200")], &["£950 due"], Some("950")),
            (
                &[(&["SMITH, JOHN"], "John Smith")],
                &["RUIZ, ANA"],
                Some("Ana Ruiz"),
            ),
            (
                &[(&["Smith"], "Dear Smith,")],
                &["Ruiz"],
                Some("Dear Ruiz,"),
            ),
            // The first one can be the first word or the last but one.
            (
                &[(&["John Smith"], "John"), (&["Ana María Ruiz"], "María")],
                &["Leo Max Tom Berg"],
                Some("Tom"),
            ),
            (&[(&["John Smith"], "Smith")], &["Cher"], Some("Cher")),
            (&[(&["John Smith"], "Paris")], &["Ana Ruiz"], None),
            (
                &[(&["John Smith"], "John"), (&["Ana Ruiz"], "Ruiz")],
                &["Eve Holt"],
                None,
            ),
        ];
        for (examples, beside, expected) in cases {
            let given = examples.iter();
            let given: Vec<_> = given
                .map(|(beside, text)| (row(beside), text.to_string()))
                .collect();
            let way = Way::find(&given);
            let text = way.as_ref().and_then(|way| way.apply(&row(beside)));
            assert_eq!(text.as_deref(), *expected, "{examples:?} {way:?}");
        }
    }
}
