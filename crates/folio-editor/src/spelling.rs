use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use folio_format::{
    BlockChanges, Fields, Language, TextLook, TextRole, TextStyle, guess_language, is_same_language,
};
use folio_spell::SpellChecker;
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};

use crate::{
    Editor, EditorEvent, Selection, command,
    projection::{Block, Projection, Treatment},
};

#[derive(Clone, PartialEq, Eq)]
pub struct SpellingOptions {
    pub check: bool,
    pub ignore: SharedString,
    pub learn: SharedString,
    pub cut: SharedString,
    pub copy: SharedString,
    pub paste: SharedString,
}

struct Dictionary {
    checker: Option<SpellChecker>,
    /// The languages of the person.
    known: Rc<[String]>,
    revision: usize,
}

impl Global for Dictionary {}

#[derive(PartialEq, Eq)]
pub(crate) struct SuggestionKey {
    pub word: String,
    language: Option<String>,
    revision: usize,
}

impl SuggestionKey {
    pub fn query(&self, checker: &SpellChecker) -> Vec<String> {
        suggestions(checker, &self.word, self.language.as_deref())
    }
}

fn suggestions(checker: &SpellChecker, word: &str, language: Option<&str>) -> Vec<String> {
    let mut suggestions = checker.suggestions(word, language);
    suggestions.truncate(5);
    suggestions
}

fn open_dictionary(cx: &mut App) -> &Dictionary {
    if !cx.has_global::<Dictionary>() {
        let checker = SpellChecker::new().ok();
        let known = checker.as_ref().map(SpellChecker::chosen_languages);
        cx.set_global(Dictionary {
            checker,
            known: known.unwrap_or_default().into(),
            revision: 0,
        });
    }
    cx.global()
}

/// The languages of the person, with a dictionary each, the first one first.
pub fn known_languages(cx: &mut App) -> Rc<[String]> {
    open_dictionary(cx).known.clone()
}

/// Every language that this computer can check.
pub fn checked_languages(cx: &mut App) -> Vec<String> {
    let checker = open_dictionary(cx).checker.as_ref();
    checker.map(SpellChecker::languages).unwrap_or_default()
}

/// Changes whenever a word is learned or ignored, so that all is checked again.
pub fn spelling_revision(cx: &App) -> usize {
    let dictionary = cx.try_global::<Dictionary>();
    dictionary.map_or(0, |dictionary| dictionary.revision)
}

/// The words of a short text without an editor that are spelled wrong, and the language that it
/// was read in. `says` is the language that the text says, and `folio` that of the folio. Names
/// of files and sites and what looks like a code are no words.
pub fn misspelled(
    text: &str,
    says: Option<Language>,
    folio: Option<&str>,
    cx: &mut App,
) -> (Vec<String>, Option<Rc<str>>) {
    if says == Some(Language::NONE) {
        return Default::default();
    }
    let dictionary = open_dictionary(cx);
    let Some(checker) = &dictionary.checker else {
        return Default::default();
    };
    let checked = match says.as_ref().and_then(Language::tag) {
        Some(tag) => Checked {
            words: Checker::check(checker, text, Some(tag)),
            language: Some(tag.into()),
        },
        None => check_unsaid(text, folio, &dictionary.known, checker),
    };
    let words = checked.words.iter().filter(|range| !is_code(text, range));
    (
        words.map(|range| text[range.clone()].to_owned()).collect(),
        checked.language,
    )
}

/// Whether a word stands in a name of a file, a site or an address, or is written as a code.
fn is_code(text: &str, word: &Range<usize>) -> bool {
    let start = text[..word.start].rfind(char::is_whitespace);
    let end = text[word.end..].find(char::is_whitespace);
    let around = &text[start.map_or(0, |at| at + 1)..end.map_or(text.len(), |at| word.end + at)];
    let around = around.trim_matches(|c: char| c.is_ascii_punctuation());
    !text[word.clone()].contains(char::is_lowercase)
        || around.contains(|c: char| c.is_ascii_digit() || ".@_/\\".contains(c))
}

