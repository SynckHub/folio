//! The languages of what is written on the page, and the check of its spelling: in the texts, in
//! the words of a shape, and in a cell while somebody writes in it.
use std::sync::Arc;

use folio_editor::{Editor, SpellingOptions};
use folio_format::{
    Fields, Language,
    commands::{LookChange, look_state, set_look},
};
use gpui_kit::*;
use sheet_format::Attribute;

use super::BookView;
use crate::Look;

/// What a language is said of.
#[derive(Clone)]
pub enum LanguageOf {
    /// The selected words of a text, or the line of the caret.
    Text(Entity<Editor>),
    /// The chosen shapes.
    Shapes,
    /// The chosen cells.
    Cells,
}

impl BookView {
    /// What is chosen now, and its language: none if it has several, and none in that if it
    /// says none.
    pub fn language(&self, window: &Window, cx: &App) -> (LanguageOf, Option<Option<Language>>) {
        if let Some(editor) = self.written_text(window, cx) {
            let content = editor.read(cx);
            let text = content.snapshot().text();
            let selections = content.formatting_selections();
            let look = look_state(&folio_format::parse(&text), &selections);
            return (LanguageOf::Text(editor.clone()), look.language);
        }
        if self.things.chosen.is_some() {
            return (LanguageOf::Shapes, self.language_of_things());
        }
        let look = self.active_look();
        let language = look.get(Attribute::Language).and_then(Language::read);
        (LanguageOf::Cells, Some(language))
    }

    pub fn set_language(
        &mut self,
        of: &LanguageOf,
        language: Option<Language>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match of {
            LanguageOf::Text(editor) => editor.update(cx, |editor, cx| {
                let doc = folio_format::parse(&editor.snapshot().text());
                let selections = editor.formatting_selections();
                let change = set_look(&doc, &selections, LookChange::Language(language));
                editor.apply_format_change(change, window, cx);
                editor.focus_handle(cx).focus(window, cx);
            }),
            LanguageOf::Shapes => self.set_language_of_things(language, cx),
            LanguageOf::Cells => {
                let value = language.as_ref().map(Language::as_str);
                let value = value.unwrap_or(Attribute::Language.default());
                self.set_look(Attribute::Language, value, cx);
            }
        }
    }

    /// The editors check the spelling as the settings say, in the language of the folio.
    pub(super) fn sync_spelling(&self, cx: &mut Context<Self>) {
        let Some(options) = cx.global::<Look>().spelling.clone() else {
            return;
        };
        let language = self.book.documents().fields.language();
        let texts = self
            .pane
            .texts
            .values()
            .filter(|text| text.problem.is_none());
        let writing = self.things.writing.iter().map(|writing| &writing.editor);
        for editor in texts.map(|text| &text.editor).chain(writing) {
            check(editor, language, options.clone(), cx);
        }
        let Some(typing) = &self.typing else { return };
        let (id, row, column) = typing.at;
        let look = self.book.look(id, row, column);
        let own = look.get(Attribute::Language).and_then(Language::read);
        let is_checked = own != Some(Language::NONE) && !typing.is_formula(cx);
        let language = own.as_ref().and_then(Language::tag).or(language);
        let options = SpellingOptions {
            check: options.check && is_checked,
            ..options
        };
        check(&typing.editor, language, options, cx);
    }
}

fn check(editor: &Entity<Editor>, language: Option<&str>, options: SpellingOptions, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let known = editor.package_fields().and_then(|fields| fields.language());
        if known != language {
            // The texts of a sheet show no other field.
            let mut fields = Fields::default();
            let _ = fields.set("language", language.unwrap_or_default());
            editor.set_package_fields(Some(Arc::new(fields)), cx);
        }
        editor.set_spelling(options, cx);
    });
}
