//! What is typed on a plain keyboard, as it is printed: “quotes”, dashes and an
//! ellipsis. The key is typed first, so one undo gives it back.
use folio_format::TextRole;
use gpui_kit::*;

use crate::{Editor, Selection, document::EditKind, projection::Block};

/// How many bytes before the caret become which text, once the last character of
/// `before` was typed.
fn improved(before: &str) -> Option<(usize, String)> {
    let mut back = before.chars().rev();
    let typed = back.next()?;
    let previous = back.next();
    let opens = previous
        .is_none_or(|previous| previous.is_whitespace() || "([{<-–—/“‘«„|".contains(previous));
    // A dash stands between two things, so that a list or a line of dashes stays.
    let has_text = |before: &str| {
        let last = before.trim_end().chars().next_back();
        last.is_some_and(|last| last.is_alphanumeric() || ")]”’»%.,;:!?\"'".contains(last))
    };
    match typed {
        '"' => Some((1, if opens { "“" } else { "”" }.into())),
        '\'' => Some((1, if opens { "‘" } else { "’" }.into())),
        '.' if before.ends_with("...") && !before.ends_with("....") => Some((3, "…".into())),
        ' ' => {
            let (rest, dash) = match before.strip_suffix(" -- ") {
                Some(rest) => (rest, 3),
                None => (before.strip_suffix(" - ")?, 2),
            };
            has_text(rest).then(|| (dash, "– ".into()))
        }
        typed if typed.is_alphanumeric() => {
            let rest = before.strip_suffix(typed)?.strip_suffix("--")?;
            let is_word = rest.ends_with(|last: char| !last.is_whitespace() && last != '-');
            (is_word && has_text(rest)).then(|| (2 + typed.len_utf8(), format!("—{typed}")))
        }
        _ => None,
    }
}

/// The words before a place of the source, with how many bytes there are the same
/// in both, if they are words and not code, a formula or an address.
fn words_before(block: &Block, offset: usize) -> Option<(&str, usize)> {
    let segment = block
        .segments
        .iter()
        .find(|segment| segment.source.start < offset && offset <= segment.source.end)?;
    if segment.atomic
        || segment.style.code
        || segment.style.role == TextRole::Autolink
        || segment.source.len() != segment.display.len()
    {
        return None;
    }
    let same = offset - segment.source.start;
    let before = block.text.get(..segment.display.start + same)?;
    let word = before.split_whitespace().next_back().unwrap_or_default();
    let is_address = ["://", "www.", "mailto:"]
        .iter()
        .any(|part| word.contains(part));
    (!is_address).then_some((before, same))
}

impl Editor {
    /// Whether quotes and dashes are improved in Rich Text as one types.
    pub fn set_smart_typing(&mut self, is_on: bool) {
        self.smart_typing = is_on;
    }

    /// Call after `typed` was put at each selection.
    pub(crate) fn improve_typed(
        &mut self,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.smart_typing || typed.chars().count() != 1 {
            return;
        }
        let is_rich = self.formatted.as_ref().is_some_and(|now| !now.show_markup);
        let (true, Some(projection)) = (is_rich, &self.projection) else {
            return;
        };
        let projection = projection.borrow();
        let improve = |selection: &Selection| {
            let at = selection.head;
            let cell = projection.cell_at(at, false);
            let block = cell.unwrap_or_else(|| projection.at(at, false).1);
            let (before, same) = words_before(&block, at)?;
            let (length, text) = improved(before).filter(|(length, _)| *length <= same)?;
            Some((length, text))
        };
        let selections = self.selections();
        let mut all = selections.iter().map(improve);
        // Several carets get the same, or nothing.
        let Some(Some((length, text))) = all.next() else {
            return;
        };
        if !all.all(|other| other.as_ref() == Some(&(length, text.clone()))) {
            return;
        }
        drop(projection);
        let over = selections.iter().map(|selection| Selection {
            anchor: selection.head - length,
            head: selection.head,
        });
        // What was just typed is inside its style or its cell, and stays there.
        self.replace(over.collect(), &text, EditKind::Command, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::improved;

    #[test]
    fn keys_become_what_is_printed() {
        for (before, after) in [
            ("\"", "“"),
            ("the (\"", "the (“"),
            ("the \"Seller\"", "the \"Seller”"),
            ("don'", "don’"),
            ("say '", "say ‘"),
            ("and so on...", "and so on…"),
            ("Madrid - ", "Madrid – "),
            ("2026 -- ", "2026 – "),
            ("word--w", "word—w"),
        ] {
            let (length, text) = improved(before).expect(before);
            assert_eq!(format!("{}{text}", &before[..before.len() - length]), after);
        }
        for same in [
            "- ", "a - b", " -- ", "a --f", "--w", "----w", "....", "a-b", "", "| - ",
        ] {
            assert_eq!(improved(same), None, "{same}");
        }
    }
}