/// What a word may have been meant to be.
pub fn spelling_suggestions(word: &str, language: Option<&str>, cx: &mut App) -> Vec<String> {
    let checker = open_dictionary(cx).checker.as_ref();
    checker.map_or_else(Vec::new, |checker| suggestions(checker, word, language))
}

/// The word is right from now on: always, or until the program ends.
pub fn accept_word(word: &str, language: Option<&str>, learn: bool, cx: &mut App) {
    open_dictionary(cx);
    let dictionary = cx.global_mut::<Dictionary>();
    if let Some(checker) = &dictionary.checker {
        match learn {
            true => checker.learn(word, language),
            false => checker.ignore(word),
        }
        dictionary.revision += 1;
        cx.refresh_windows();
    }
}

trait Checker {
    fn check(&self, text: &str, language: Option<&str>) -> Vec<Range<usize>>;
}

impl Checker for SpellChecker {
    fn check(&self, text: &str, language: Option<&str>) -> Vec<Range<usize>> {
        self.check(text, language)
            .into_iter()
            .map(|word| word.range)
            .collect()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Word {
    text: String,
    /// The one that it was checked in.
    language: Option<Rc<str>>,
    pieces: Vec<Range<usize>>,
}

impl Word {
    pub fn pieces(&self) -> &[Range<usize>] {
        &self.pieces
    }

    fn offset(&mut self, base: usize) {
        for piece in &mut self.pieces {
            piece.start += base;
            piece.end += base;
        }
    }

    fn contains(&self, at: usize) -> bool {
        self.pieces.iter().any(|piece| piece.contains(&at))
    }
}

/// Keep natural word boundaries across formatting. Separate omitted opaque
/// tokens from adjacent prose, and retain only source-backed spelling spans.
/// Of its look, each part keeps the language.
fn prose(block: &Block) -> Block {
    let mut prose = Block::new(block.source.clone(), block.kind);
    for segment in &block.segments {
        if segment.atomic || segment.style.code || segment.style.role == TextRole::Autolink {
            prose.push(
                " ",
                segment.source.start..segment.source.start,
                TextStyle::default(),
                Treatment::Text,
                true,
            );
        } else {
            prose.push(
                &block.text[segment.display.clone()],
                segment.source.clone(),
                TextStyle {
                    look: TextLook {
                        language: segment.style.look.language,
                        ..TextLook::default()
                    },
                    ..TextStyle::default()
                },
                Treatment::Text,
                false,
            );
        }
    }
    // Bare URLs are ordinary text in the parser. Keep offsets stable when
    // masking them, including when a URL contains non-ASCII characters.
    let mut from = 0;
    let urls: Vec<_> = prose
        .text
        .split_whitespace()
        .filter_map(|word| {
            let start = from + prose.text[from..].find(word).unwrap();
            from = start + word.len();
            let token = word.trim_start_matches(['(', '[', '"', '\'']);
            let starts = |prefix: &str| {
                token
                    .get(..prefix.len())
                    .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
            };
            (token.contains("://") || starts("www.") || starts("mailto:")).then_some(start..from)
        })
        .collect();
    for url in urls {
        let len = url.len();
        prose.text.replace_range(url, &" ".repeat(len));
    }
    prose
}

/// The text that one block has in each language that it says, as long as the block. `none` is
/// left out, since nobody checks it.
fn by_language(prose: &Block) -> Vec<(Option<Language>, String)> {
    let mut texts: Vec<(Option<Language>, String)> = Vec::new();
    for segment in prose.segments.iter().filter(|segment| !segment.atomic) {
        let language = segment.style.look.language;
        let is_there = texts.iter().any(|(own, _)| *own == language);
        if !is_there && language != Some(Language::NONE) {
            texts.push((language, String::new()));
        }
    }
    if texts.len() == 1
        && prose
            .segments
            .iter()
            .all(|part| part.atomic || part.style.look.language == texts[0].0)
    {
        texts[0].1.clone_from(&prose.text);
        return texts;
    }
    for (language, text) in &mut texts {
        for segment in &prose.segments {
            let part = &prose.text[segment.display.clone()];
            match segment.style.look.language == *language {
                true => text.push_str(part),
                false => text.extend(std::iter::repeat_n(' ', part.len())),
            }
        }
    }
    texts
}

/// What was found in a text, and the language that it was read in.
struct Checked {
    words: Vec<Range<usize>>,
    language: Option<Rc<str>>,
}

/// Checks a text that says no language. It is in that of the folio, unless its words tell
/// another one that the person knows, or are all right in one.
fn check_unsaid(
    text: &str,
    folio: Option<&str>,
    known: &[String],
    checker: &impl Checker,
) -> Checked {
    let others = known.iter().map(String::as_str);
    let others = others.filter(|tag| folio.is_none_or(|folio| !is_same_language(tag, folio)));
    let others: Vec<_> = others.collect();
    let all: Vec<_> = folio.into_iter().chain(others.iter().copied()).collect();
    let told = guess_language(text, &all);
    let language = told.or(folio);
    let words = checker.check(text, language);
    let is_right = |tag: &&str| checker.check(text, Some(tag)).is_empty();
    match others
        .into_iter()
        .find(|tag| told.is_none() && folio.is_some() && !words.is_empty() && is_right(tag))
    {
        Some(other) => Checked {
            words: Vec::new(),
            language: Some(other.into()),
        },
        None => Checked {
            words,
            language: language.map(Rc::from),
        },
    }
}

/// By the text and the language that it says.
type CheckedText = HashMap<(Option<Language>, Rc<str>), Rc<Checked>>;

#[derive(Default)]
struct RootCheck {
    remaining: VecDeque<Block>,
    inputs: CheckedText,
    words: BTreeMap<usize, Word>,
}

impl RootCheck {
    fn first_visible(&self, visible: &Range<usize>) -> Option<usize> {
        let index = self
            .remaining
            .partition_point(|block| block.source.end <= visible.start);
        self.remaining
            .get(index)
            .filter(|block| block.source.start < visible.end)
            .map(|_| index)
    }
}

#[derive(Default)]
pub(crate) struct Spelling {
    pub options: Option<SpellingOptions>,
    known: Rc<[String]>,
    language_available: Option<bool>,
    revision: usize,
    roots: Vec<Option<RootCheck>>,
    // Reparsed neighbors and repeated blocks can reuse checker results. Keep
    // this small and separate from the source ranges retained for each root.
    recent: CheckedText,
    reparsed: CheckedText,
    pending: usize,
    next: usize,
    pub visible: Rc<[Word]>,
    viewport: Range<usize>,
    visible_roots: Range<usize>,
    scheduled: bool,
}

impl Spelling {
    pub fn suggestions_at<'a>(
        &self,
        offset: usize,
        cx: &'a App,
    ) -> Option<(SuggestionKey, &'a SpellChecker)> {
        let word = self.visible.iter().find(|word| word.contains(offset))?;
        let dictionary = cx.try_global::<Dictionary>()?;
        Some((
            SuggestionKey {
                word: word.text.clone(),
                language: word.language.as_deref().map(str::to_owned),
                revision: dictionary.revision,
            },
            dictionary.checker.as_ref()?,
        ))
    }

    pub fn language_changed(&mut self) {
        self.language_available = None;
        self.reset(self.revision, self.roots.len());
    }

    pub fn edit(&mut self, changes: BlockChanges) {
        if !self.roots.is_empty() {
            self.next = self.next.min(changes.new.start);
            self.pending += changes.new.len();
            for old in self
                .roots
                .splice(changes.old, (0..changes.new.len()).map(|_| None))
            {
                if old.as_ref().is_none_or(|old| !old.remaining.is_empty()) {
                    self.pending -= 1;
                }
                if let Some(old) = old {
                    self.reparsed.extend(old.inputs);
                }
            }
        }
        if self.pending == 0 {
            self.reparsed.clear();
        }
        self.visible = Rc::default();
    }

    fn reset(&mut self, revision: usize, count: usize) {
        self.revision = revision;
        self.roots.clear();
        self.roots.resize_with(count, || None);
        self.recent.clear();
        self.reparsed.clear();
        self.visible = Rc::default();
        self.next = 0;
        self.pending = count;
    }

    // Check at most one display block, even when a parser root contains
    // an entire nested clause tree or table.
    fn check_block(
        &mut self,
        projection: &Projection,
        root: usize,
        first_visible: bool,
        checker: &impl Checker,
    ) -> bool {
        let checked = self.roots[root].get_or_insert_with(|| RootCheck {
            remaining: projection.spelling_blocks(root).into(),
            ..Default::default()
        });
        let index = first_visible
            .then(|| checked.first_visible(&self.viewport))
            .flatten()
            .unwrap_or(0);
        let mut redraw = false;
        if let Some(block) = checked.remaining.remove(index) {
            let prose = prose(&block);
            let folio = projection
                .package_fields
                .as_deref()
                .and_then(Fields::language);
            for (said, text) in by_language(&prose) {
                if !text.chars().any(char::is_alphabetic) {
                    continue;
                }
                let key = (said, Rc::<str>::from(text));
                let found = self.reparsed.get(&key).or_else(|| self.recent.get(&key));
                let found = found.cloned().unwrap_or_else(|| {
                    let text = &key.1;
                    Rc::new(match said.as_ref().and_then(Language::tag) {
                        Some(tag) => Checked {
                            words: checker.check(text, Some(tag)),
                            language: Some(tag.into()),
                        },
                        None => check_unsaid(text, folio, &self.known, checker),
                    })
                });
                if self.recent.len() >= 256 && !self.recent.contains_key(&key) {
                    self.recent.clear();
                }
                self.recent.insert(key.clone(), found.clone());
                checked.inputs.insert(key, found.clone());
                let base = projection.syntax.block(root).unwrap().span().start;
                for range in &found.words {
                    let Some(text) = prose.text.get(range.clone()) else {
                        continue;
                    };
                    let pieces = prose
                        .segments_at(range.clone())
                        .iter()
                        .filter(|segment| !segment.atomic)
                        .map(|segment| {
                            segment.source_at(range.start.max(segment.display.start)) - base
                                ..segment.source_at(range.end.min(segment.display.end)) - base
                        })
                        .collect::<Vec<_>>();
                    if let Some(first) = pieces.first() {
                        redraw |= base + first.start < self.viewport.end
                            && base + pieces.last().unwrap().end > self.viewport.start;
                        checked.words.insert(
                            first.start,
                            Word {
                                text: text.to_owned(),
                                language: found.language.clone(),
                                pieces,
                            },
                        );
                    }
                }
            }
        }
        if checked.remaining.is_empty() {
            self.pending -= 1;
            if self.pending == 0 {
                self.reparsed.clear();
            }
        }
        redraw
    }

    fn unchecked(&self, root: usize) -> bool {
        self.roots[root]
            .as_ref()
            .is_none_or(|root| !root.remaining.is_empty())
    }
}

impl Editor {
    pub(crate) fn spelling_language(&self) -> Option<&str> {
        self.package_fields.as_deref().and_then(Fields::language)
    }

