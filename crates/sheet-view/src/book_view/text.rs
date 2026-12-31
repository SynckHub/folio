//! The texts of a sheet, and what cannot be read of it. Each is an editor of Folio, as tall as
//! what is written in it.
use std::time::{Duration, Instant};

use folio_editor::{Editor, EditorAppearance, EditorEvent, FormattedOptions, PageStyle, Selection};
use folio_format::commands::{self, BlockStyle, InlineStyle};
use gpui_kit::{prelude::*, *};
use sheet_core::{Anchor, Block, Id, Section};
use sheet_format::{CommentAnchor, WrittenText};
use shell::{metrics, palette::Palette};

use super::{BookView, is_in};
use crate::{commands::Command, l10n::tr};

const SIZE: f32 = 14.;
const LINE: f32 = 1.5;
/// Typing after a pause this long is another step to undo.
pub(super) const PAUSE: Duration = Duration::from_millis(1500);

/// Under a text.
const PAD: Pixels = px(4.);

/// What stands on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Key {
    Section(Id),
    /// What cannot be read has only its place: the sheet, the section before it, and how many
    /// others are between them.
    Broken(u32, Option<Id>, usize),
}

pub(super) struct TextBlock {
    pub editor: Entity<Editor>,
    /// The text that the book has, as far as the editor knows.
    written: String,
    /// Why this cannot be read.
    pub problem: Option<SharedString>,
    height: Option<(Pixels, f32, u64, Pixels)>,
    /// Somebody corrected what cannot be read. It is read again when they leave it.
    is_corrected: bool,
    _edited: Subscription,
}

fn bare(cx: &App) -> EditorAppearance {
    EditorAppearance {
        gutter_font: font(super::FAMILY),
        gutter_size: metrics::text_small(cx),
        line_numbers: false,
        page: Some(PageStyle {
            margin: Pixels::ZERO,
            desk: Pixels::ZERO,
            text_inset: Pixels::ZERO,
            radius: Pixels::ZERO,
            background: transparent_black(),
            trailing: false,
        }),
        boxed: None,
    }
}

/// An editor without anything around its text.
pub(super) fn bare_editor(text: &str, cx: &mut Context<Editor>) -> Editor {
    let mut editor = Editor::from_bytes(text.as_bytes(), cx).expect("text");
    editor.set_appearance(bare(cx), cx);
    editor
}

/// An editor as tall as its text.
fn whole_editor(text: &str, cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut editor = bare_editor(text, cx);
        editor.set_whole();
        editor.set_accessible_names(tr("text"), tr("text"));
        editor
    })
}

/// One that shows Folio Text as it is read.
pub(super) fn formatted_editor(text: &str, cx: &mut App) -> Entity<Editor> {
    let options = formatted(Palette::interface(cx).dark);
    let editor = whole_editor(text, cx);
    editor.update(cx, |editor, cx| editor.set_formatted(Some(options), cx));
    editor
}

/// The editor shows a text of the book. What others wrote leaves the caret and the page where
/// they are.
pub(super) fn show_text(
    editor: &Entity<Editor>,
    text: &str,
    is_theirs: bool,
    window: &mut Window,
    cx: &mut App,
) {
    editor.update(cx, |editor, cx| {
        if !is_theirs {
            let _ = editor.reload_bytes(text.as_bytes(), None, window, cx);
            return;
        }
        // The editor has one kind of line end.
        let text = text.replace("\r\n", "\n");
        let edits = folio_format::edits::difference(&editor.snapshot().text(), &text);
        if !edits.is_empty() {
            editor.receive(edits, window, cx);
        }
    });
}

impl BookView {
    pub(super) fn key(&self, block: usize) -> Key {
        let blocks = self.blocks();
        if let Block::Section(section) = &blocks[block] {
            return Key::Section(section.id);
        }
        let before = blocks[..block].iter().rev();
        let between = before.take_while(|block| !matches!(block, Block::Section(_)));
        let others = between.filter(|block| matches!(block, Block::Broken(..)));
        Key::Broken(self.sheet(), self.section_before(block), others.count())
    }

    pub(super) fn block_of(&self, key: Key) -> Option<usize> {
        match key {
            Key::Section(id) => {
                let (tab, block) = self.book.doc().place(id)?;
                (tab == self.tab).then_some(block)
            }
            Key::Broken(sheet, ..) if sheet == self.sheet() => {
                let is_broken = |block: &usize| matches!(self.blocks()[*block], Block::Broken(..));
                let mut blocks = (0..self.blocks().len()).filter(is_broken);
                blocks.find(|block| self.key(*block) == key)
            }
            Key::Broken(..) => None,
        }
    }

