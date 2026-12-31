//! Marks around the words of a cell, which are those of Folio Text. Around a whole cell they are
//! its look, whatever it holds.

use std::ops::Range;

pub use folio_format::marks::Emphasis;
use folio_format::marks::{Mark, Part, is_sign, marks_of_cell, nest};

use crate::value::Input;

/// A text of which only a part stands out.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Marked {
    text: String,
    /// In order, each with something.
    runs: Vec<(Range<usize>, Emphasis)>,
}

impl Marked {
    /// `None` if nothing in it stands out. Spaces around the words do not.
    pub fn new(text: String, runs: &[(Range<usize>, Emphasis)]) -> Option<Self> {
        let mut each = vec![Emphasis::NONE; text.len()];
        for (range, emphasis) in runs {
            for one in &mut each[range.clone()] {
                *one = one.with(*emphasis);
            }
        }
        Self::of(text, &each)
    }

    /// With what each byte has.
    fn of(text: String, each: &[Emphasis]) -> Option<Self> {
        if each.iter().all(|emphasis| emphasis.is_none()) {
            return None;
        }
        let letters: Vec<_> = text.char_indices().collect();
        let mut own = vec![Emphasis::NONE; letters.len()];
        for (run, style) in nest(&parts(&letters, each)) {
            for emphasis in &mut own[run] {
                *emphasis = emphasis.with(Emphasis::of(style));
            }
        }
        let mut runs: Vec<(Range<usize>, Emphasis)> = Vec::new();
        for ((at, c), emphasis) in letters.into_iter().zip(own) {
            let end = at + c.len_utf8();
            match runs.last_mut() {
                Some((range, same)) if range.end == at && *same == emphasis => range.end = end,
                _ if emphasis.is_none() => {}
                _ => runs.push((at..end, emphasis)),
            }
        }
        (!runs.is_empty()).then_some(Self { text, runs })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn runs(&self) -> &[(Range<usize>, Emphasis)] {
        &self.runs
    }

    /// The same without some of what stands out.
    pub fn without(&self, emphasis: Emphasis) -> Input {
        let runs = self.runs.iter();
        let runs: Vec<_> = runs.map(|(r, e)| (r.clone(), *e - emphasis)).collect();
        match Self::new(self.text.clone(), &runs) {
            Some(marked) => Input::Marked(marked),
            None => Input::Text(self.text.clone()),
        }
    }

    /// As it is written and typed.
    pub fn write(&self) -> String {
        self.write_within(Emphasis::NONE)
    }

    /// The same with marks around all of it.
    pub fn write_within(&self, around: Emphasis) -> String {
        write_cell(
            &Input::Marked(self.clone()),
            around,
            &Input::parse,
            &String::new,
        )
    }

    /// What all its words have, and what is left of it without that.
    fn split(self) -> (Input, Emphasis) {
        let mut all = Emphasis::ALL;
        let mut at = 0;
        for (range, emphasis) in &self.runs {
            if !self.text[at..range.start].trim().is_empty() {
                all = Emphasis::NONE;
            }
            if !self.text[range.clone()].trim().is_empty() {
                all = all & *emphasis;
            }
            at = range.end;
        }
        if !self.text[at..].trim().is_empty() {
            all = Emphasis::NONE;
        }
        (self.without(all), all)
    }
}

/// The letters of a cell with what each byte has. Nothing raised or lowered goes on to a new line.
fn parts(letters: &[(usize, char)], each: &[Emphasis]) -> Vec<Part> {
    let parts = letters.iter().map(|(at, c)| Part {
        emphasis: match c {
            '\n' | '\r' => each[*at] - Emphasis::SCRIPTS,
            _ => each[*at],
        },
        is_space: c.is_whitespace(),
    });
    parts.collect()
}

/// What the text of a cell holds, and the marks around all of it. `value` reads a text without
/// marks.
pub fn read_cell(text: &str, value: &dyn Fn(&str) -> Input) -> (Input, Emphasis) {
    if !text.contains(is_sign) || text.starts_with('=') && !starts_highlighted(text) {
        return (value(text), Emphasis::NONE);
    }
    // A formula has signs of its own.
    if let Some((formula, around)) = formula_within(text) {
        return (value(formula), around);
    }
    let quoted = text.strip_prefix('\'');
    let (mut plain, mut each) = read_marks(quoted.unwrap_or(text));
    let mut is_quoted = quoted.is_some();
    // All of it stands out, with the `'`.
    if !is_quoted && plain.starts_with('\'') && !each[0].is_none() && !each[0].has(Emphasis::CODE) {
        let all = each.iter().fold(Emphasis::ALL, |all, one| all & *one);
        if !all.is_none() {
            plain.remove(0);
            each.remove(0);
            is_quoted = true;
        }
    }
    let (input, all) = match Marked::of(plain.clone(), &each) {
        Some(marked) => marked.split(),
        None => (Input::Text(plain), Emphasis::NONE),
    };
    let is_text = is_quoted || all.has(Emphasis::CODE);
    let input = match input {
        Input::Text(text) if !is_text && !text.starts_with(['=', '\'']) => value(&text),
        input => input,
    };
    (input, all)
}

/// `==x==` is no formula.
fn starts_highlighted(text: &str) -> bool {
    let is_first = |mark: &Mark| mark.opens == (0..2);
    text.starts_with("==") && marks_of_cell(text).0.iter().any(is_first)
}

/// The formula in marks around all of a cell. In code it is a text.
fn formula_within(text: &str) -> Option<(&str, Emphasis)> {
    let (mut inside, mut around) = (text, Emphasis::NONE);
    loop {
        let is_highlighted = inside.len() > 4 && inside.starts_with("==") && inside.ends_with("==");
        if inside.starts_with('=') && !is_highlighted {
            break;
        }
        let (less, one) = (Emphasis::ALL - Emphasis::CODE - around)
            .styles()
            .find_map(|style| {
                let less = inside.strip_prefix(style.sign())?;
                Some((less.strip_suffix(style.sign())?, Emphasis::of(style)))
            })?;
        (inside, around) = (less, around.with(one));
    }
    (!around.is_none() && inside.trim_end().len() > 1).then_some((inside, around))
}

/// The same for what a person types. A sign inside of a word, as in `2*3*4`, is what it is,
/// unless the text `has_marks` already. Raised and lowered letters are inside of words, but
/// `2^3^4` are numbers.
pub fn read_typed(text: &str, has_marks: bool, value: &dyn Fn(&str) -> Input) -> (Input, Emphasis) {
    let inside = |mark: &Mark| {
        let before = text[..mark.opens.start].chars().next_back();
        let after = text[mark.closes.end..].chars().next();
        match Emphasis::SCRIPTS.has(Emphasis::of(mark.style)) {
            true => [before, after]
                .iter()
                .all(|c| c.is_some_and(|c| c.is_ascii_digit())),
            false => [before, after]
                .iter()
                .any(|c| c.is_some_and(char::is_alphanumeric)),
        }
    };
    match !has_marks && marks_of_cell(text).0.iter().any(inside) {
        true => (value(text), Emphasis::NONE),
        false => read_cell(text, value),
    }
}

/// The text of a cell as a person gets it to change it, which [`read_typed`] reads as the same.
pub fn typed_text(text: &str, around: Emphasis) -> String {
    let input = Input::Text(text.into());
    let value = |text: &str| Input::Text(text.into());
    match read_typed(text, false, &value) == (input.clone(), around) {
        true => text.into(),
        false => write_cell(&input, around, &value, &|| text.into()),
    }
}

/// The text without its marks, and what each byte of it has.
fn read_marks(source: &str) -> (String, Vec<Emphasis>) {
    let (marks, hidden) = marks_of_cell(source);
    let mut each = vec![Some(Emphasis::NONE); source.len()];
    hidden.into_iter().for_each(|at| each[at] = None);
    // The outer ones come first.
    for mark in marks {
        let one = Emphasis::of(mark.style);
        for emphasis in each[mark.opens.end..mark.closes.start].iter_mut().flatten() {
            *emphasis = emphasis.with(one);
        }
        each[mark.opens].fill(None);
        each[mark.closes].fill(None);
    }
    let mut text = String::new();
    let mut kept = Vec::new();
    for (at, c) in source.char_indices() {
        if let Some(emphasis) = each[at] {
            text.push(c);
            kept.resize(text.len(), emphasis);
        }
    }
    (text, kept)
}

/// The text of a cell with the marks that say how it looks. `value` reads one without marks, and
/// `plain` is how it is written without any.
pub(crate) fn write_cell(
    input: &Input,
    around: Emphasis,
    value: &dyn Fn(&str) -> Input,
    plain: &dyn Fn() -> String,
) -> String {
    let (text, runs) = match input {
        Input::Text(text) => (text.as_str(), &[][..]),
        Input::Marked(marked) => (marked.text(), marked.runs()),
        // Code is a text.
        _ => {
            let (plain, around) = (plain(), around - Emphasis::CODE);
            if plain.starts_with('=') || around.is_none() {
                return around.around(&plain);
            }
            return with_marks(&plain, &vec![around; plain.len()], &|_| false);
        }
    };
    if around.is_none() && runs.is_empty() && !text.contains(is_sign) {
        return plain();
    }
    let mut each = vec![around; text.len()];
    for (range, emphasis) in runs {
        each[range.clone()].fill(around.with(*emphasis));
    }
    let expected = (input, around);
    let is_right = |text: &String| {
        let (input, around) = read_cell(text, value);
        (&input, around) == expected
    };
    let quoted = (format!("'{text}"), [&[around][..], &each].concat());
    let as_it_is = (text.to_owned(), each);
    for is_escaped in [false, true] {
        for (text, each) in [&as_it_is, &quoted] {
            let whole = with_marks(text, each, &|_| is_escaped);
            if !is_right(&whole) {
                continue;
            }
            // Only signs that would be marks get a `\`, and then all of the same kind.
            let mut needed: Vec<char> = Vec::new();
            for c in text.chars().filter(|c| is_escaped && is_sign(*c)) {
                if !needed.contains(&c) {
                    needed.push(c);
                }
            }
            let mut best = whole;
            for c in needed.clone() {
                let less: Vec<_> = needed.iter().copied().filter(|other| *other != c).collect();
                let shorter = with_marks(text, each, &|c| less.contains(&c));
                if is_right(&shorter) {
                    (needed, best) = (less, shorter);
                }
            }
            return best;
        }
    }
    // Code cannot hold a "`", and marks of other words can be in the way.
    let bare = Input::Text(text.into());
    match (runs.is_empty(), around.has(Emphasis::CODE)) {
        (_, true) => write_cell(input, around - Emphasis::CODE, value, plain),
        (true, false) => plain(),
        (false, false) => {
            let without_code =
                Marked::new(text.into(), runs).map(|all| all.without(Emphasis::CODE));
            let without_code = without_code.filter(|less| less != input).unwrap_or(bare);
            write_cell(&without_code, around, value, &|| {
                Input::Text(text.into()).spell()
            })
        }
    }
}

/// The words with their marks, and a `\` before the signs that are none.
fn with_marks(text: &str, each: &[Emphasis], is_escaped: &dyn Fn(char) -> bool) -> String {
    let letters: Vec<_> = text.char_indices().collect();
    let runs = nest(&parts(&letters, each));
    let mut out = String::new();
    // A `\` of the text that stands before a sign is written twice.
    let sign = |out: &mut String, sign: &str| {
        let slashes = out.len() - out.trim_end_matches('\\').len();
        out.extend(std::iter::repeat_n('\\', slashes));
        out.push_str(sign);
    };
    let mut open: Vec<(Range<usize>, Emphasis)> = Vec::new();
    let mut later = runs.into_iter().peekable();
    for at in 0..=letters.len() {
        while let Some((_, one)) = open.pop_if(|(run, _)| run.end == at) {
            let closes: String = one.styles().map(|style| style.sign()).collect();
            match one {
                Emphasis::CODE => out.push_str(&closes),
                _ => sign(&mut out, &closes),
            }
        }
        while let Some((run, style)) = later.next_if(|(run, _)| run.start == at) {
            sign(&mut out, style.sign());
            open.push((run, Emphasis::of(style)));
        }
        let Some((_, c)) = letters.get(at) else {
            break;
        };
        let all = open.iter().fold(Emphasis::NONE, |all, (_, one)| all | *one);
        let is_code = all.has(Emphasis::CODE);
        if is_sign(*c) && !is_code {
            sign(&mut out, if is_escaped(*c) { "\\" } else { "" });
        }
        if c.is_whitespace() && !is_code && !(all & Emphasis::SCRIPTS).is_none() {
            out.push('\\');
        }
        out.push(*c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> (Input, Emphasis) {
        read_cell(text, &Input::parse)
    }

    fn write(input: &Input, around: Emphasis) -> String {
        write_cell(input, around, &Input::parse, &|| input.spell())
    }

    #[test]
    fn marks_around_a_cell_are_its_look() {
        let bold = Emphasis::BOLD;
        let text = |text: &str| Input::Text(text.into());
        for (cell, input, around) in [
            ("**Rent**", text("Rent"), bold),
            ("**1,240**", Input::parse("1,240"), bold),
            ("**-5**", Input::parse("-5"), bold),
            ("*2026-12-23*", Input::parse("2026-12-23"), Emphasis::ITALIC),
            ("**TRUE**", Input::Boolean(true), bold),
            ("**=SUM(B2:B3)**", Input::Formula("SUM(B2:B3)".into()), bold),
            ("*=A1*B1*", Input::Formula("A1*B1".into()), Emphasis::ITALIC),
            (
                "***=A1***",
                Input::Formula("A1".into()),
                bold | Emphasis::ITALIC,
            ),
            (
                "=A1*B1*C1",
                Input::Formula("A1*B1*C1".into()),
                Emphasis::NONE,
            ),
            (
                "**__~~x~~__**",
                text("x"),
                bold | Emphasis::UNDERLINE | Emphasis::STRIKE,
            ),
            ("**'007 is it**", text("007 is it"), bold),
            ("**'12**", text("12"), bold),
            ("2\\*3\\*4", text("2*3*4"), Emphasis::NONE),
            ("5 * 3", text("5 * 3"), Emphasis::NONE),
            ("___", text("___"), Emphasis::NONE),
            ("**", text("**"), Emphasis::NONE),
            ("C:\\new", text("C:\\new"), Emphasis::NONE),
            ("==x==", text("x"), Emphasis::HIGHLIGHT),
            ("==1,240==", Input::parse("1,240"), Emphasis::HIGHLIGHT),
            ("===A1==", Input::Formula("A1".into()), Emphasis::HIGHLIGHT),
            (
                "**===A1==**",
                Input::Formula("A1".into()),
                bold | Emphasis::HIGHLIGHT,
            ),
            ("=A1=B1", Input::Formula("A1=B1".into()), Emphasis::NONE),
            ("^1^", Input::parse("1"), Emphasis::SUPERSCRIPT),
            ("`x`", text("x"), Emphasis::CODE),
            ("`=A1*B1`", text("=A1*B1"), Emphasis::CODE),
            ("`12`", text("12"), Emphasis::CODE),
            (
                "https://a.org/x__y__z",
                text("https://a.org/x__y__z"),
                Emphasis::NONE,
            ),
        ] {
            assert_eq!(read(cell), (input.clone(), around), "{cell}");
            let written = write(&input, around);
            assert_eq!(read(&written), (input, around), "{cell}: {written}");
        }
        assert_eq!(write(&text("2*3*4"), Emphasis::NONE), "2\\*3\\*4");
        assert_eq!(write(&text("5 * 3"), bold), "**5 * 3**");
        assert_eq!(write(&text("12"), bold), "**'12**");
        assert_eq!(
            write(&text("12"), Emphasis::ALL - Emphasis::SCRIPTS),
            "***__~~==`12`==~~__***"
        );
        assert_eq!(
            write(&text("a = b, a**b, c**d"), Emphasis::NONE),
            "a = b, a\\*\\*b, c\\*\\*d"
        );
    }

    #[test]
    fn a_part_of_a_text_can_have_marks() {
        for (cell, text, runs) in [
            (
                "Start with **Alder**",
                "Start with Alder",
                vec![(11..16, Emphasis::BOLD)],
            ),
            ("1**2**4", "124", vec![(1..2, Emphasis::BOLD)]),
            ("'=A1 is *it*", "=A1 is it", vec![(7..9, Emphasis::ITALIC)]),
            ("H~2~O", "H2O", vec![(1..2, Emphasis::SUBSCRIPT)]),
            (
                "==New== and `=A1`",
                "New and =A1",
                vec![(0..3, Emphasis::HIGHLIGHT), (8..11, Emphasis::CODE)],
            ),
            (
                "***very** important* it is",
                "very important it is",
                vec![
                    (0..4, Emphasis::BOLD | Emphasis::ITALIC),
                    (4..14, Emphasis::ITALIC),
                ],
            ),
            (
                "a **b *c***",
                "a b c",
                vec![
                    (2..4, Emphasis::BOLD),
                    (4..5, Emphasis::BOLD | Emphasis::ITALIC),
                ],
            ),
        ] {
            let marked = Marked::new(text.into(), &runs).unwrap();
            assert_eq!(marked.runs(), runs);
            assert_eq!(read(cell), (Input::Marked(marked.clone()), Emphasis::NONE));
            assert_eq!(marked.write(), cell);
        }
        // What a person types inside of a word is no mark.
        let plain = |text: &str| Input::Text(text.into());
        for typed in ["2*3*4", "2^3^4", "a **b** c", "\\*\\*x\\*\\*", "5*x + 3*y"] {
            let (input, _) = read_typed(typed, false, &plain);
            let text = input.as_text().unwrap();
            assert_eq!(matches!(input, Input::Marked(_)), typed.contains("**b"));
            if input == plain(text) {
                assert_eq!(typed_text(text, Emphasis::NONE), typed);
            }
        }
        assert_eq!(read_typed("H~2~O", false, &plain).0, read("H~2~O").0);
        // All of it is bold, and a part is italic too.
        let (input, around) = read("**all of *it***");
        assert_eq!(around, Emphasis::BOLD);
        assert_eq!(write(&input, around), "**all of *it***");
        assert_eq!(write(&input, Emphasis::NONE), "all of *it*");
    }

    proptest::proptest! {
        /// The same words stand out as in a document.
        #[test]
        fn marks_are_those_of_a_document(line in "x[ab *_~=^`]{0,14}") {
            use folio_format::Kind;
            let document = folio_format::parse(&line);
            let mut each = vec![Some(Emphasis::NONE); line.len()];
            for node in document.blocks().flat_map(|block| block.descendants()) {
                let one = match node.kind() {
                    Kind::Bold => Emphasis::BOLD,
                    Kind::Italic => Emphasis::ITALIC,
                    Kind::Underline => Emphasis::UNDERLINE,
                    Kind::Strike => Emphasis::STRIKE,
                    Kind::Highlight => Emphasis::HIGHLIGHT,
                    Kind::Superscript => Emphasis::SUPERSCRIPT,
                    Kind::Subscript => Emphasis::SUBSCRIPT,
                    Kind::Code => Emphasis::CODE,
                    Kind::Markup => {
                        each[node.span()].fill(None);
                        continue;
                    }
                    _ => continue,
                };
                each[node.span()].iter_mut().flatten().for_each(|e| *e = e.with(one));
            }
            let (text, read) = read_marks(&line);
            let kept: Vec<_> = each.iter().copied().flatten().collect();
            proptest::prop_assert_eq!((text.len(), read), (kept.len(), kept));
        }

        #[test]
        fn what_is_written_is_read_again(
            text in "[ab *_~^`\\\\'=0-9é\n]{1,10}",
            marks in proptest::collection::vec((0usize..10, 0usize..10, 0u8..=255), 0..3),
            around in 0u8..=255,
        ) {
            let one = |bits| Emphasis::NONE.with(Emphasis::from_bits(bits) - Emphasis::SUPERSCRIPT);
            let around = one(around);
            let runs: Vec<_> = marks.iter().filter_map(|&(a, b, bits)| {
                let (a, b) = (a.min(b).min(text.len()), a.max(b).min(text.len()));
                let is_whole = text.is_char_boundary(a) && text.is_char_boundary(b);
                is_whole.then_some((a..b, one(bits) - around))
            }).collect();
            let input = Marked::new(text.clone(), &runs).map(Input::Marked);
            let input = input.unwrap_or(Input::Text(text.clone()));
            let around = if text.trim().is_empty() { Emphasis::NONE } else { around };
            // Code cannot hold its own sign.
            let is_whole = !text.contains('`')
                && ((around & Emphasis::SCRIPTS).is_none() || !text.contains([' ', '\n']));
            let around = if is_whole { around } else { around - Emphasis::CODE };
            let written = write(&input, around);
            let (again, all) = read(&written);
            // Only marks that no order can hold apart are left out, never a word.
            let plain = |input: &Input| match input {
                Input::Marked(marked) => marked.text().to_string(),
                Input::Text(text) => text.clone(),
                other => format!("{other:?}"),
            };
            proptest::prop_assert_eq!(plain(&again), text, "{}", written);
            if runs.is_empty() {
                proptest::prop_assert_eq!((again, all), (input, around), "{}", written);
            }
        }
    }
}