    pub fn unavailable_spelling_language(&self) -> Option<&str> {
        if self
            .spelling
            .options
            .as_ref()
            .is_some_and(|options| options.check)
            && self.spelling.language_available == Some(false)
        {
            self.spelling_language()
        } else {
            None
        }
    }

    pub fn set_spelling(&mut self, options: SpellingOptions, cx: &mut Context<Self>) {
        if self.spelling.options.as_ref() == Some(&options) {
            return;
        }
        if options.check {
            self.ensure_projection();
        }
        self.spelling.options = Some(options);
        cx.notify();
    }

    pub(crate) fn prepare_spelling(
        &mut self,
        viewport: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.spelling.visible = Rc::default();
        if !self
            .spelling
            .options
            .as_ref()
            .is_some_and(|options| options.check)
        {
            return;
        }
        let revision = spelling_revision(cx);
        let projection = self.projection.as_ref().unwrap().borrow();
        let count = projection.syntax.blocks().len();
        let spelling = &mut self.spelling;
        if spelling.revision != revision || spelling.roots.len() != count {
            spelling.reset(revision, count);
        }
        let roots =
            projection.root_at(viewport.start)..(projection.root_at(viewport.end) + 1).min(count);
        let mut visible = Vec::new();
        for root in roots.clone() {
            if let Some(checked) = &spelling.roots[root] {
                let base = projection.syntax.block(root).unwrap().span().start;
                let start = viewport.start.saturating_sub(base);
                let end = viewport.end.saturating_sub(base);
                let previous = checked
                    .words
                    .range(..start)
                    .next_back()
                    .and_then(|(_, word)| {
                        (base + word.pieces.last().unwrap().end > viewport.start).then_some(word)
                    });
                for word in previous
                    .into_iter()
                    .chain(checked.words.range(start..end).map(|(_, word)| word))
                {
                    let mut word = word.clone();
                    word.offset(base);
                    visible.push(word);
                }
            }
        }
        spelling.visible = visible.into();
        spelling.viewport = viewport;
        spelling.visible_roots = roots;
        drop(projection);
        self.schedule_spelling(window, cx);
    }

