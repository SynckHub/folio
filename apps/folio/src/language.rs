//! The language of a folio, which nobody has to say: a new folio has that of the computer, and
//! on a computer with several, the words tell it.

use std::{rc::Rc, sync::Arc};

use folio_format::{guess_language, is_same_language};
use gpui_kit::{App, Context, EntityId, SharedString};

use crate::workspace::Workspace;

/// How many bytes of text tell a language.
const ENOUGH: usize = 20_000;

/// `Spanish (Spain)`, or the tag that nobody has a name for.
pub(crate) fn name(tag: &str) -> SharedString {
    folio_editor::language_name(tag).map_or_else(|| tag.to_owned().into(), Into::into)
}

/// The language of a person who has only one.
pub(crate) fn only_one() -> Option<String> {
    #[cfg(not(test))]
    let all = folio_editor::person_languages();
    // The tests are the same on every computer.
    #[cfg(test)]
    let all = Vec::<String>::new();
    only(&all).map(str::to_owned)
}

fn only(all: &[String]) -> Option<&str> {
    let first = all.first()?;
    let is_one = all.iter().all(|tag| is_same_language(tag, first));
    is_one.then_some(first)
}

/// What is written, without the groups, the fields and the heads of what is on a slide, whose
/// words are always English.
fn words(source: &str) -> String {
    let is_head = |line: &&str| {
        let line = line.trim_start();
        let name = line.strip_prefix('[').and_then(|line| line.split_once(']'));
        line.starts_with(":::")
            || name.is_some_and(|(_, rest)| rest.trim().is_empty() || rest.starts_with(" {"))
    };
    let mut depth = 0_usize;
    let mut text = String::new();
    let lines = source.split_inclusive('\n').filter(|line| !is_head(line));
    for sign in lines.flat_map(str::chars) {
        match sign {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            '\n' => {
                depth = 0;
                text.push(sign);
            }
            _ if depth == 0 => text.push(sign),
            _ => {}
        }
        if text.len() >= ENOUGH {
            break;
        }
    }
    text
}

/// The language of these words, or else of a person who has only one.
fn language_of(source: &str, known: &[String]) -> Option<String> {
    let tags: Vec<_> = known.iter().map(String::as_str).collect();
    let told = guess_language(&words(source), &tags);
    told.or_else(|| only(known)).map(str::to_owned)
}

/// The languages of the person.
fn known(cx: &mut App) -> Rc<[String]> {
    #[cfg(not(test))]
    return folio_editor::known_languages(cx);
    // The tests are the same on every computer.
    #[cfg(test)]
    return cx
        .try_global::<Known>()
        .map_or_else(Rc::default, |known| known.0.clone());
}

/// The languages that a test gives to the person.
#[cfg(test)]
pub(crate) struct Known(pub Rc<[String]>);

#[cfg(test)]
impl gpui_kit::Global for Known {}

impl Workspace {
    /// Says the language of a folio that does not say it, before a change to it is saved. It
    /// is no step to undo, since nobody made it.
    pub(crate) fn say_language(&self, id: EntityId, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(id) else { return };
        let is_due = |cx: &App| {
            let view = tab.read(cx);
            let fields = view.editor.read(cx).package_fields();
            view.dirty && fields.is_some_and(|fields| fields.language().is_none())
        };
        tab.clone().update(cx, |view, cx| view.refresh_dirty(cx));
        if !is_due(cx) {
            return;
        }
        let view = tab.read(cx);
        let root = view.folio_path();
        // What a review gives back has only what was decided.
        let is_reviewed = |root| self.file_review(root).is_some();
        if root.as_deref().is_some_and(is_reviewed) {
            return;
        }
        let known = known(cx);
        let view = tab.read(cx);
        let editor = view.editor.read(cx);
        let Some(language) = language_of(&editor.snapshot().text(), &known) else {
            return;
        };
        let mut fields = (**editor.package_fields().unwrap()).clone();
        if fields.set("language", &language).is_err() {
            return;
        }
        let fields = Arc::new(fields);
        for tab in self.tabs.entries() {
            let view = tab.read(cx);
            if tab.entity_id() == id || root.is_some() && view.folio_path() == root {
                view.editor.clone().update(cx, |editor, cx| {
                    editor.set_package_fields(Some(fields.clone()), cx);
                });
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::language_of;

    #[test]
    fn a_folio_has_the_language_of_its_words_or_the_only_one() {
        let two = ["en-US", "es-MX"].map(str::to_owned);
        let spanish =
            "# Contrato {align=center}\nEl Vendedor {{seller.name}} entregará los bienes.\n";
        for (source, known, language) in [
            (spanish, &two[..], Some("es-MX")),
            (
                "The Seller shall deliver the goods to the Buyer.\n",
                &two,
                Some("en-US"),
            ),
            ("IBM {color=red}\n", &two, None),
            ("IBM\n", &two[1..], Some("es-MX")),
            (
                "::: slide {hidden}\n# Los compradores\n[text] {shape=rounded}\n  El comprador paga el precio cuando se firma\n[column]\n",
                &two,
                Some("es-MX"),
            ),
        ] {
            assert_eq!(language_of(source, known).as_deref(), language, "{source}");
        }
    }
}