    /// Whether a section is a text, of a person or of an AI.
    pub(crate) fn is_words(&self, id: Id) -> bool {
        let section = self.book.section(id);
        section.is_ok_and(|section| section.words().is_some())
    }

    /// The editors show what the book says.
    pub(crate) fn sync_texts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_blocks(window, cx);
        self.sync_words(cx);
        self.sync_spelling(cx);
        if self.fixed.is_some() {
            self.fix_texts(cx);
        }
    }

    fn sync_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (doc, sheet) = (self.book.doc(), self.sheet());
        let here: Vec<_> = (0..self.blocks().len())
            .filter_map(|block| match &self.blocks()[block] {
                Block::Section(section) => Some((self.key(block), section.words()?, None)),
                Block::Broken(text, problem) => {
                    let problem = SharedString::from(problem.message.clone());
                    Some((self.key(block), &**text, Some(problem)))
                }
                Block::Space(_) => None,
            })
            .filter(|(key, text, problem)| {
                let there = self.pane.texts.get(key);
                there.is_none_or(|there| there.written != *text || there.problem != *problem)
            })
            .map(|(key, text, problem)| (key, text.to_owned(), problem))
            .collect();
        let broken = self.blocks().iter();
        let has_broken = broken
            .clone()
            .any(|block| matches!(block, Block::Broken(..)));
        self.pane.texts.retain(|key, _| match key {
            Key::Section(id) => doc.section(*id).is_some_and(|s| s.words().is_some()),
            Key::Broken(of, ..) => *of != sheet || has_broken,
        });
        self.about_notes
            .retain(|id, _| self.pane.texts.contains_key(&Key::Section(*id)));
        for (key, text, problem) in here {
            if let Some(there) = self.pane.texts.get_mut(&key) {
                if there.written != text {
                    show_text(&there.editor, &text, self.takes, window, cx);
                    there.written = text;
                }
                there.problem = problem;
                continue;
            }
            let editor = match problem {
                Some(_) => whole_editor(&text, cx),
                None => formatted_editor(&text, cx),
            };
            let edited =
                cx.subscribe_in(&editor, window, move |view, editor, event, window, cx| {
                    let there = view.pane.texts.get(&key);
                    let is_here = there.is_some_and(|there| there.editor == *editor);
                    let is_low = view.pane.is_low == is_here;
                    view.in_pane(is_low, |view| view.text_event(key, event, window, cx));
                });
            self.pane.texts.insert(
                key,
                TextBlock {
                    editor,
                    written: text,
                    problem,
                    height: None,
                    is_corrected: false,
                    _edited: edited,
                },
            );
        }
    }

    fn text_event(
        &mut self,
        key: Key,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(there) = self.pane.texts.get_mut(&key) else {
            return;
        };
        match event {
            EditorEvent::Edited { .. } => match key {
                Key::Section(id) => self.words_edited(id, cx),
                Key::Broken(..) => {
                    there.is_corrected = true;
                    cx.notify();
                }
            },
            EditorEvent::PasteFolio(paste) => there.editor.update(cx, |editor, cx| {
                let none = Default::default();
                editor.finish_folio_paste(paste, none, &Default::default(), window, cx);
            }),
            EditorEvent::SelectionChanged => {
                cx.emit(super::BookEvent::Selected);
                cx.notify();
            }
            _ => cx.notify(),
        }
    }

    /// The texts of the sheet in front, with their editors.
    fn texts_here(&self) -> impl Iterator<Item = (Key, &TextBlock)> {
        let is_here = |key: Key| match key {
            Key::Section(id) => self.book.doc().place(id).is_some_and(|at| at.0 == self.tab),
            Key::Broken(sheet, ..) => sheet == self.sheet(),
        };
        let texts = self.pane.texts.iter().map(|(key, there)| (*key, there));
        texts.filter(move |(key, _)| is_here(*key))
    }

    /// What has the caret.
    pub(super) fn focused_key(&self, window: &Window, cx: &App) -> Option<Key> {
        let mut texts = self.texts_here();
        let found = texts.find(|(_, there)| is_in(&there.editor, window, cx));
        found.map(|(key, _)| key)
    }

    /// The section whose text has the caret.
    pub(crate) fn focused_words(&self, window: &Window, cx: &App) -> Option<Id> {
        match self.focused_key(window, cx)? {
            Key::Section(id) => Some(id),
            Key::Broken(..) => None,
        }
    }

    /// The caret goes to the end of a text.
    pub(super) fn write_in(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.folded.remove(&key);
        self.sync_texts(window, cx);
        let Some(there) = self.pane.texts.get(&key) else {
            return;
        };
        there.editor.update(cx, |editor, cx| {
            let end = editor.snapshot().len();
            editor.set_selections(vec![Selection::caret(end)], window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    /// If a text is selected, one writes in it.
    pub(crate) fn enter_words(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let selected = self.active().map(|(id, ..)| id);
        let words = selected.filter(|id| self.is_words(*id));
        if let Some(id) = words {
            self.write_in(Key::Section(id), window, cx);
        }
        words.is_some()
    }

    /// The text for other programs, when all of it is selected.
    pub(super) fn copy_words(&self, id: Id, cx: &mut App) {
        if let Some(words) = self.book.section(id).ok().and_then(Section::words) {
            cx.write_to_clipboard(ClipboardItem::new_string(words.to_owned()));
        }
    }

    /// Where the words of a text are in the file, and all that the file has.
    fn places_of(&mut self, id: Id) -> Option<(String, WrittenText)> {
        let (tab, block) = self.book.doc().place(id)?;
        let (whole, starts) = self.book.text_and_starts(tab).ok()?;
        let words = self.book.section(id).ok()?.words()?;
        let end = starts.get(block + 1).copied().unwrap_or(whole.len());
        let places = WrittenText::new(&whole[starts[block]..end], starts[block], words);
        Some((whole, places))
    }

    pub(crate) fn editors(&self) -> Vec<Entity<Editor>> {
        let texts = self.texts_here();
        texts.map(|(_, there)| there.editor.clone()).collect()
    }

    /// Whether someone commented on words of this sheet.
    fn has_word_comments(&self) -> bool {
        let tab = self.book.doc().tabs.get(self.tab);
        tab.is_some_and(|tab| {
            let mut threads = tab.threads.iter();
            threads.any(|thread| matches!(thread.anchor, Anchor::Text(_)))
        })
    }

    /// The words that have comments are marked in the editors.
    fn sync_words(&mut self, cx: &mut Context<Self>) {
        let now = (self.book.state(), self.tab, self.comments.active.clone());
        if self.pane.words_of.as_ref() == Some(&now) {
            return;
        }
        let had = self.pane.words_of.replace(now).is_some();
        let tab = self.tab;
        let has = self.has_word_comments();
        if !has && !had {
            return;
        }
        let texts = self.texts_here().filter_map(|(key, there)| match key {
            Key::Section(id) if !self.is_note(id) => Some((id, there.editor.clone())),
            _ => None,
        });
        for (id, editor) in texts.collect::<Vec<_>>() {
            let places = if has { self.places_of(id) } else { None };
            let threads = &self.book.doc().tabs[tab].threads;
            editor.update(cx, |editor, cx| {
                let bytes = editor.bytes();
                let offsets = editor.source_offsets(std::str::from_utf8(&bytes).expect("text"));
                let marks = threads.iter().filter_map(|thread| {
                    let (whole, places) = places.as_ref()?;
                    let Anchor::Text(anchor) = &thread.anchor else {
                        return None;
                    };
                    let range = anchor.resolve(whole)?;
                    let there = |at: usize| offsets.to_buffer(places.from_file(at)?);
                    let range = there(range.start)?..there(range.end)?;
                    Some(editor.comment_mark(thread.id.clone(), range, thread.resolved))
                });
                let marks: Vec<_> = marks.collect();
                editor.set_comments(marks, cx);
                editor.set_active_comment(self.comments.active.clone(), cx);
            });
        }
    }

    /// After words were written in a text, its comments are on the same words.
    fn move_words(&mut self, id: Id, cx: &App) {
        if !self.has_word_comments() {
            return;
        }
        let Some((whole, places)) = self.places_of(id) else {
            return;
        };
        let Some(there) = self.pane.texts.get(&Key::Section(id)) else {
            return;
        };
        let editor = there.editor.read(cx);
        let bytes = editor.bytes();
        let offsets = editor.source_offsets(std::str::from_utf8(&bytes).expect("text"));
        let moved: Vec<_> = editor
            .comment_ranges()
            .filter_map(|(id, range)| {
                let there = |at: usize| places.to_file(offsets.to_source(at));
                let range = there(range.start)?..there(range.end)?;
                Some((id.to_owned(), CommentAnchor::at(&whole, range)?))
            })
            .collect();
        for (id, anchor) in moved {
            self.book.move_words(&id, anchor);
        }
    }

    /// The selected words, or the one at the caret, as a comment holds them.
    pub(crate) fn words_here(
        &mut self,
        window: &Window,
        cx: &App,
    ) -> Option<(usize, CommentAnchor)> {
        let id = self.focused_words(window, cx)?;
        let (whole, places) = self.places_of(id)?;
        let editor = self.pane.texts.get(&Key::Section(id))?.editor.read(cx);
        let range = editor.comment_selection()?;
        let bytes = editor.bytes();
        let offsets = editor.source_offsets(std::str::from_utf8(&bytes).ok()?);
        let there = |at: usize| places.to_file(offsets.to_source(at));
        let range = there(range.start)?..there(range.end)?;
        CommentAnchor::at(&whole, range).map(|at| (self.tab, at))
    }

    /// Marks the words that were found, in the texts of this sheet.
    pub(super) fn highlight_words(&mut self, cx: &mut Context<Self>) {
        self.in_each_pane(|view| view.highlight_here(cx));
    }

    fn highlight_here(&mut self, cx: &mut Context<Self>) {
        if self.is_plain() {
            let found = self.find.as_ref().map(super::find::Find::plain_hits);
            self.highlight_plain(found.unwrap_or_default(), cx);
            return;
        }
        for block in 0..self.blocks().len() {
            let words = self
                .find
                .as_ref()
                .map(|find| find.words_in(self.tab, block))
                .unwrap_or_default();
            let Some(there) = self.pane.texts.get(&self.key(block)) else {
                continue;
            };
            there.editor.update(cx, |editor, cx| {
                let ranges = in_editor(editor, &words);
                editor.set_highlights(ranges.into(), cx);
            });
        }
    }

    /// Selects words of a text, and brings them in sight.
    pub(crate) fn show_words(
        &mut self,
        block: usize,
        words: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settle(window, cx) {
            return;
        }
        self.sync_texts(window, cx);
        self.highlight_words(cx);
        if block >= self.blocks().len() {
            return;
        }
        let key = self.key(block);
        self.folded.remove(&key);
        let Some(there) = self.pane.texts.get(&key) else {
            return;
        };
        there.editor.update(cx, |editor, cx| {
            if let Some(range) = in_editor(editor, &[words]).pop() {
                let selection = Selection {
                    anchor: range.start,
                    head: range.end,
                };
                editor.jump_to(selection, window, cx);
                editor.focus_handle(cx).focus(window, cx);
            }
        });
    }

    /// The texts have a caret again, and no selected words.
    pub(super) fn drop_words(&self, window: &mut Window, cx: &mut Context<Self>) {
        for editor in self.editors() {
            editor.update(cx, |editor, cx| {
                if let [selection] = editor.selections().as_slice()
                    && !selection.range().is_empty()
                {
                    let caret = Selection::caret(selection.head);
                    editor.set_selections(vec![caret], window, cx);
                }
            });
        }
    }

    /// A change that somebody makes little by little, as with the arrow keys: all of it is one
    /// step until they pause.
    pub(super) fn edit_on(
        &mut self,
        step: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut sheet_core::Book) -> sheet_core::Result<()>,
    ) {
        let now = Instant::now();
        let is_same = self.book.steps().0 == Some(&*tr(step));
        let goes_on = is_same && self.typed_at.is_some_and(|last| now - last < PAUSE);
        let state = self.book.state();
        self.edit(step, cx, change);
        if self.book.state() != state {
            if goes_on {
                self.book.join_steps();
            }
            self.typed_at = Some(now);
        }
    }

    pub(super) fn write_text(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut sheet_core::Book) -> sheet_core::Result<()>,
    ) {
        self.edit_on("step-text", cx, change);
    }

    fn words_edited(&mut self, id: Id, cx: &mut Context<Self>) {
        let there = self
            .pane
            .texts
            .get_mut(&Key::Section(id))
            .expect("it is there");
        let text = String::from_utf8(there.editor.read(cx).bytes()).expect("text");
        if there.written == text {
            return;
        }
        there.written.clone_from(&text);
        let now = Instant::now();
        let goes_on = self.typed_at.is_some_and(|last| now - last < PAUSE);
        self.typed_at = Some(now);
        self.remember_place();
        let _ = self.book.type_words(&tr("step-text"), id, &text, goes_on);
        self.move_words(id, cx);
        self.remember_place();
        cx.emit(super::BookEvent::Changed);
        cx.notify();
    }

    /// Someone goes elsewhere: what they corrected is read again.
    pub fn leave_texts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.take_plain(cx);
        self.in_each_pane(|view| view.read_corrected(window, cx));
    }

    fn read_corrected(&mut self, window: &Window, cx: &mut Context<Self>) {
        let corrected = self
            .texts_here()
            .filter(|(_, there)| there.is_corrected && !is_in(&there.editor, window, cx));
        for key in corrected.map(|(key, _)| key).collect::<Vec<_>>() {
            let there = self.pane.texts.get_mut(&key).expect("it is there");
            there.is_corrected = false;
            let text = String::from_utf8(there.editor.read(cx).bytes()).expect("text");
            if let Some(block) = self.block_of(key) {
                let tab = self.tab;
                self.edit("step-text", cx, |book| book.write_broken(tab, block, &text));
            }
        }
    }

    /// The text that has the caret.
    pub(crate) fn focused_text(&self, window: &Window, cx: &App) -> Option<Entity<Editor>> {
        let there = self.pane.texts.get(&self.focused_key(window, cx)?)?;
        Some(there.editor.clone())
    }

    /// As a text is shown, or one that is broken.
    pub(super) fn text_style(&self, broken: bool) -> TextStyleRefinement {
        let size = px((if broken { SIZE - 1.5 } else { SIZE }) * self.zoom);
        TextStyleRefinement {
            font_family: Some(
                if broken {
                    "JetBrains Mono"
                } else {
                    super::FAMILY
                }
                .into(),
            ),
            font_size: Some(size.into()),
            line_height: Some((size * LINE).into()),
            ..TextStyleRefinement::default()
        }
    }

    pub(super) fn text_height(
        &mut self,
        key: Key,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> f64 {
        let style = self.text_style(matches!(key, Key::Broken(..)));
        let zoom = self.zoom;
        let Some(there) = self.pane.texts.get_mut(&key) else {
            return 0.;
        };
        let generation = there.editor.read(cx).snapshot().generation();
        if let Some((of, at, when, height)) = there.height
            && (of, at, when) == (width, zoom, generation)
        {
            return f64::from(height);
        }
        let editor = there.editor.clone();
        let height = window.with_text_style(Some(style), |window| {
            editor.update(cx, |editor, _| editor.height_in(width, window))
        });
        let height = height.ceil() + PAD;
        there.height = Some((width, zoom, generation, height));
        f64::from(height)
    }

    /// Why a block cannot be read.
    pub(super) fn text_problem(&self, block: usize) -> Option<SharedString> {
        self.pane.texts.get(&self.key(block))?.problem.clone()
    }

    pub(super) fn text_element(&self, key: Key, block: usize, cx: &Context<Self>) -> AnyElement {
        let Some(there) = self.pane.texts.get(&key) else {
            return div().into_any_element();
        };
        let (id, empty) = match key {
            Key::Section(id) if self.is_note(id) => (Some(id), "note-write-here"),
            Key::Section(id) => (Some(id), "write-here"),
            Key::Broken(..) => (None, "write-here"),
        };
        self.writing_box(
            ("text", block),
            &there.editor,
            there.problem.is_some(),
            empty,
            cx,
        )
        .capture_any_mouse_down(cx.listener(move |view, _, window, cx| {
            // The caret comes here once what one was writing in a cell is in it.
            if !view.settle(window, cx) {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if let Some(id) = id {
                view.leave_texts(window, cx);
                view.select(super::select::Selected::cell(id, 1, 1), cx);
                view.pane.reveal = false;
            }
        }))
        .into_any_element()
    }

    /// An editor on the page, with what stands there until one writes.
    pub(super) fn writing_box(
        &self,
        id: impl Into<ElementId>,
        editor: &Entity<Editor>,
        broken: bool,
        empty: &'static str,
        cx: &App,
    ) -> Stateful<Div> {
        let p = Palette::interface(cx);
        let content = editor.read(cx);
        let style = self.text_style(broken);
        let is_empty = content.snapshot().is_empty();
        div().id(id).size_full().flex().flex_col().child(
            div()
                .flex_1()
                .relative()
                .font_family(style.font_family.expect("it is set"))
                .text_size(style.font_size.expect("it is set"))
                .line_height(style.line_height.expect("it is set"))
                .text_color(p.document_ink)
                .when(is_empty, |text| {
                    text.child(
                        div()
                            .absolute()
                            .text_color(p.muted.opacity(0.7))
                            .child(tr(empty)),
                    )
                })
                .child(editor.clone()),
        )
    }

    /// The text on the page or on a shape that has the caret.
    pub(super) fn written_text(&self, window: &Window, cx: &App) -> Option<Entity<Editor>> {
        let words = self.things.writing.as_ref().map(|writing| &writing.editor);
        let words = words.filter(|editor| is_in(editor, window, cx)).cloned();
        words.or_else(|| self.focused_text(window, cx))
    }

    /// The commands that a text understands too.
    pub(crate) fn format_text(
        &self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.written_text(window, cx) else {
            return false;
        };
        let (doc, selections) = {
            let editor = editor.read(cx);
            let text = editor.snapshot().text();
            (folio_format::parse(&text), editor.formatting_selections())
        };
        let inline = |style| commands::toggle_inline(&doc, &selections, style);
        let block = |style| commands::set_block(&doc, &selections, style);
        let align = |to| commands::set_alignment(&doc, &selections, to);
        use folio_format::BlockAlignment::{Center, Justify, Right};
        let change = match command {
            Command::Bold => inline(InlineStyle::Bold),
            Command::Italic => inline(InlineStyle::Italic),
            Command::Underline => inline(InlineStyle::Underline),
            Command::Strike => inline(InlineStyle::Strike),
            Command::Normal => block(BlockStyle::Normal),
            Command::Heading1 => block(BlockStyle::Heading(1)),
            Command::Heading2 => block(BlockStyle::Heading(2)),
            Command::Heading3 => block(BlockStyle::Heading(3)),
            Command::BulletList => commands::toggle_list(&doc, &selections, BlockStyle::Bullet),
            Command::NumberedList => commands::toggle_list(&doc, &selections, BlockStyle::Clause),
            Command::AlignLeft => align(None),
            Command::AlignCenter => align(Some(Center)),
            Command::AlignRight => align(Some(Right)),
            Command::Justify => align(Some(Justify)),
            Command::Indent => commands::indent(&doc, &selections, false),
            Command::Outdent => commands::indent(&doc, &selections, true),
            Command::ClearFormatting => commands::clear_formatting(&doc, &selections),
            _ => return false,
        };
        editor.update(cx, |editor, cx| {
            editor.apply_format_change(change, window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        true
    }
}

/// Where parts of a text are in its editor.
fn in_editor(editor: &Editor, parts: &[std::ops::Range<usize>]) -> Vec<std::ops::Range<usize>> {
    if parts.is_empty() {
        return Vec::new();
    }
    let bytes = editor.bytes();
    let body = std::str::from_utf8(&bytes).expect("text");
    let offsets = editor.source_offsets(body);
    let there = |at: usize| offsets.to_buffer(Some(at).filter(|at| *at <= body.len())?);
    let ranges = parts.iter();
    ranges
        .filter_map(|range| Some(there(range.start)?..there(range.end)?))
        .collect()
}

pub(super) fn formatted(dark: bool) -> FormattedOptions {
    FormattedOptions {
        dark,
        show_markup: false,
        page_break: tr("page-break-label"),
        // Notes repeat nothing, so the lines stand as they are written.
        repeat: folio_editor::RepeatLabel(|head| {
            format!("::: for each {} in {}", head.name, head.from).into()
        }),
        repeat_end: ":::".into(),
        header: tr("header-label"),
        footer: tr("footer-label"),
        text_box: tr("text-box-label"),
        line: tr("line-label"),
        contents: tr("contents-label"),
        repeated_contents: tr("contents-repeated-label"),
        start_tag: tr("start-tag"),
        unchecked_tag: Some(tr("unchecked-tag")),
        figure_width_unit: tr("figure-width-unit"),
        drag_table: tr("table-drag"),
        drag_table_row: tr("table-row-drag"),
    }
}