    fn schedule_spelling(&mut self, window: &Window, cx: &Context<Self>) {
        let spelling = &mut self.spelling;
        if spelling.scheduled
            || spelling.pending == 0
                && (spelling.language_available.is_some()
                    || self
                        .package_fields
                        .as_deref()
                        .and_then(Fields::language)
                        .is_none())
        {
            return;
        }
        spelling.scheduled = true;
        let editor = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = editor.update(cx, |editor, cx| editor.spell_frame(window, cx));
        });
    }

    fn spell_frame(&mut self, window: &Window, cx: &mut Context<Self>) {
        let language = self.package_fields.as_deref().and_then(Fields::language);
        let spelling = &mut self.spelling;
        spelling.scheduled = false;
        if !spelling
            .options
            .as_ref()
            .is_some_and(|options| options.check)
        {
            return;
        }
        open_dictionary(cx);
        let dictionary = cx.global::<Dictionary>();
        if dictionary.revision != spelling.revision {
            // A redraw after Ignore or Learn will restart with the new dictionary.
            return;
        }
        spelling.known = dictionary.known.clone();
        let is_new = spelling.language_available.is_none();
        let available = *spelling.language_available.get_or_insert_with(|| {
            dictionary
                .checker
                .as_ref()
                .is_some_and(|checker| language.is_none_or(|tag| checker.supports_language(tag)))
        });
        if is_new && !available && language.is_some() {
            cx.emit(EditorEvent::SpellingAvailabilityChanged);
        }
        let Some(checker) = cx.global::<Dictionary>().checker.as_ref() else {
            return;
        };
        let projection = self.projection.as_ref().unwrap().borrow();
        let deadline = Instant::now() + Duration::from_millis(2);
        let mut redraw = false;
        for _ in 0..64 {
            let visible = spelling.visible_roots.clone().find(|&root| {
                spelling.roots.get(root).is_some_and(|root| {
                    root.as_ref()
                        .is_none_or(|root| root.first_visible(&spelling.viewport).is_some())
                })
            });
            if let Some(root) = visible {
                redraw |= spelling.check_block(&projection, root, true, checker);
            } else if spelling.next < spelling.roots.len() && spelling.pending > 0 {
                let root = spelling.next;
                if spelling.unchecked(root) {
                    redraw |= spelling.check_block(&projection, root, false, checker);
                }
                if !spelling.unchecked(root) {
                    spelling.next += 1;
                }
            } else {
                break;
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        drop(projection);
        if redraw {
            cx.notify();
        }
        self.schedule_spelling(window, cx);
    }
}

pub(crate) fn context_menu(
    editor: WeakEntity<Editor>,
    mut menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(editor) = editor.upgrade() else {
        return menu;
    };
    // A long menu may be as tall as the window before it scrolls.
    menu = menu.max_h(window.viewport_size().height - px(32.));
    let position = window.mouse_position();
    let (word, options, focus, selected, picture, generation, items) =
        editor.update(cx, |editor, cx| {
            let source = editor
                .viewport
                .as_ref()
                .and_then(|viewport| viewport.source_character_at(position));
            let word = source.and_then(|source| {
                editor
                    .spelling
                    .visible
                    .iter()
                    .find(|word| word.contains(source))
                    .cloned()
            });
            let selection = editor.selections()[0];
            let selected = !selection.range().is_empty()
                && source.is_some_and(|source| selection.range().contains(&source));
            let picture = editor
                .viewport
                .clone()
                .is_some_and(|viewport| editor.pick_figure(&viewport, position, window, cx));
            if !selected
                && !picture
                && let Some(viewport) = &editor.viewport
            {
                let selection = word.as_ref().map_or_else(
                    || Selection::caret(viewport.hit(position).offset),
                    |word| Selection {
                        anchor: word.pieces[0].start,
                        head: word.pieces.last().unwrap().end,
                    },
                );
                editor.set_selections(vec![selection], window, cx);
            }
            (
                word,
                editor.spelling.options.clone(),
                editor.focus.clone(),
                selected,
                picture,
                editor.snapshot().generation(),
                editor.menu_items.clone(),
            )
        });
    let Some(options) = options else { return menu };
    if let Some(word) = &word
        && options.check
        && let Some(checker) = cx
            .try_global::<Dictionary>()
            .and_then(|dictionary| dictionary.checker.as_ref())
    {
        for suggestion in suggestions(checker, &word.text, word.language.as_deref()) {
            let word = word.clone();
            let editor = editor.downgrade();
            menu = menu.item(PopupMenuItem::new(suggestion.clone()).on_click(
                move |_, window, cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        if editor.snapshot().generation() == generation {
                            editor.replace_spelling(&word.pieces, &suggestion, window, cx);
                        }
                    });
                },
            ));
        }
        for (label, learn) in [(options.ignore, false), (options.learn, true)] {
            let (word, language) = (word.text.clone(), word.language.clone());
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                accept_word(&word, language.as_deref(), learn, cx);
            }));
        }
        menu = menu.separator();
    }
    for (label, action, enabled) in [
        (
            options.cut,
            Box::new(command::Cut) as Box<dyn Action>,
            selected || picture || word.is_some(),
        ),
        (
            options.copy,
            Box::new(command::Copy) as Box<dyn Action>,
            selected || picture || word.is_some(),
        ),
        (
            options.paste,
            Box::new(command::Paste) as Box<dyn Action>,
            true,
        ),
    ] {
        let focus = focus.clone();
        menu = menu.item(PopupMenuItem::new(label).disabled(!enabled).on_click(
            move |_, window, cx| {
                focus.dispatch_action(action.as_ref(), window, cx);
            },
        ));
    }
    if let Some(items) = items {
        let table = editor.read(cx).table_context();
        let selected = selected || word.is_some();
        menu = items(menu.action_context(focus), selected, table, window, cx);
    }
    menu
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Fake {
        inputs: RefCell<Vec<String>>,
    }

    impl Checker for Fake {
        fn check(&self, text: &str, _: Option<&str>) -> Vec<Range<usize>> {
            self.inputs.borrow_mut().push(text.to_owned());
            ["agrémentt", "paymnt", "Refrence", "Remeddy", "Tabble"]
                .into_iter()
                .flat_map(|word| {
                    text.match_indices(word)
                        .map(|(start, _)| start..start + word.len())
                })
                .collect()
        }
    }

    #[::core::prelude::v1::test]
    fn document_language_reaches_the_checker_and_invalidates_cached_results() {
        struct ByLanguage(RefCell<Vec<Option<String>>>);

        impl Checker for ByLanguage {
            fn check(&self, text: &str, language: Option<&str>) -> Vec<Range<usize>> {
                self.0.borrow_mut().push(language.map(str::to_owned));
                language.map_or_else(Vec::new, |_| std::iter::once(0..text.len()).collect())
            }
        }

        let checker = ByLanguage(RefCell::default());
        let mut english = Projection::new("word\n");
        english.package_fields = Some(std::sync::Arc::new(
            Fields::from_json(br#"{"language":"en-US"}"#).unwrap(),
        ));
        let mut spanish = Projection::new("word\n");
        spanish.package_fields = Some(std::sync::Arc::new(
            Fields::from_json(br#"{"language":"es"}"#).unwrap(),
        ));
        let mut left = Spelling::default();
        let mut right = Spelling::default();
        left.reset(0, 1);
        right.reset(0, 1);
        left.check_block(&english, 0, false, &checker);
        right.check_block(&spanish, 0, false, &checker);
        assert_eq!(left.roots[0].as_ref().unwrap().words.len(), 1);

        english.package_fields = None;
        left.language_changed();
        left.check_block(&english, 0, false, &checker);
        assert!(left.roots[0].as_ref().unwrap().words.is_empty());
        assert_eq!(right.roots[0].as_ref().unwrap().words.len(), 1);
        assert_eq!(
            *checker.0.borrow(),
            [Some("en-US".into()), Some("es".into()), None]
        );
    }

    #[::core::prelude::v1::test]
    fn each_text_is_checked_in_its_language() {
        /// It knows the words of two languages, and says which one it was asked for.
        #[derive(Default)]
        struct Two(RefCell<Vec<(String, String)>>);

        impl Checker for Two {
            fn check(&self, text: &str, language: Option<&str>) -> Vec<Range<usize>> {
                let language = language.unwrap_or("system");
                let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
                self.0.borrow_mut().push((language.to_owned(), words));
                let wrong: &[&str] = match language {
                    "es-MX" => &["Price", "The"],
                    _ => &["Precio", "precio"],
                };
                let found = wrong.iter().flat_map(|word| text.match_indices(word));
                found.map(|(at, word)| at..at + word.len()).collect()
            }
        }

        let source = "The price is payable in cash at the closing of the sale.\n\
                      El precio se pagará en efectivo al cierre de la compraventa.\n\
                      Precio de compra\n\
                      In [fuerza mayor]{language=es-MX} and [Precio]{language=none} only\n\
                      Precio wrong {language=en-US}\n";
        let mut projection = Projection::new(source);
        projection.package_fields = Some(std::sync::Arc::new(
            Fields::from_json(br#"{"language":"en-US"}"#).unwrap(),
        ));
        let checker = Two::default();
        let mut spelling = Spelling {
            known: vec!["en-US".to_owned(), "es-MX".to_owned()].into(),
            ..Spelling::default()
        };
        spelling.reset(0, projection.syntax.blocks().len());
        let mut wrong = Vec::new();
        for root in 0..spelling.roots.len() {
            while spelling.unchecked(root) {
                spelling.check_block(&projection, root, false, &checker);
            }
            let base = projection.syntax.block(root).unwrap().span().start;
            let words = spelling.roots[root].as_ref().unwrap().words.values();
            wrong.extend(words.map(|word| {
                let at = base + word.pieces[0].start;
                (at, word.text.clone(), word.language.clone())
            }));
        }
        let asked = checker.0.into_inner();
        let asked: Vec<_> = asked
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(
            asked,
            [
                (
                    "en-US",
                    "The price is payable in cash at the closing of the sale."
                ),
                (
                    "es-MX",
                    "El precio se pagará en efectivo al cierre de la compraventa."
                ),
                ("en-US", "Precio de compra"),
                ("es-MX", "Precio de compra"),
                ("en-US", "In and only"),
                ("es-MX", "fuerza mayor"),
                ("en-US", "Precio wrong"),
            ]
        );
        let at = source.find("Precio wrong").unwrap();
        assert_eq!(wrong, [(at, "Precio".into(), Some("en-US".into()))]);
    }

    #[::core::prelude::v1::test]
    fn checks_prose_and_maps_misspellings_to_exact_source_pieces() {
        let source = concat!(
            "1. **agrémentt** **pay**mnt {{secret_key}} {{absent_field}} ",
            "[Refrence](#internal-label) [](#internal-label) ",
            "[Remeddy](https://linktarget.test/) `codespan` ",
            "<https://autolink.test/> (https://bäreurl.test) {#internal-label}\n\n",
            "|= **Tabble** |= Words |\n",
        );
        let projection = Projection::new(source);
        assert!(
            projection
                .syntax
                .labels()
                .any(|(label, _)| label == "internal-label")
        );
        let fake = Fake::default();
        let mut spelling = Spelling::default();
        spelling.reset(0, projection.syntax.blocks().len());
        let mut hits = Vec::new();
        for (root, node) in projection.syntax.blocks().enumerate() {
            while spelling.unchecked(root) {
                spelling.check_block(&projection, root, false, &fake);
            }
            for word in spelling.roots[root].as_ref().unwrap().words.values() {
                let mut word = word.clone();
                word.offset(node.span().start);
                hits.push(word);
            }
        }
        let pieces = |words: &[&str]| {
            words
                .iter()
                .map(|word| {
                    let start = source.find(word).unwrap();
                    start..start + word.len()
                })
                .collect::<Vec<_>>()
        };
        let expected = [
            ("agrémentt", pieces(&["agrémentt"])),
            ("paymnt", pieces(&["pay", "mnt"])),
            ("Refrence", pieces(&["Refrence"])),
            ("Remeddy", pieces(&["Remeddy"])),
            ("Tabble", pieces(&["Tabble"])),
        ];
        assert_eq!(
            hits.into_iter()
                .map(|word| (word.text, word.pieces))
                .collect::<Vec<_>>(),
            expected.map(|(word, pieces)| (word.to_owned(), pieces))
        );
        let inputs = fake.inputs.into_inner().join("\n");
        assert!(inputs.contains("agrémentt paymnt"), "{inputs:?}");
        for hidden in [
            "**",
            "absent_field",
            "internal-label",
            "linktarget",
            "codespan",
            "autolink",
            "bäreurl",
        ] {
            assert!(!inputs.contains(hidden), "{hidden} in {inputs:?}");
        }
    }

    #[::core::prelude::v1::test]
    fn parser_can_reread_neighbors_without_checking_unchanged_prose() {
        let mut projection = Projection::new("One.\n\nTwo.\n\n**agrémentt**\n\nFour.\n");
        let fake = Fake::default();
        let mut spelling = Spelling::default();
        spelling.reset(0, projection.syntax.blocks().len());
        for root in 0..spelling.roots.len() {
            while spelling.unchecked(root) {
                spelling.check_block(&projection, root, false, &fake);
            }
        }
        // Force reuse to come from the affected roots, even if the recent cache
        // has been displaced by the rest of a long document.
        spelling.recent.clear();
        fake.inputs.borrow_mut().clear();
        let start = projection.syntax.source().find("Two").unwrap();
        spelling.edit(projection.edit(start..start + 3, "Second paragraph"));
        for root in 0..spelling.roots.len() {
            while spelling.unchecked(root) {
                spelling.check_block(&projection, root, false, &fake);
            }
        }
        assert_eq!(*fake.inputs.borrow(), ["Second paragraph."]);
        assert_eq!(spelling.pending, 0);
        let root = projection.root_at(projection.syntax.source().find("agrémentt").unwrap());
        let base = projection.syntax.block(root).unwrap().span().start;
        let mut word = spelling.roots[root]
            .as_ref()
            .unwrap()
            .words
            .values()
            .next()
            .unwrap()
            .clone();
        word.offset(base);
        assert_eq!(
            &projection.syntax.source()[word.pieces[0].clone()],
            "agrémentt"
        );
    }

    #[::core::prelude::v1::test]
    fn a_code_or_the_name_of_a_file_is_no_word() {
        let is = |text: &str, word: &str| {
            let start = text.find(word).unwrap();
            is_code(text, &(start..start + word.len()))
        };
        assert!(is("ABCDF", "ABCDF"));
        assert!(is("see recieved.txt now", "recieved"));
        assert!(is("x12recieved", "recieved"));
        assert!(is("mail bob@exampel.org", "exampel"));
        assert!(is("in Akten/recieved", "recieved"));
        assert!(!is("(recieved), today.", "recieved"));
        assert!(!is("It is recieved.", "recieved"));
        assert!(!is("Año recieved", "Año"));
    }
}
