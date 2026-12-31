extern crate gpui_kit as gpui;

mod accessibility;
mod actions;
mod clipboard;
pub use clipboard::{
    ClipboardHtml, ClipboardPictureFallback, ClipboardRichText, FolioPaste, RichText,
};
mod comments;
mod contents;
mod document;
pub use comments::{CommentMark, SourceOffsets};
pub use people::{Reader, is_pointed_at};
mod column_resize;
mod figure_edit;
pub use figure_edit::CropFrame;
mod figures;
mod file_drop;
mod folding;
mod formatted_edit;
pub use formatted_edit::StructureChange;
mod input;
mod layout;
mod numbers;
mod people;
pub use layout::{font_family, ink, link_ink, prepare_font, unfilled_field_background};
mod occurrences;
mod projection;
mod results;
mod row_drag;
mod scrollbar;
mod sheet;
mod smart;
mod spelling;
mod table;
mod table_heads;
mod text_drag;
pub use table::{TableCommand, TableContext, TableRefusal};

pub use actions::{bind_keys, command};
pub use buffer::{Anchor, BufferSnapshot, Edit, Point as TextPoint};
pub use document::{Selection, normalized_source};
pub use folding::{FoldCommand, FoldControls};
pub use languages::{language_name, person_languages};
pub use layout::{PAGE_INSET, ReadingPlace};
pub use projection::{
    Contents, ContentsLine, FolioReferences, LabelTarget, RepeatHead, ReviewPreview, VisibleLine,
    field_display, field_label, visit_visible_lines,
};
pub use scrollbar::PageScrollbar;
pub use sheet::Sheet;
pub use spelling::{
    SpellingOptions, accept_word, checked_languages, known_languages, misspelled,
    spelling_revision, spelling_suggestions,
};
mod buffer;
mod checkbox;

use shell::palette::Palette;
use std::{
    any::Any,
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    rc::Rc,
    str::Utf8Error,
    sync::Arc,
    time::{Duration, Instant},
};

use buffer::{Bias, Buffer};
use folio_format::{Fields, Lists, compare::ChangeKind};
use gpui_kit::{
    base::ScrollBounce,
    component::{
        Theme,
        menu::{ContextMenuExt, PopupMenu},
        tooltip::Tooltip,
    },
    prelude::*,
    *,
};
use layout::{Caret, FormattedLayout, Layout, Scroll, Viewport};
use projection::Projection;
use scrollbar::{EditorScrollHandle, HeightEstimate};
use unicode_segmentation::UnicodeSegmentation;

use document::{Affinity, Document, EditKind, HistoryEffect};

pub const KEY_CONTEXT: &str = "Editor";
const BLINK_INTERVAL: Duration = Duration::from_millis(500);

#[cfg(debug_assertions)]
enum Feedback {
    Field(Range<usize>),
    HoverRow(usize),
    FoldChevron(usize),
    Occurrences,
    Drag(usize, usize),
    FigureWidth(u8),
}

/// A use of a defined term, and what its tooltip says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermHint {
    pub range: Range<usize>,
    pub tooltip: SharedString,
}

pub enum EditorEvent {
    /// Byte ranges in the LF-normalized source immediately before and after the edit.
    Edited {
        edits: Vec<Edit>,
        snapshot: Box<BufferSnapshot>,
        /// Somebody else in the room wrote it ([`Editor::receive`]).
        is_received: bool,
    },
    SelectionChanged,
    /// The pointer let go of the text that it selected.
    PointerSelected,
    MoveRows(Box<RefCell<Option<StructureChange>>>),
    Jumped {
        before: Vec<Selection<Anchor>>,
        after: Vec<Selection<Anchor>>,
    },
    OpenFields(usize),
    /// A record of a table, by its place from 0, whose copy of the lines was followed.
    FollowRecord {
        from: String,
        row: usize,
    },
    /// The number of a footnote was clicked.
    OpenFootnote(Range<usize>),
    /// A number was double-clicked. The caret is at the start of its text.
    OpenNumberStart,
    /// A picture was double-clicked, and is selected.
    OpenPicture,
    /// The offset of a defined term.
    FollowTerm(usize),
    /// The address of a link that was followed.
    OpenLink(String),
    /// An entry of the table of contents, by its place in the list.
    FollowContents(usize),
    FollowReference {
        file: String,
        label: String,
    },
    LinkedHistory {
        group: Rc<dyn Any>,
        redo: bool,
    },
    /// Undo or redo may have brought back what [`Editor::follow_edits`]
    /// replaced.
    FollowAgain,
    PasteAssets(ClipboardItem),
    PasteFolio(FolioPaste),
    FieldValuesChanged {
        /// The language, the numbering or what is printed together changed, which every
        /// document shares.
        whole_folio: bool,
    },
    SpellingAvailabilityChanged,
    TableRefused(TableRefusal),
    ReviewHistory {
        decision: Rc<dyn Any>,
        redo: bool,
        text_changed: bool,
    },
}

/// Overrides for an LF-normalized source range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceStyle {
    pub color: Option<Hsla>,
    pub background: Option<Hsla>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub monospace: bool,
    pub font: Option<folio_format::PageFont>,
}

type SourceStyles = Rc<RefCell<Vec<(Range<usize>, SourceStyle)>>>;

/// One review change in live source coordinates. Inlay text has no source
/// extent, even in proposal mode where the incoming text is also synthetic.
#[derive(Clone, Debug)]
pub struct ReviewMark {
    pub range: Range<usize>,
    pub kind: ChangeKind,
    pub deleted: Option<SharedString>,
    pub proposed: Option<SharedString>,
    pub remove_live: bool,
    pub agent_proposal: Option<usize>,
}

/// Writes what stands over the text that repeats.
#[derive(Clone, Copy)]
pub struct RepeatLabel(pub fn(&RepeatHead) -> SharedString);

/// An app has one, whose words change with those beside it.
impl PartialEq for RepeatLabel {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for RepeatLabel {}

#[derive(Clone, PartialEq, Eq)]
pub struct FormattedOptions {
    pub show_markup: bool,
    pub dark: bool,
    pub page_break: SharedString,
    /// What the lines say around the text that repeats.
    pub repeat: RepeatLabel,
    pub repeat_end: SharedString,
    /// The names of what stands apart from the text.
    pub header: SharedString,
    pub footer: SharedString,
    pub text_box: SharedString,
    pub line: SharedString,
    pub contents: SharedString,
    /// The label of a contents line after the first, which lists nothing.
    pub repeated_contents: SharedString,
    /// The word on a numbering start-value tag, such as "Start".
    pub start_tag: SharedString,
    /// Beside text whose spelling is not checked. None shows no language of any text.
    pub unchecked_tag: Option<SharedString>,
    pub figure_width_unit: SharedString,
    pub drag_table: SharedString,
    pub drag_table_row: SharedString,
}

#[derive(Clone, PartialEq)]
pub struct EditorAppearance {
    pub gutter_font: Font,
    pub gutter_size: Pixels,
    pub line_numbers: bool,
    pub page: Option<PageStyle>,
    pub boxed: Option<BoxStyle>,
}

/// How all of a text looks that stands in a box, such as one on a slide.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxStyle {
    /// Of the lines that say nothing themselves.
    pub alignment: Option<folio_format::BlockAlignment>,
    pub bold: bool,
    /// How many times as large the first line is, and its colour.
    pub lead: Option<(f32, Hsla)>,
    pub paragraph_spacing: Pixels,
}

impl Default for EditorAppearance {
    fn default() -> Self {
        Self {
            gutter_font: Font::default(),
            gutter_size: px(12.),
            line_numbers: true,
            page: None,
            boxed: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct PageStyle {
    /// Grey desk at the page's sides.
    pub margin: Pixels,
    /// Grey desk above the first line and below the last, which scrolls away.
    pub desk: Pixels,
    /// White space between the text and every side of the page.
    pub text_inset: Pixels,
    pub radius: Pixels,
    /// Transparent where the text stands on something else, without a sheet.
    pub background: Hsla,
    /// At the right of its room, next to what stands there, not in the middle.
    pub trailing: bool,
}

pub struct Editor {
    document: Document,
    /// What the text is: a document, or the paragraphs of a footnote.
    syntax: fn(&str) -> folio_format::Document,
    composition: Option<input::Composition>,
    is_receiving: bool,
    accessibility: Rc<RefCell<accessibility::Accessibility>>,
    accessible_names: [SharedString; 2],
    accessible_structure: bool,
    clipboard_folio: Option<std::path::PathBuf>,
    styles: SourceStyles,
    numbered: folio_format::NumberedLines,
    formatted: Option<FormattedOptions>,
    appearance: EditorAppearance,
    projection: Option<Rc<RefCell<Projection>>>,
    package_fields: Option<Arc<Fields>>,
    lists: Arc<Lists>,
    figures: Rc<figures::Figures>,
    highlights: Arc<[Range<usize>]>,
    comments: Vec<CommentMark>,
    active_comment: Option<String>,
    /// The others in the room of the folio.
    readers: Vec<people::ReaderMark>,
    names_go: Option<Task<()>>,
    occurrence_color: Option<Hsla>,
    smart_typing: bool,
    occurrence: Option<occurrences::Word>,
    occurrence_task: Option<Task<()>>,
    spelling: spelling::Spelling,
    review: Rc<[ReviewMark]>,
    focus: FocusHandle,
    scroll: Scroll,
    scrollbar: PageScrollbar<EditorScrollHandle>,
    /// The page's width inside a wider editor, which leaves the desk and the
    /// scrollbar outside the page. `None` fills the editor.
    page_width: Rc<std::cell::Cell<Option<Pixels>>>,
    scroll_heights: HeightEstimate,
    /// As tall as its text, in a page that scrolls. See [`Self::set_whole`].
    whole: bool,
    grid_state: layout::SharedGridState,
    reveal_caret: bool,
    /// See [`Self::set_foot`].
    foot: Pixels,
    held: Option<Held>,
    viewport: Option<Rc<Viewport>>,
    visible_bounds: Bounds<Pixels>,
    viewport_dirty: bool,
    vertical_goal: Vec<Pixels>,
    drag: Option<Drag>,
    pointer_selection: bool,
    /// A click on a number picked it. See `picked_number`.
    number_picked: bool,
    /// The same for the table of contents. See `picked_contents`.
    contents_picked: bool,
    menu_items: Option<MenuItems>,
    figure_resize: Option<figure_edit::Resize>,
    cropping: Option<figure_edit::Cropping>,
    column_resize: Option<column_resize::ColumnResize>,
    column_drag: Option<table_heads::ColumnDrag>,
    folds: folding::Folds,
    fold_controls: Option<Rc<FoldControls>>,
    row_drag: Option<row_drag::RowDrag>,
    row_settle: Option<row_drag::Slide>,
    drag_line_count_label: Option<fn(usize) -> SharedString>,
    inline_hover: Option<Range<usize>>,
    /// In source order. An edit clears them until the host finds them again.
    terms: Vec<TermHint>,
    missing_reference_label: Option<fn(&str) -> SharedString>,
    #[cfg(debug_assertions)]
    feedback: Option<Feedback>,
    blink: Option<Task<()>>,
    caret_visible: bool,
    last_activity: Instant,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Editor {
    pub fn from_bytes(bytes: &[u8], cx: &mut Context<Self>) -> Result<Self, Utf8Error> {
        let document = Document::from_bytes(bytes)?;
        let scroll = Scroll::at(&document.buffer, 0, px(0.));
        Ok(Self {
            document,
            syntax: folio_format::parse,
            composition: None,
            is_receiving: false,
            accessibility: Default::default(),
            accessible_names: Default::default(),
            accessible_structure: true,
            clipboard_folio: None,
            styles: Default::default(),
            numbered: Default::default(),
            formatted: None,
            appearance: EditorAppearance::default(),
            projection: None,
            package_fields: None,
            lists: Arc::default(),
            figures: Default::default(),
            highlights: Default::default(),
            comments: Vec::new(),
            active_comment: None,
            readers: Vec::new(),
            names_go: None,
            occurrence_color: None,
            smart_typing: false,
            occurrence: None,
            occurrence_task: None,
            spelling: Default::default(),
            review: Default::default(),
            focus: cx.focus_handle().tab_stop(true),
            scroll,
            scrollbar: PageScrollbar::new(EditorScrollHandle::default()),
            page_width: Rc::default(),
            scroll_heights: HeightEstimate::default(),
            whole: false,
            grid_state: Default::default(),
            reveal_caret: false,
            foot: Pixels::ZERO,
            held: None,
            viewport: None,
            visible_bounds: Bounds::default(),
            viewport_dirty: true,
            vertical_goal: Vec::new(),
            drag: None,
            pointer_selection: false,
            number_picked: false,
            contents_picked: false,
            menu_items: None,
            figure_resize: None,
            cropping: None,
            column_resize: None,
            column_drag: None,
            folds: Default::default(),
            fold_controls: None,
            row_drag: None,
            row_settle: None,
            drag_line_count_label: None,
            inline_hover: None,
            terms: Vec::new(),
            missing_reference_label: None,
            #[cfg(debug_assertions)]
            feedback: None,
            blink: None,
            caret_visible: true,
            last_activity: Instant::now(),
        })
    }

    /// An editor for the paragraphs of a footnote, one on each line.
    pub fn footnote(lines: &str, cx: &mut Context<Self>) -> Self {
        let mut editor = Self::from_bytes(lines.as_bytes(), cx).expect("text");
        editor.syntax = folio_format::parse_note;
        editor
    }

    /// An editor that is part of a longer page: it never scrolls by itself, and
    /// its element is as tall as its text.
    pub fn set_whole(&mut self) {
        self.whole = true;
    }

    /// How tall the text is in this width.
    pub fn height_in(&mut self, width: Pixels, window: &Window) -> Pixels {
        // Without an end every line has room.
        let bounds = Bounds::new(Point::default(), size(width, Pixels::MAX));
        let column = self.page_column(bounds);
        let layout = self.layout_in(column, window);
        let buffer = &self.document.buffer;
        let top = Scroll::at(buffer, 0, px(0.));
        layout.viewport(buffer, top, window).bottom()
    }

    /// Whether the caret moved since the last time, and has to be seen.
    pub fn take_caret_moved(&mut self) -> bool {
        std::mem::take(&mut self.reveal_caret)
    }

    /// Where the caret is, in the window.
    pub fn caret_bounds(&self) -> Option<Bounds<Pixels>> {
        self.viewport.as_ref()?.caret_bounds(self.input_caret())
    }

    /// Where the number of a footnote is, or the caret where one is to come.
    pub fn footnote_anchor(&self, place: Range<usize>) -> Option<Bounds<Pixels>> {
        let viewport = self.viewport.as_ref()?;
        if place.is_empty() {
            return viewport.caret_bounds(Caret {
                offset: place.start,
                affinity: Affinity::After,
            });
        }
        (0..viewport.rows.len())
            .flat_map(|row| viewport.highlights(row, place.clone(), false))
            .next()
    }

    /// The number of the footnote at a place, or the one it would have there.
    pub fn footnote_number(&self, place: Range<usize>) -> Option<usize> {
        Some(self.projection.as_ref()?.borrow().footnote_number(place))
    }

    /// What the text of a footnote refers to.
    pub fn footnote_references(&self) -> Option<FolioReferences> {
        Some(self.projection.as_ref()?.borrow().footnote_references())
    }

    pub fn set_accessible_names(&mut self, plain: SharedString, rich: SharedString) {
        self.accessible_names = [plain, rich];
    }

    pub fn set_accessible_structure(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.accessible_structure != enabled {
            self.accessible_structure = enabled;
            self.retire_accessibility(cx);
        }
    }

    pub fn retire_accessibility(&mut self, cx: &mut Context<Self>) {
        self.accessibility.borrow_mut().retire();
        cx.notify();
    }

    pub fn set_formatted(&mut self, options: Option<FormattedOptions>, cx: &mut Context<Self>) {
        if self.formatted == options {
            return;
        }
        if options.is_some() {
            self.enable_folding();
        }
        let view_changed = match (&self.formatted, &options) {
            (Some(old), Some(new)) => old.show_markup != new.show_markup || old.dark != new.dark,
            _ => true,
        };
        let semantics_changed = self.formatted.as_ref().map(|options| options.show_markup)
            != options.as_ref().map(|options| options.show_markup);
        if semantics_changed {
            self.accessibility.borrow_mut().retire();
        }
        self.formatted = options;
        if let Some((start_tag, unchecked_tag)) = self
            .formatted
            .as_ref()
            .map(|options| (options.start_tag.clone(), options.unchecked_tag.clone()))
        {
            self.ensure_projection();
            let mut projection = self.projection.as_ref().unwrap().borrow_mut();
            if projection.start_tag != start_tag || projection.unchecked_tag != unchecked_tag {
                self.accessibility.borrow_mut().invalidate();
                projection.start_tag = start_tag;
                projection.unchecked_tag = unchecked_tag;
                projection.clear_made();
            }
        }
        if semantics_changed {
            let selections = self.around_footnotes(self.selections());
            if selections != self.selections() {
                self.document.set_selections(selections, Affinity::After);
                cx.emit(EditorEvent::SelectionChanged);
            }
        }
        if view_changed {
            self.cancel_figure_resize();
            self.cancel_column_resize();
            self.cancel_column_drag();
            self.cancel_text_drag();
            self.scroll_heights = HeightEstimate::default();
            self.reset_occurrences();
            self.row_drag = None;
            self.inline_hover = None;
            self.scroll.row_delta = 0;
            self.reveal_caret = false;
            self.vertical_goal.clear();
        }
        self.viewport_dirty = true;
        cx.notify();
    }

    pub fn set_appearance(&mut self, appearance: EditorAppearance, cx: &mut Context<Self>) {
        if self.appearance != appearance {
            self.appearance = appearance;
            self.viewport_dirty = true;
            cx.notify();
        }
    }

    fn ensure_projection(&mut self) {
        if self.projection.is_none() {
            let syntax = (self.syntax)(&self.snapshot().text());
            let mut projection = Projection::from_document(syntax);
            projection.package_fields.clone_from(&self.package_fields);
            projection.lists.clone_from(&self.lists);
            self.projection = Some(Rc::new(RefCell::new(projection)));
        }
    }

    /// What the sheets have for the text that repeats.
    pub fn records(&self) -> &Arc<Lists> {
        &self.lists
    }

    pub fn set_records(&mut self, lists: Arc<Lists>, cx: &mut Context<Self>) {
        if self.lists == lists {
            return;
        }
        self.lists = lists;
        self.accessibility.borrow_mut().invalidate();
        if let Some(projection) = &self.projection {
            let mut projection = projection.borrow_mut();
            projection.lists.clone_from(&self.lists);
            projection.invalidate_references();
        }
        self.viewport_dirty = true;
        // The numbers after the lines that repeat are other ones, also in the next documents.
        cx.emit(EditorEvent::FieldValuesChanged { whole_folio: true });
        cx.notify();
    }

    /// The name of the records that the lines around a place repeat for, and their table.
    pub fn repeat_around(&self, at: usize) -> Option<(String, String)> {
        let projection = self.projection.as_ref()?.borrow();
        let (name, from) = projection.repeat_around(at)?;
        Some((name.to_owned(), from.to_owned()))
    }

    pub fn package_fields(&self) -> Option<&Arc<Fields>> {
        self.package_fields.as_ref()
    }

    pub fn set_folio_references(
        &mut self,
        references: Option<FolioReferences>,
        cx: &mut Context<Self>,
    ) {
        self.ensure_projection();
        let mut projection = self.projection.as_ref().unwrap().borrow_mut();
        if projection.folio_references != references {
            self.accessibility.borrow_mut().invalidate();
            projection.folio_references = references;
            projection.invalidate_references();
            self.viewport_dirty = true;
            cx.notify();
        }
    }

    /// Show what the folio's table of contents lists.
    pub fn set_contents(&mut self, contents: Contents, cx: &mut Context<Self>) {
        self.ensure_projection();
        let mut projection = self.projection.as_ref().unwrap().borrow_mut();
        if projection.contents != contents {
            projection.contents = contents;
            self.viewport_dirty = true;
            cx.notify();
        }
    }

    /// Uses of defined terms, in source order.
    pub fn set_terms(&mut self, terms: Vec<TermHint>, cx: &mut Context<Self>) {
        if self.terms != terms {
            self.terms = terms;
            cx.notify();
        }
    }

    fn term_at(&self, offset: usize) -> Option<&TermHint> {
        let index = self.terms.partition_point(|term| term.range.end <= offset);
        self.terms
            .get(index)
            .filter(|term| term.range.contains(&offset))
    }

    /// What shows a tooltip at a position: an inline object, or a defined term.
    fn hover_at(&self, viewport: &Viewport, position: Point<Pixels>) -> Option<Range<usize>> {
        viewport.inline_tooltip_at(position).or_else(|| {
            self.formatted.as_ref()?;
            let offset = viewport.source_character_at(position)?;
            Some(self.term_at(offset)?.range.clone())
        })
    }

    pub fn clause_counter(&self) -> folio_format::ClauseCounter {
        self.projection.as_ref().map_or_else(
            || {
                folio_format::ClauseCounter::new(
                    self.package_fields
                        .as_deref()
                        .map(Fields::numbering_style)
                        .unwrap_or_default(),
                )
            },
            |projection| projection.borrow().clause_counter(),
        )
    }

    pub fn folio_numbering_issues(
        &self,
        syntax: &folio_format::Document,
    ) -> Option<Vec<folio_format::commands::NumberingIssue>> {
        let projection = self.projection.as_ref()?.borrow();
        let context = projection.folio_references.as_ref()?;
        Some(folio_format::commands::numbering_issues_with(
            syntax,
            &context.before,
            |label| {
                context
                    .labels
                    .get(label)
                    .map(|target| target.number.clone())
            },
        ))
    }

    /// Say how many footnotes the documents before this one have.
    pub fn set_footnotes_before(&mut self, count: usize, cx: &mut Context<Self>) {
        self.ensure_projection();
        let mut projection = self.projection.as_ref().unwrap().borrow_mut();
        if projection.footnotes_before != count {
            self.accessibility.borrow_mut().invalidate();
            projection.footnotes_before = count;
            projection.clear_made();
            self.viewport_dirty = true;
            cx.notify();
        }
    }

    pub fn set_missing_reference_label(&mut self, label: fn(&str) -> SharedString) {
        self.missing_reference_label = Some(label);
    }

    pub fn proposal_previews(&self) -> Rc<HashMap<usize, ReviewPreview>> {
        self.projection
            .as_ref()
            .map_or_else(Rc::default, |projection| {
                projection.borrow().cached_proposed_inlays(&self.review)
            })
    }

    pub fn review_preview(&self, range: Range<usize>) -> Option<ReviewPreview> {
        Some(self.projection.as_ref()?.borrow().review_preview(range))
    }

    pub fn detached_review_preview(&self, text: &str) -> ReviewPreview {
        let mut projection = Projection::new(text);
        projection.package_fields.clone_from(&self.package_fields);
        if let Some(current) = &self.projection {
            let current = current.borrow();
            projection.start_tag.clone_from(&current.start_tag);
            projection.unchecked_tag.clone_from(&current.unchecked_tag);
        }
        projection.review_preview(0..text.len())
    }

    #[cfg(debug_assertions)]
    pub fn feedback_contents(&self) -> Contents {
        self.projection.as_ref().unwrap().borrow().contents.clone()
    }

    #[cfg(debug_assertions)]
    pub fn feedback_formatted_line(&self, offset: usize) -> String {
        let options = self.formatted.as_ref().unwrap();
        self.projection
            .as_ref()
            .unwrap()
            .borrow()
            .at(offset, options.show_markup)
            .1
            .text
    }

    #[cfg(debug_assertions)]
    pub fn feedback_inline_tooltip(&self, range: Range<usize>) -> Option<SharedString> {
        self.inline_tooltip(range)
    }

    fn inline_tooltip(&self, range: Range<usize>) -> Option<SharedString> {
        if let Some(term) = self.term_at(range.start)
            && term.range == range
        {
            return Some(term.tooltip.clone());
        }
        self.projection
            .as_ref()?
            .borrow()
            .inline_tooltip(range, self.missing_reference_label)
    }

    pub fn set_package_fields(&mut self, fields: Option<Arc<Fields>>, cx: &mut Context<Self>) {
        self.row_drag = None;
        let language_changed =
            self.spelling_language() != fields.as_deref().and_then(Fields::language);
        if language_changed {
            self.spelling.language_changed();
        }
        self.accessibility.borrow_mut().invalidate();
        let numbering = |fields: &Option<Arc<Fields>>| {
            fields
                .as_deref()
                .map(Fields::numbering_style)
                .unwrap_or_default()
        };
        let renumbered = numbering(&self.package_fields) != numbering(&fields);
        let prints_everything =
            |fields: &Option<Arc<Fields>>| fields.as_deref().is_some_and(Fields::prints_everything);
        let prints_others = prints_everything(&self.package_fields) != prints_everything(&fields);
        self.package_fields = fields;
        if let Some(projection) = &self.projection {
            let mut projection = projection.borrow_mut();
            projection.package_fields.clone_from(&self.package_fields);
            if renumbered {
                projection.invalidate_references();
            } else {
                projection.clear_made();
            }
        }
        self.viewport_dirty = true;
        cx.emit(EditorEvent::FieldValuesChanged {
            whole_folio: language_changed || renumbered || prints_others,
        });
        cx.notify();
    }

    pub fn undo_field_edit(
        &mut self,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .package_fields
            .as_deref()
            .is_none_or(|fields| !self.document.field_history_matches(fields, redo))
        {
            return false;
        }
        self.undo_or_redo(redo, window, cx);
        true
    }

    pub fn linked_history(&self, redo: bool) -> Option<Rc<dyn Any>> {
        self.document.linked_history(redo)
    }

    pub fn link_last_edit(&mut self, group: Rc<dyn Any>) {
        self.document.link_last_edit(group);
    }

    pub fn structure_refusal(&self, change: &StructureChange) -> Option<TableRefusal> {
        if change.row.is_some() {
            return None;
        }
        self.verify_cell_edits(change.edits())
    }

    /// Record a completed field edit in the same history as text edits.
    pub fn record_field_edit(&mut self, before: Arc<Fields>) -> bool {
        let Some(after) = self
            .package_fields
            .as_ref()
            .filter(|after| **after != before)
        else {
            return false;
        };
        let effect = HistoryEffect::Fields {
            before,
            after: after.clone(),
        };
        self.document.record_effect(Vec::new(), effect);
        true
    }

    pub fn set_resources(
        &mut self,
        resources: Option<Rc<dyn folio_format::Resources>>,
        cx: &mut Context<Self>,
    ) {
        self.row_drag = None;
        let mut figures = figures::Figures::default();
        figures.resources = resources;
        self.figures = Rc::new(figures);
        self.viewport_dirty = true;
        cx.notify();
    }

    pub fn resources(&self) -> Option<Rc<dyn folio_format::Resources>> {
        self.figures.resources.clone()
    }

    /// The whole picture of a file of the package.
    pub fn picture(&self, path: &str) -> Option<Arc<RenderImage>> {
        let path = projection::unescape(path);
        self.figures.image(&path, Default::default())
    }

    /// Supply the localized label for lines omitted from a drag card.
    pub fn set_drag_line_count_label(&mut self, label: fn(usize) -> SharedString) {
        self.drag_line_count_label = Some(label);
    }

    /// Outer width required to lay out text at this measure.
    pub fn width_for_measure(&self, measure: Pixels, window: &Window) -> Pixels {
        let (_, _, text_left) = Layout::horizontal_padding(
            &self.document.buffer,
            self.formatted
                .as_ref()
                .and(self.projection.as_ref())
                .map(|projection| projection.borrow())
                .as_deref(),
            &self.appearance,
            window,
        );
        Layout::width_with_padding(
            measure,
            text_left + self.fold_gutter_extra(),
            &self.appearance,
        )
    }

    #[cfg(debug_assertions)]
    pub fn feedback_hover_field(&mut self, field: Range<usize>, cx: &mut Context<Self>) {
        self.feedback = Some(Feedback::Field(field));
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub fn feedback_occurrences(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.set_selections(vec![Selection::caret(at)], window, cx);
        self.feedback = Some(Feedback::Occurrences);
    }

    #[cfg(debug_assertions)]
    pub fn feedback_drag_row(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.feedback = Some(Feedback::Drag(from, to));
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub fn feedback_hover_row(&mut self, at: usize, cx: &mut Context<Self>) {
        self.feedback = Some(Feedback::HoverRow(at));
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub fn feedback_scroll_to_line(&mut self, start: usize, cx: &mut Context<Self>) {
        self.scroll = Scroll::at(&self.document.buffer, start, px(0.));
        self.reveal_caret = false;
        self.viewport_dirty = true;
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub fn feedback_fold_line(
        &mut self,
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_fold(start, window, cx);
    }

    #[cfg(debug_assertions)]
    pub fn feedback_fold_chevron(&mut self, start: usize, cx: &mut Context<Self>) {
        self.feedback = Some(Feedback::FoldChevron(start));
        cx.notify();
    }

    #[cfg(debug_assertions)]
    fn feedback_field(&self) -> Option<&Range<usize>> {
        if let Some(Feedback::Field(range)) = &self.feedback {
            Some(range)
        } else {
            None
        }
    }

    #[cfg(debug_assertions)]
    fn prepare_feedback(&mut self, view: &Viewport, window: &Window, cx: &mut Context<Self>) {
        match self.feedback.take() {
            Some(Feedback::Occurrences) => {
                self.occurrence = view.occurrence_word(
                    &self.document.buffer,
                    self.document.primary(),
                    self.primary_caret(),
                    window,
                );
            }
            Some(Feedback::Drag(from, to)) => {
                assert!(self.stage_feedback_drag(from, to, window, cx))
            }
            feedback => self.feedback = feedback,
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.document.bytes()
    }

    /// Capture the source and its byte encoding for a background write.
    pub fn byte_snapshot(&self) -> impl FnOnce() -> Vec<u8> + Send + use<> {
        self.document.byte_snapshot()
    }

    pub fn matches_bytes(&self, bytes: &[u8]) -> bool {
        self.document.matches_bytes(bytes)
    }

    /// Which lines have a number, and which one.
    pub fn number_lines(&mut self, lines: folio_format::NumberedLines, cx: &mut Context<Self>) {
        if self.numbered != lines {
            self.numbered = lines;
            cx.notify();
        }
    }

    /// Replace parser styles for a source span and translate the unchanged suffix.
    /// Both old and new ranges are in source order and on UTF-8 boundaries.
    pub fn update_styles(
        &mut self,
        old: Range<usize>,
        new_end: usize,
        styles: impl IntoIterator<Item = (Range<usize>, SourceStyle)>,
        cx: &mut Context<Self>,
    ) {
        let mut current = self.styles.borrow_mut();
        let start = current.partition_point(|(range, _)| range.end <= old.start);
        let end = current.partition_point(|(range, _)| range.start < old.end);
        if old.end != new_end {
            for (range, _) in &mut current[end..] {
                range.start = new_end + (range.start - old.end);
                range.end = new_end + (range.end - old.end);
            }
        }
        current.splice(start..end.max(start), styles);
        self.viewport_dirty = true;
        cx.notify();
    }

    /// Sorted, non-overlapping search matches in the current snapshot.
    pub fn set_highlights(&mut self, highlights: Arc<[Range<usize>]>, cx: &mut Context<Self>) {
        self.highlights = highlights;
        cx.notify();
    }

    pub fn set_occurrence_highlight(&mut self, color: Option<Hsla>, cx: &mut Context<Self>) {
        if self.occurrence_color != color {
            self.occurrence_color = color;
            self.reset_occurrences();
            cx.notify();
        }
    }

    fn reset_occurrences(&mut self) {
        self.occurrence = None;
        self.occurrence_task = None;
    }

    fn update_occurrences(&mut self, window: &Window, cx: &Context<Self>) {
        if self.occurrence_color.is_none() || self.occurrence_task.is_some() {
            return;
        }
        self.occurrence_task = Some(cx.spawn_in(window, async |editor, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let _ = editor.update_in(cx, |editor, window, cx| {
                // A caret alone highlights nothing; a selected word does.
                if let [selection] = editor.selections().as_slice()
                    && selection.anchor == selection.head
                {
                    editor.occurrence = None;
                    cx.notify();
                } else if editor.marked().is_none()
                    && let [selection] = editor.selections().as_slice()
                    && let Some(viewport) = &editor.viewport
                {
                    editor.occurrence = viewport.occurrence_word(
                        &editor.document.buffer,
                        *selection,
                        editor.primary_caret(),
                        window,
                    );
                    cx.notify();
                }
            });
        }));
    }

    pub fn set_review_marks(&mut self, marks: Vec<ReviewMark>, cx: &mut Context<Self>) {
        self.review = marks.into();
        self.scroll.row_delta = 0;
        self.scroll_heights = HeightEstimate::default();
        self.viewport_dirty = true;
        cx.notify();
    }

    /// Record one review decision in source history. Sorted, disjoint edits are
    /// in LF-normalized source coordinates. An empty edit still records a decision.
    pub fn apply_review_decision(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        decision: Rc<dyn Any>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.selections();
        let was_marked = self.marked().is_some();
        let edits = self
            .document
            .record_effect(edits, HistoryEffect::Review(decision));
        if edits.is_empty() && was_marked {
            window.notify_text_input_changed(&self.focus);
        }
        self.vertical_goal.clear();
        self.changed(before, edits, true, window, cx);
    }

    pub fn reload_bytes(
        &mut self,
        bytes: &[u8],
        selections: Option<Vec<Selection>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Utf8Error> {
        let old = self.selections();
        let selections = selections.unwrap_or_else(|| old.clone());
        let (edits, changed_encoding) = self.document.reload(bytes, selections)?;
        self.accessibility.borrow_mut().retire();
        if !edits.is_empty() {
            self.scroll_heights = HeightEstimate::default();
            let buffer = &self.document.buffer;
            let top = self
                .viewport
                .as_ref()
                .map_or(0, |view| view.rows[0].range().start);
            self.scroll = Scroll::at(
                buffer,
                buffer.clip_offset(top.min(buffer.len()), Bias::Left),
                px(0.),
            );
        }
        self.vertical_goal.clear();
        if changed_encoding && edits.is_empty() {
            self.emit_edit(Vec::new(), cx);
        }
        self.changed(old, edits, true, window, cx);
        Ok(())
    }

    /// The committed source for parsing, saving and background work.
    pub fn snapshot(&self) -> &BufferSnapshot {
        self.document.buffer.snapshot()
    }

    pub fn resolve_anchor(&self, anchor: Anchor) -> Option<usize> {
        self.document.buffer.resolve(anchor)
    }

    /// Resolves an anchor whose associated text is still visible.
    pub fn resolve_visible_anchor(&self, anchor: Anchor) -> Option<usize> {
        self.document.buffer.resolve_visible(anchor)
    }

    /// The first selection is primary. Input methods address that selection.
    pub fn selections(&self) -> Vec<Selection> {
        self.document.selections()
    }

    pub fn anchored_selections(&self) -> &[Selection<Anchor>] {
        self.document.anchored_selections()
    }

    pub fn restore_selections(
        &mut self,
        selections: &[Selection<Anchor>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let buffer = &self.document.buffer;
        let selections = selections
            .iter()
            .map(|selection| Selection {
                anchor: selection.anchor.to_offset(buffer),
                head: selection.head.to_offset(buffer),
            })
            .collect();
        self.set_selections(selections, window, cx);
    }

    /// Reveal an explicit navigation destination and report the departed selection.
    pub fn jump_to(&mut self, selection: Selection, window: &mut Window, cx: &mut Context<Self>) {
        let moved = self.selections() != [selection];
        let before = self.anchored_selections().to_vec();
        self.set_selections(vec![selection], window, cx);
        if moved {
            cx.emit(EditorEvent::Jumped {
                before,
                after: self.anchored_selections().to_vec(),
            });
        }
    }

    pub fn set_selections(
        &mut self,
        selections: Vec<Selection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vertical_goal.clear();
        self.select(selections, Affinity::After, true, window, cx);
    }

    /// Apply a source edit while keeping the selections and viewport anchored
    /// to the surrounding text. Returns false for an invalid UTF-8 byte range.
    pub fn replace_source_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.replace_source_ranges(&[range], text, window, cx)
    }

    /// Replace a range as part of the edit before it, so that one undo takes
    /// back both.
    pub fn continue_source_edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.replace_ranges(&[range], text, EditKind::Continued, window, cx)
    }

    /// Replace a match and collapse the selection after its replacement.
    pub fn replace_match(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let rope = self.snapshot().as_rope();
        if range.start <= range.end
            && rope.is_char_boundary(range.start)
            && rope.is_char_boundary(range.end)
            && let Some(reason) = self.verify_cell_edits(&[(range.clone(), text.to_owned())])
        {
            cx.emit(EditorEvent::TableRefused(reason));
            return false;
        }
        self.replace_ranges(&[range], text, EditKind::Command, window, cx)
    }

    /// Replace disjoint, sorted ranges in a single undo transaction.
    pub fn replace_source_ranges(
        &mut self,
        ranges: &[Range<usize>],
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.replace_ranges(ranges, text, EditKind::Source, window, cx)
    }

    /// Apply parsed field-name edits as one transaction, preserving selections
    /// and the encoding of the source those spans refer to.
    pub fn rename_field_references(
        &mut self,
        source: &str,
        edits: &[(Range<usize>, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        debug_assert!(self.matches_bytes(source.as_bytes()));
        let before = self.selections();
        let changes = self.document.rename_field_references(source, edits);
        self.vertical_goal.clear();
        self.changed(before, changes, false, window, cx);
    }

    /// Edits that follow something outside of the document, such as a sheet that
    /// a table comes from. They are no step to undo by themselves, and undo of
    /// another step asks for them again.
    pub fn follow_edits(
        &mut self,
        edits: &[(Range<usize>, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.selections();
        let edits = edits.iter();
        let edits = edits
            .map(|(range, text)| (range.clone(), text.as_str().into()))
            .collect();
        let changes = self.document.follow_edits(edits);
        self.changed(before, changes, false, window, cx);
    }

    /// What somebody else in the room wrote. It is no step to undo, does not end a composition or
    /// a run of typing, and leaves the text on the screen where it is.
    pub fn receive(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.selections();
        let composition = self.composition.take();
        let changes = self.document.receive(edits);
        self.is_receiving = true;
        self.changed(before, changes, false, window, cx);
        self.is_receiving = false;
        self.composition = composition;
    }

    /// Something of the host floats over the end of the view, this high. Where one
    /// writes stays above it.
    pub fn set_foot(&mut self, foot: Pixels) {
        self.foot = foot;
    }

    /// Nobody can write in it here. What others write still comes, and what the host does.
    pub fn set_fixed(&mut self, is_fixed: bool) {
        self.document.is_fixed = is_fixed;
    }

    pub fn is_fixed(&self) -> bool {
        self.document.is_fixed
    }

    /// Changes the fields in the same way: undo does not bring back what they
    /// were.
    pub fn follow_fields(
        &mut self,
        follow: impl Fn(&Fields) -> Option<Fields>,
        cx: &mut Context<Self>,
    ) {
        self.document.follow_fields(&follow);
        if let Some(fields) = self.package_fields.as_deref().and_then(follow) {
            self.set_package_fields(Some(Arc::new(fields)), cx);
        }
    }

    fn replace_ranges(
        &mut self,
        ranges: &[Range<usize>],
        text: &str,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let rope = self.snapshot().as_rope();
        let mut end = 0;
        for range in ranges {
            if range.start < end
                || range.start > range.end
                || !rope.is_char_boundary(range.start)
                || !rope.is_char_boundary(range.end)
            {
                return false;
            }
            end = range.end;
        }
        if !ranges.is_empty() {
            let selections = ranges
                .iter()
                .map(|range| Selection {
                    anchor: range.start,
                    head: range.end,
                })
                .collect();
            self.replace(selections, text, kind, window, cx);
        }
        true
    }

    fn emit_edit(&self, edits: Vec<Edit>, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Edited {
            edits,
            snapshot: Box::new(self.snapshot().clone()),
            is_received: self.is_receiving,
        });
    }

    fn select(
        &mut self,
        selections: Vec<Selection>,
        affinity: Affinity,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selections = if self.composition.is_some() {
            let places: Vec<_> = selections
                .into_iter()
                .map(|selection| selection.anchored(&self.document.buffer))
                .collect();
            self.finish_composition(window, cx);
            let buffer = &self.document.buffer;
            places.iter().map(|place| place.offsets(buffer)).collect()
        } else {
            selections
        };
        self.pointer_selection = false;
        self.number_picked = false;
        self.contents_picked = false;
        let selections = self.around_footnotes(selections);
        let old = self.selections();
        let was_figure = self.document.figure_selected();
        self.document.set_selections(selections, affinity);
        if was_figure && old == self.selections() {
            cx.emit(EditorEvent::SelectionChanged);
        }
        self.changed(old, Vec::new(), reveal, window, cx);
    }

    /// Rich Text shows a footnote as its number, so no selection starts or
    /// ends inside one.
    fn around_footnotes(&self, mut selections: Vec<Selection>) -> Vec<Selection> {
        let projection = match (&self.formatted, &self.projection) {
            (Some(options), Some(projection)) if !options.show_markup => projection.borrow(),
            _ => return selections,
        };
        for selection in &mut selections {
            let range = selection.range();
            let before = projection.footnote_around(range.start);
            let after = projection.footnote_around(range.end);
            let end = after.map_or(range.end, |note| note.end);
            let start = match before {
                _ if range.is_empty() => end,
                Some(note) => note.start,
                None => range.start,
            };
            *selection = if selection.head < selection.anchor {
                Selection {
                    anchor: end,
                    head: start,
                }
            } else {
                Selection {
                    anchor: start,
                    head: end,
                }
            };
        }
        selections
    }

    fn changed(
        &mut self,
        old_selections: Vec<Selection>,
        mut edits: Vec<Edit>,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Another edit leaves the composition where it was, and ends it.
        let composition = self.composition.take_if(|_| !edits.is_empty());
        if !edits.is_empty() && self.folds.starts().next().is_some() {
            self.folds.edited(&edits);
            self.folds_changed();
        }
        // A large disjoint edit (e.g. Replace All) is one changed region for
        // projections. Applying thousands of splices to flat parser data would
        // otherwise repeatedly move the same unchanged suffix.
        if edits.len() > 32 {
            let first = &edits[0];
            let last = edits.last().unwrap();
            edits = vec![Edit {
                old: first.old.start..last.old.end,
                new: first.new.start..last.new.end,
            }];
        }
        self.viewport_dirty |= !edits.is_empty() || reveal;
        if !edits.is_empty() || old_selections != self.selections() || self.marked().is_some() {
            self.cancel_text_drag();
            self.reset_occurrences();
        }
        if !edits.is_empty()
            || old_selections != self.selections()
            || !self.document.figure_selected()
        {
            self.cancel_figure_resize();
        }
        if !edits.is_empty() {
            self.cancel_column_resize();
            self.cancel_column_drag();
            self.accessibility.borrow_mut().invalidate();
            // Their places are in the old text. The host sets them again.
            self.review = Rc::default();
            self.row_drag = None;
            self.inline_hover = None;
            self.terms.clear();
            if let Some(projection) = &self.projection {
                let mut projection = projection.borrow_mut();
                let mut old_end = 0;
                let mut new_end = 0;
                for edit in &edits {
                    let start = new_end + (edit.old.start - old_end);
                    let replacement: String =
                        self.snapshot().text_for_range(edit.new.clone()).collect();
                    self.spelling
                        .edit(projection.edit(start..start + edit.old.len(), &replacement));
                    old_end = edit.old.end;
                    new_end = edit.new.end;
                }
            }
            if self.folds.enabled {
                self.folds
                    .rebuild(&self.projection.as_ref().unwrap().borrow().syntax);
            }
            self.keep_picked_number();
            self.keep_picked_contents();
            self.emit_edit(edits, cx);
            window.notify_text_input_changed(&self.focus);
        }
        if self.folds.starts().next().is_some()
            && self.folds.reveal(&self.selections(), &self.document.buffer)
        {
            self.folds_changed();
        }
        let selections = self.selections();
        if old_selections != selections {
            cx.emit(EditorEvent::SelectionChanged);
            window.notify_text_selection_changed(&self.focus);
        }
        self.reveal_caret = reveal;
        self.last_activity = Instant::now();
        self.caret_visible = true;
        cx.notify();
        if let Some(composition) = composition {
            self.commit(composition, window, cx);
        }
    }

    fn replace(
        &mut self,
        selections: Vec<Selection>,
        input: &str,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.selections();
        let edits = self.document.replace(selections, input, kind);
        self.vertical_goal.clear();
        self.changed(
            old,
            edits,
            !matches!(kind, EditKind::Source | EditKind::Continued),
            window,
            cx,
        );
    }

    fn primary_caret(&self) -> Caret {
        Caret {
            offset: self.document.primary().head,
            affinity: self.document.affinity(),
        }
    }

    fn scroll_by(&mut self, delta: Pixels, window: &Window) -> bool {
        if delta == px(0.) {
            return false;
        }
        let Some(viewport) = &self.viewport else {
            return false;
        };
        let layout = &viewport.layout;
        let buffer = &self.document.buffer;
        let scroll = layout.shift(buffer, self.scroll, delta, window);
        self.scroll_to(scroll, window)
    }

    /// Bring the text at `offset` a part of the way down the view, from 0 at
    /// its top to 1 at its bottom, where the text ends. This is how another
    /// view of the document moves this one; [`Self::reading_place`] is the
    /// other way round. The text only moves the way the other view went, ahead
    /// or back, and otherwise stays.
    pub fn scroll_to_text(
        &mut self,
        offset: usize,
        down: f32,
        ahead: bool,
        window: &Window,
    ) -> bool {
        let Some(viewport) = &self.viewport else {
            return false;
        };
        let layout = &viewport.layout;
        let buffer = &self.document.buffer;
        let offset = buffer.clip_offset(offset.min(buffer.len()), Bias::Left);
        let row = Scroll::at(buffer, offset, px(0.));
        let within = layout.place_in_row(buffer, row, offset, window);
        let height = layout.bounds.size.height;
        let delta = if down < 1. {
            within - height * down
        } else {
            height
        };
        let scroll = layout.shift(buffer, row, delta, window);
        let place = |scroll: &Scroll| {
            (
                scroll.anchor.to_offset(buffer),
                scroll.row_delta,
                scroll.inset,
            )
        };
        let (before, after) = (place(&self.scroll), place(&scroll));
        let moves = if ahead {
            after > before
        } else {
            after < before
        };
        moves && self.scroll_to(scroll, window)
    }

    /// Leaves the text at this height of the window there when its size changes next.
    pub fn hold_text_at(&mut self, y: Pixels) {
        let Some(view) = &self.viewport else {
            return;
        };
        let down = y - view.layout.bounds.top();
        // One gesture holds one text, however often the lines break anew.
        if let Some(held) = &mut self.held
            && held.scroll == self.scroll
            && held.down == down
        {
            held.waits = true;
            return;
        }
        let (text, within) = view.row_at_y(y).place_at(y);
        self.held = Some(Held {
            text: self.document.buffer.anchor_before(text),
            within,
            down,
            scroll: self.scroll,
            waits: true,
        });
    }

    /// Scroll, but not past the end of the text.
    fn scroll_to(&mut self, mut scroll: Scroll, window: &Window) -> bool {
        let Some(viewport) = &self.viewport else {
            return false;
        };
        let layout = &viewport.layout;
        let buffer = &self.document.buffer;
        let gap = layout.bounds.bottom() - layout.viewport(buffer, scroll, window).bottom();
        if gap > px(0.) {
            scroll = layout.shift(buffer, scroll, -gap, window);
        }
        let changed = self.scroll != scroll;
        self.scroll = scroll;
        self.viewport_dirty |= changed;
        self.reveal_caret = false;
        changed
    }

    /// The text to line another view of this document up with, as last drawn.
    pub fn reading_place(&self) -> Option<ReadingPlace> {
        let metrics = self.scrollbar.handle().metrics.get();
        self.viewport
            .as_ref()?
            .reading_place(self.scroll, metrics.offset, metrics.height)
    }

    /// Shared with the view that knows the reading width.
    pub fn page_width(&self) -> Rc<std::cell::Cell<Option<Pixels>>> {
        self.page_width.clone()
    }

    fn page_column(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let Some(page) = self.appearance.page else {
            return bounds;
        };
        // The desk keeps a margin on the right too, where the scrollbar runs.
        let lane = if page.trailing {
            page.margin / 2.
        } else {
            page.margin
        };
        let room = bounds.size.width - lane;
        let width = self.page_width.get().map_or(room, |width| width.min(room));
        let spare = room - width;
        let left = if page.trailing { spare } else { spare / 2. };
        Bounds::new(
            point(bounds.left() + left.round(), bounds.top()),
            size(width, bounds.size.height),
        )
    }

    /// The appearance on a page of this width. When the page has to be narrower
    /// than it should be, the space beside its text shrinks with it.
    fn appearance_at(&self, width: Pixels) -> EditorAppearance {
        let mut appearance = self.appearance.clone();
        if let (Some(page), Some(whole)) = (&mut appearance.page, self.page_width.get())
            && width < whole
        {
            page.text_inset *= width / whole;
        }
        appearance
    }

    fn layout_in(&self, bounds: Bounds<Pixels>, window: &Window) -> Layout {
        let buffer = &self.document.buffer;
        let preedit = self.preedit_view();
        let projection = preedit.as_ref().and_then(|view| {
            let committed = self.projection.as_ref()?.borrow();
            let syntax = (self.syntax)(&view.snapshot.text());
            let mut projection = committed.of_text(syntax);
            let shown = std::mem::take(&mut projection.shown).into_iter();
            let shown = shown.map(|(start, is_shown)| (view.to_view(start, false), is_shown));
            projection.shown = shown.collect();
            Some(Rc::new(RefCell::new(projection)))
        });
        let formatted = self.formatted.as_ref().map(|options| {
            let mut view = FormattedLayout::new(
                projection
                    .as_ref()
                    .or(self.projection.as_ref())
                    .unwrap()
                    .clone(),
                options.clone(),
                self.figures.clone(),
            );
            view.grid_state = self.grid_state.clone();
            view.active_table = self
                .table_start()
                .map(|at| preedit.as_ref().map_or(at, |view| view.to_view(at, false)));
            view.grid_state.borrow_mut().reset(view.active_table);
            view.figure_preview = self
                .selected_figure()
                .zip(self.figure_preview_width())
                .map(|(span, width)| (span.start, width));
            view.picture_preview = self.picture_preview();
            view.figure_whole = self.cropping.as_ref().map(|cropping| cropping.whole());
            view.column_preview = self.column_preview();
            view
        });
        Layout::new(
            bounds,
            buffer,
            self.styles.clone(),
            formatted,
            &self.appearance_at(bounds.size.width),
            self.review.clone(),
            window,
        )
        .with_folds(self.folds.visible.clone(), self.fold_controls.clone())
        .with_preedit(preedit)
    }

    fn update_viewport(&mut self, bounds: Bounds<Pixels>, window: &Window) -> Rc<Viewport> {
        let handle = self.scrollbar.handle();
        if (self.row_drag.is_some() || self.row_settle.is_some())
            && !self.viewport_dirty
            && handle.requested.get().is_none()
            && let Some(viewport) = &self.viewport
            && viewport.layout.bounds == bounds
            && viewport.layout.matches_text_style(window)
        {
            return viewport.clone();
        }
        self.row_settle = None;
        let layout = self.layout_in(bounds, window);
        let buffer = &self.document.buffer;
        if let Some(held) = self.held.as_mut().filter(|held| held.waits) {
            held.waits = false;
            let row = Scroll::at(buffer, held.text.to_offset(buffer), px(0.));
            let within = layout.row_height_at(buffer, row, window) * held.within;
            self.scroll = layout.shift(buffer, row, within - held.down, window);
            let bottom = layout.viewport(buffer, self.scroll, window).bottom();
            if bottom < bounds.bottom() {
                self.scroll = layout.shift(buffer, self.scroll, bottom - bounds.bottom(), window);
            }
            held.scroll = self.scroll;
            self.reveal_caret = false;
        }
        if let Some(request) = handle.requested.take() {
            let metrics = handle.metrics.get();
            let end = (metrics.height - metrics.bounds.size.height).max(px(0.));
            let delta = request - metrics.offset;
            self.scroll_heights.set_measure(layout.measure());
            self.scroll = if request <= layout.page_margin() {
                layout.shift(
                    buffer,
                    Scroll::at(buffer, 0, px(0.)),
                    request.max(px(0.)),
                    window,
                )
            } else if request >= end {
                Scroll::at(buffer, buffer.len(), px(0.))
            } else if delta.abs() <= bounds.size.height {
                layout.shift(buffer, self.scroll, delta, window)
            } else {
                let (row, inset) = self.scroll_heights.seek(request - layout.page_margin());
                layout.seek_scroll(buffer, row, inset, window)
            };
            let bottom = layout.viewport(buffer, self.scroll, window).bottom();
            if bottom < bounds.bottom() {
                self.scroll = layout.shift(buffer, self.scroll, bottom - bounds.bottom(), window);
            }
            self.reveal_caret = false;
        }
        if self.whole {
            self.scroll = Scroll::at(buffer, 0, px(0.));
        }
        // The page around a whole text moves to the caret.
        let reveal = !self.whole && std::mem::take(&mut self.reveal_caret);
        if reveal && self.table_context().is_some() {
            layout.reveal_grid(buffer, self.input_caret(), window);
        }
        let mut viewport = layout.viewport(buffer, self.scroll, window);
        if reveal
            && let Some(scroll) = viewport.reveal(buffer, self.input_caret(), self.foot, window)
        {
            self.scroll = scroll;
            viewport = layout.viewport(buffer, scroll, window);
        }
        handle
            .metrics
            .set(viewport.scroll_metrics(buffer, &mut self.scroll_heights));
        let viewport = Rc::new(viewport);
        self.viewport = Some(viewport.clone());
        self.viewport_dirty = false;
        viewport
    }

    /// Where the first visible part of a source range shows, in window coordinates.
    #[cfg(debug_assertions)]
    pub fn feedback_bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        self.viewport.as_ref()?.text_bounds(range)
    }

    #[cfg(debug_assertions)]
    pub fn feedback_pointer_selection(&mut self, cx: &mut Context<Self>) {
        self.pointer_selection = true;
        cx.notify();
    }

    /// Whether the pointer still selects.
    pub fn is_selecting(&self) -> bool {
        matches!(self.drag, Some(Drag::Selection { .. }))
    }

    /// Whether the pointer made the selection. Selecting with the keyboard or
    /// by command should not cover the text with controls.
    pub fn selected_by_pointer(&self) -> bool {
        self.pointer_selection && self.drag.is_none()
    }

    /// Add items below Cut, Copy and Paste in the right-click menu. They are told
    /// whether text is selected, and in which table the caret is.
    pub fn set_menu_items(
        &mut self,
        items: impl Fn(
            PopupMenu,
            bool,
            Option<TableContext>,
            &mut Window,
            &mut Context<PopupMenu>,
        ) -> PopupMenu
        + 'static,
    ) {
        self.menu_items = Some(Rc::new(items));
    }

    /// The first visible fragment of the active text selection or picked number,
    /// in window coordinates.
    pub fn selection_anchor(&self) -> Option<Bounds<Pixels>> {
        let selections = self.selections();
        let [selection] = selections.as_slice() else {
            return None;
        };
        if let Some(line) = self.picked_contents_bounds() {
            return Some(line);
        }
        let range = self.picked_number().unwrap_or_else(|| selection.range());
        if self.drag.is_some() || range.is_empty() {
            return None;
        }
        let viewport = self.viewport.as_ref()?;
        (0..viewport.rows.len())
            .flat_map(|row| viewport.highlights(row, range.clone(), true))
            .find(|bounds| self.visible_bounds.intersects(bounds))
    }

    fn input_viewport(&mut self, window: &Window) -> Option<&Viewport> {
        let bounds = self.viewport.as_ref()?.layout.bounds;
        if self.viewport_dirty {
            self.update_viewport(bounds, window);
        }
        self.viewport.as_deref()
    }

    /// Where the link at an offset goes, outside of the folio.
    pub fn address_at(&self, at: usize) -> Option<String> {
        let projection = self.projection.as_ref()?.borrow();
        let block = projection.syntax.block_at(at)?;
        block.descendants().find_map(|node| {
            let span = node.span();
            if at < span.start || span.end < at {
                return None;
            }
            let target = node.child(folio_format::Kind::Target)?;
            match node.kind() {
                folio_format::Kind::Link => Some(projection::unescape(target.text())),
                folio_format::Kind::Autolink => {
                    Some(folio_format::autolink_href(target.text()).into_owned())
                }
                _ => None,
            }
        })
    }

    /// Go where the reference, link or defined term at an offset leads, when the
    /// platform's link key is held.
    fn follow(
        &mut self,
        at: usize,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.formatted.is_none()
            || modifiers.number_of_modifiers() != 1
            || !modifiers.secondary(cx)
        {
            return false;
        }
        let reference = self.projection.as_ref().and_then(|projection| {
            let projection = projection.borrow();
            let (label, target) = projection.cross_reference_target(at)?;
            Some((label.to_owned(), target.clone()))
        });
        if let Some((label, target)) = reference {
            if let Some(file) = target.file {
                cx.emit(EditorEvent::FollowReference { file, label });
            } else {
                self.jump_to(Selection::caret(target.offset), window, cx);
            }
            return true;
        }
        if let Some(address) = self.address_at(at) {
            cx.emit(EditorEvent::OpenLink(address));
            return true;
        }
        if self.term_at(at).is_some() {
            cx.emit(EditorEvent::FollowTerm(at));
            return true;
        }
        false
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        self.finish_composition(window, cx);
        self.input_viewport(window);
        let Some(viewport) = self.viewport.clone() else {
            return;
        };
        if let Some(start) = self.fold_button_at(&viewport, event.position) {
            self.toggle_fold(start, window, cx);
            return;
        }
        if self.results_mouse_down(&viewport, event, window, cx)
            || self.table_head_mouse_down(&viewport, event.position, window, cx)
            || self.start_row_drag(&viewport, event.position, window, cx)
            || self.figure_mouse_down(&viewport, event, window, cx)
            || self.column_mouse_down(&viewport, event, window, cx)
        {
            return;
        }
        if let Some(entry) = viewport.contents_entry_at(event.position) {
            cx.emit(EditorEvent::FollowContents(entry));
            return;
        }
        if let Some(field) = viewport.fields_target(event.position, event.click_count == 2) {
            cx.emit(EditorEvent::OpenFields(field));
            return;
        }
        if event.click_count == 1
            && !event.modifiers.modified()
            && let Some(note) = viewport.footnote_at(event.position)
        {
            self.set_selections(vec![Selection::caret(note.end)], window, cx);
            cx.emit(EditorEvent::OpenFootnote(note));
            return;
        }
        if let Some(at) = viewport.source_character_at(event.position)
            && self.follow(at, event.modifiers, window, cx)
        {
            return;
        }
        if event.click_count == 2
            && let Some(text) = viewport.number_text_at(event.position)
        {
            self.number_double_click(text, window, cx);
            return;
        }
        let caret = viewport.hit(event.position);
        if self.arm_text_drag(&viewport, caret, event, window, cx) {
            self.vertical_goal.clear();
            cx.notify();
            return;
        }
        // Each click on a checkbox changes it, however fast they come.
        let unit = if self.checkbox_at(&viewport, event.position).is_some() {
            DragUnit::of(1)
        } else {
            DragUnit::of(event.click_count)
        };
        let target = if matches!(unit, DragUnit::Word) {
            viewport.character_at(event.position)
        } else {
            caret.offset
        };
        let range = unit.range(&viewport, &self.document.buffer, event.position, target);
        self.start_selection(unit, range, caret, event.modifiers.shift, window, cx);
    }

    /// Select a unit under the pointer, or up to it, and let a drag extend it.
    fn start_selection(
        &mut self,
        unit: DragUnit,
        range: Range<usize>,
        caret: Caret,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = if extend {
            let anchor = self.document.primary().anchor;
            Selection {
                anchor,
                head: if caret.offset < anchor {
                    range.start
                } else {
                    range.end
                },
            }
        } else {
            Selection {
                anchor: range.start,
                head: range.end,
            }
        };
        let auto_scroll = cx.spawn_in(window, async move |editor, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if editor
                    .update_in(cx, |editor, window, cx| {
                        let Some(Drag::Selection {
                            position: Some(position),
                            ..
                        }) = &editor.drag
                        else {
                            return;
                        };
                        editor.extend_drag_selection(*position, true, window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.drag = Some(Drag::Selection {
            unit,
            origin: if extend {
                selection.anchor..selection.anchor
            } else {
                range
            },
            position: None,
            _auto_scroll: auto_scroll,
        });
        self.vertical_goal.clear();
        let affinity = if selection.head == caret.offset {
            caret.affinity
        } else {
            Affinity::After
        };
        self.select(vec![selection], affinity, false, window, cx);
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Drag::Text(drag)) = &mut self.drag {
            drag.advance(event.position);
            if drag.active {
                cx.notify();
            }
            return;
        }
        if let Some(Drag::Selection { position, .. }) = &mut self.drag {
            *position = Some(event.position);
            self.extend_drag_selection(event.position, false, window, cx);
        }
    }

    fn extend_drag_selection(
        &mut self,
        position: Point<Pixels>,
        scroll_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Drag::Selection { unit, origin, .. }) = &self.drag else {
            return;
        };
        let (unit, origin) = (*unit, origin.clone());
        let Some(viewport) = self.viewport.clone() else {
            return;
        };
        let bounds = self.visible_bounds;
        let delta = position.y - position.y.clamp(bounds.top(), bounds.bottom());
        let height = viewport.layout.row_height;
        let delta = delta.clamp(-height * 3., height * 3.);
        let scrolled = self.scroll_by(delta, window);
        if scroll_only && !scrolled {
            return;
        }
        let current;
        let viewport = if self.viewport_dirty {
            current = viewport
                .layout
                .viewport(&self.document.buffer, self.scroll, window);
            &current
        } else {
            &viewport
        };
        let caret = viewport.hit(position);
        let offset = if matches!(unit, DragUnit::Word) {
            viewport.character_at(position)
        } else {
            caret.offset
        };
        let target = unit.range(viewport, &self.document.buffer, position, offset);
        let selection = Selection::extended(&origin, target);
        self.select(vec![selection], caret.affinity, false, window, cx);
        if scrolled {
            cx.notify();
        }
    }

    fn update_blink(&mut self, window: &Window, cx: &Context<Self>) {
        if !self.focus.is_focused(window) {
            self.blink = None;
            self.caret_visible = true;
            return;
        }
        if self.blink.is_some() {
            return;
        }
        self.last_activity = Instant::now();
        self.blink = Some(cx.spawn_in(window, async move |editor, cx| {
            let mut delay = BLINK_INTERVAL;
            loop {
                cx.background_executor().timer(delay).await;
                let Ok(next) = editor.update(cx, |editor, cx| {
                    let elapsed = editor.last_activity.elapsed().as_millis();
                    let interval = BLINK_INTERVAL.as_millis();
                    let visible = (elapsed / interval).is_multiple_of(2);
                    if editor.caret_visible != visible {
                        editor.caret_visible = visible;
                        cx.notify();
                    }
                    Duration::from_millis((interval - elapsed % interval) as u64)
                }) else {
                    break;
                };
                delay = next;
            }
        }));
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn paint_page(editor: &Editor, bounds: Bounds<Pixels>, dark: bool, window: &mut Window) {
    let mut bounds = editor.page_column(bounds);
    let Some(viewport) = editor
        .row_drag
        .as_ref()
        .and_then(|drag| drag.frame.as_ref())
        .map(|frame| &frame.viewport)
        .or(editor.viewport.as_ref())
    else {
        return;
    };
    let layout = &viewport.layout;
    let gutter = rgb(if dark { 0x292929 } else { 0xf5f5f5 });
    let Some(page) = editor.appearance.page else {
        window.paint_quad(fill(bounds, rgb(if dark { 0x1f1f1f } else { 0xffffff })));
        if layout.shows_numbers() {
            bounds.size.width = layout.gutter_right - layout.bounds.left();
            window.paint_quad(fill(bounds, gutter));
        }
        return;
    };
    if page.background.is_transparent() {
        return;
    }
    // Mid-document the sheet runs off the top and bottom. At the end it stops
    // above the desk; a short document still shows a full sheet down to it.
    let ends = viewport.bottom() - layout.bounds.top() <= bounds.size.height + px(0.01);
    if ends {
        bounds.size.height -= page.desk;
    }
    let starts = viewport.shows_page_top();
    if starts {
        bounds.origin.y += page.desk;
        bounds.size.height -= page.desk;
    }
    let mut sheet = Sheet::new(bounds, page.radius);
    if !starts {
        sheet.runs_off_top();
    }
    if !ends {
        sheet.runs_off_bottom();
    }
    sheet.paint_paper(page.background, window);
    if layout.shows_numbers() {
        bounds.size.width = layout.gutter_right - layout.bounds.left();
        let corners = Corners {
            top_right: px(0.),
            bottom_right: px(0.),
            ..sheet.corners()
        };
        window.paint_quad(fill(bounds, gutter).corner_radii(corners));
    }
    sheet.paint_edge(dark, window);
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_blink(window, cx);
        self.update_occurrences(window, cx);
        let dark = cx.try_global::<Theme>().is_some_and(Theme::is_dark);
        let page_editor = cx.entity();
        let element = actions::listen(
            div()
                .size_full()
                .relative()
                .track_focus(&self.focus)
                .key_context(KEY_CONTEXT),
            cx,
        )
        .capture_key_down(cx.listener(|editor, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && editor.pointer_selection {
                editor.pointer_selection = false;
                editor.number_picked = false;
                cx.notify();
            }
            if event.keystroke.key == "escape" && editor.is_cropping() {
                editor.stop_cropping(cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if event.keystroke.key == "escape"
                && (editor.cancel_text_drag()
                    || editor.cancel_row_drag(cx)
                    || editor.cancel_column_resize()
                    || editor.cancel_column_drag()
                    || editor.deselect_figure(window, cx)
                    || editor.clear_table_selection(window, cx))
            {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_modifiers_changed(cx.listener(|editor, _, _, cx| {
            if editor.active_text_drag().is_some() {
                cx.notify();
            }
        }));
        let element = self
            .accessible_editor(element, cx)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        paint_page(page_editor.read(cx), bounds, dark, window)
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .map(|element| {
                let text = EditorElement {
                    editor: cx.entity(),
                };
                if self.whole {
                    return element.child(text);
                }
                let resizing = self.figure_resize.is_some()
                    || self.is_dragging_crop()
                    || self.column_resize.is_some()
                    || self.column_drag.is_some();
                let dragging = self.row_drag.as_ref().is_some_and(|drag| drag.dragging);
                element
                    .child(
                        ScrollBounce::new("editor-scroll", self.scrollbar.handle(), text)
                            .enabled(!resizing && !dragging),
                    )
                    .child(self.scrollbar.overlay())
            });
        if self.spelling.options.is_some() {
            let editor = cx.weak_entity();
            // The context menu inherits its trigger's font. Keep the document
            // face on the editor inside that trigger.
            div()
                .size_full()
                .font_family(self.appearance.gutter_font.family.clone())
                .child(element.font_family(window.text_style().font_family))
                .context_menu(move |menu, window, cx| {
                    spelling::context_menu(editor.clone(), menu, window, cx)
                })
                .into_any_element()
        } else {
            element.into_any_element()
        }
    }
}

type MenuItems = Rc<
    dyn Fn(
        PopupMenu,
        bool,
        Option<TableContext>,
        &mut Window,
        &mut Context<PopupMenu>,
    ) -> PopupMenu,
>;

#[derive(Clone, Copy)]
enum DragUnit {
    Character,
    Word,
    Line,
}

impl DragUnit {
    fn of(click_count: usize) -> Self {
        match click_count {
            0 | 1 => Self::Character,
            2 => Self::Word,
            _ => Self::Line,
        }
    }

    fn range(
        self,
        viewport: &Viewport,
        buffer: &Buffer,
        position: Point<Pixels>,
        offset: usize,
    ) -> Range<usize> {
        match self {
            Self::Character => offset..offset,
            Self::Line if let Some(range) = viewport.line_at(position) => range,
            Self::Word if let Some(range) = viewport.word_at(position) => range,
            Self::Line => {
                let row = buffer.offset_to_point(offset).row;
                let start = buffer.point_to_offset(crate::buffer::Point::new(row, 0));
                let end = (start + buffer.line_len(row) as usize + 1).min(buffer.len());
                start..end
            }
            Self::Word => {
                let row = buffer.offset_to_point(offset).row;
                let start = buffer.point_to_offset(crate::buffer::Point::new(row, 0));
                let end = start + buffer.line_len(row) as usize;
                let line: String = buffer.text_for_range(start..end).collect();
                line.split_word_bound_indices()
                    .map(|(i, segment)| start + i..start + i + segment.len())
                    .find(|range| range.contains(&offset) || (offset == end && range.end == end))
                    .unwrap_or(offset..offset)
            }
        }
    }
}

enum Drag {
    Selection {
        unit: DragUnit,
        origin: Range<usize>,
        position: Option<Point<Pixels>>,
        _auto_scroll: Task<()>,
    },
    Text(text_drag::TextDrag),
}

struct EditorElement {
    editor: Entity<Editor>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Rc<Viewport>);

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.).into(), relative(1.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let visible_bounds = window.content_mask().bounds.intersect(&bounds);
        let viewport = self.editor.update(cx, |editor, cx| {
            editor.visible_bounds = visible_bounds;
            let viewport = editor.update_viewport(editor.page_column(bounds), window);
            #[cfg(debug_assertions)]
            editor.prepare_feedback(&viewport, window, cx);
            editor.prepare_drag_frame(&viewport, window, cx);
            if editor
                .row_settle
                .as_ref()
                .is_some_and(|slide| slide.remaining(cx.background_executor().now()) == 0.)
            {
                editor.row_settle = None;
            }
            if let (Some(first), Some(last)) = (viewport.rows.first(), viewport.rows.last()) {
                editor.prepare_spelling(first.range().start..last.range().end, window, cx);
            }
            editor.prepare_accessibility(&viewport, window, cx);
            viewport
        });
        let editor = self.editor.read(cx);
        let dragging = editor.row_drag.as_ref().is_some_and(|drag| drag.dragging)
            || editor.active_text_drag().is_some();
        let hovered = self
            .editor
            .read(cx)
            .inline_hover
            .clone()
            .map(|range| (range, window.mouse_position(), false));
        #[cfg(debug_assertions)]
        let hovered = if let Some(range) = self.editor.read(cx).feedback_field().cloned() {
            viewport
                .text_bounds(range.clone())
                .map(|rect| (range, rect.center(), true))
        } else {
            hovered
        };
        if !dragging
            && let Some((range, pointer, pinned)) = hovered
            && self.editor.read(cx).hover_at(&viewport, pointer).as_ref() == Some(&range)
        {
            let editor = self.editor.read(cx);
            let tooltip = editor.inline_tooltip(range.clone());
            if let Some(tooltip) = tooltip {
                let view = Tooltip::new(tooltip).build(window, cx);
                let editor = self.editor.clone();
                let viewport = viewport.clone();
                let hitbox = hitbox.clone();
                window.set_tooltip(AnyTooltip {
                    view,
                    mouse_position: pointer + point(px(7.), px(12.)),
                    check_visible_and_update: Rc::new(move |_, window, cx| {
                        pinned
                            || (hitbox.is_hovered(window)
                                && editor
                                    .read(cx)
                                    .hover_at(&viewport, window.mouse_position())
                                    .as_ref()
                                    == Some(&range))
                    }),
                });
            }
        }
        let fold_tip = hitbox
            .is_hovered(window)
            .then(|| {
                self.editor
                    .read(cx)
                    .fold_button_at(&viewport, window.mouse_position())
            })
            .flatten()
            .map(|start| (start, window.mouse_position(), false));
        #[cfg(debug_assertions)]
        let fold_tip = if let Some(Feedback::FoldChevron(start)) = self.editor.read(cx).feedback {
            let controls = self.editor.read(cx).fold_controls.as_ref().unwrap();
            viewport
                .rows
                .iter()
                .find(|row| row.drag_start() == start)
                .map(|row| (start, viewport.fold_button(row, controls).center(), true))
        } else {
            fold_tip
        };
        if !dragging && let Some((start, pointer, pinned)) = fold_tip {
            let editor = self.editor.read(cx);
            let controls = editor.fold_controls.as_ref().unwrap();
            let label = if editor.folds.is_closed(start) {
                &controls.unfold
            } else {
                &controls.fold
            };
            let offset = point(controls.gap, controls.icon_size);
            let view = Tooltip::new(label.clone()).build(window, cx);
            let editor = self.editor.clone();
            let viewport = viewport.clone();
            let hitbox = hitbox.clone();
            window.set_tooltip(AnyTooltip {
                view,
                mouse_position: pointer + offset,
                check_visible_and_update: Rc::new(move |_, window, cx| {
                    pinned
                        || (hitbox.is_hovered(window)
                            && editor
                                .read(cx)
                                .fold_button_at(&viewport, window.mouse_position())
                                == Some(start))
                }),
            });
        }
        if !dragging && hitbox.is_hovered(window) {
            let editor = self.editor.read(cx);
            let pointer = window.mouse_position();
            let row = viewport.row_at_y(pointer.y);
            if viewport.layout.in_gutter(pointer.x)
                && viewport.drag_row_bounds(row).contains(&pointer.y)
                && let Some(first) = row.first_table_row()
                && let Some(options) = &editor.formatted
            {
                let label = if first {
                    &options.drag_table
                } else {
                    &options.drag_table_row
                };
                let start = row.drag_start();
                let view = Tooltip::new(label.clone()).build(window, cx);
                let viewport = viewport.clone();
                let hitbox = hitbox.clone();
                window.set_tooltip(AnyTooltip {
                    view,
                    mouse_position: pointer + point(px(7.), px(12.)),
                    check_visible_and_update: Rc::new(move |_, window, _| {
                        let pointer = window.mouse_position();
                        hitbox.is_hovered(window)
                            && viewport.layout.in_gutter(pointer.x)
                            && viewport.row_at_y(pointer.y).drag_start() == start
                    }),
                });
            }
        }
        (hitbox, viewport)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        (hitbox, viewport): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let editor = self.editor.read(cx);
        let focus = editor.focus.clone();
        let focused = focus.is_focused(window);
        let dark = cx.try_global::<Theme>().is_some_and(Theme::is_dark);
        let color = |light, night| rgb(if dark { night } else { light });
        let palette = Palette::shade(dark, cx);
        let drag = editor.row_drag.as_ref().filter(|drag| drag.dragging);
        let frame = drag.and_then(|drag| drag.frame.as_ref());
        let original = &**viewport;
        let numbered = frame.map_or_else(|| viewport.clone(), |frame| frame.viewport.clone());
        let now = cx.background_executor().now();
        let animated = frame
            .and_then(|frame| frame.animated_viewport(window, now))
            .or_else(|| {
                let slide = editor.row_settle.as_ref()?;
                slide.viewport(&numbered, window, now)
            });
        let viewport = animated.as_ref().unwrap_or(&numbered);
        let lifted_unit = frame.map(|frame| frame.lifted.clone());
        let lifted = |row: &layout::VisualRow| {
            lifted_unit
                .as_ref()
                .is_some_and(|unit| unit.contains(&row.drag_start()))
        };
        let gap = frame.and_then(|frame| frame.opened_gap(animated.as_ref()));
        let card = drag.map(|drag| (drag.card.clone(), drag.position));
        let selected_figure = editor.selected_figure().filter(|_| frame.is_none());
        let picked_number = editor.picked_number().filter(|_| frame.is_none());
        let cropping = editor.cropping;
        let picked_picture = editor.visible_picture(viewport).map(|(start, _)| start);
        let figure_width_label = editor
            .figure_preview_width()
            .zip(editor.formatted.as_ref())
            .map(|(width, options)| {
                SharedString::from(format!("{width} {}", options.figure_width_unit))
            });
        let selections = if selected_figure.is_some() || frame.is_some() {
            Vec::new()
        } else if editor.composition.is_some() {
            vec![editor.input_selection()]
        } else {
            editor.selections()
        };
        let column = editor
            .document
            .column_selection()
            .filter(|_| frame.is_none());
        let table_row_selection = editor
            .table_context()
            .is_some_and(|target| target.row.is_some() && target.column.is_none());
        let active_table = editor.table_start().filter(|_| frame.is_none());
        let marked = editor.marked().filter(|_| frame.is_none());
        // Without paper of its own it is a field in something else.
        let page = editor.appearance.page;
        let has_paper = page.is_none_or(|page| !page.background.is_transparent());
        let active_row = selections.first().map(|selection| {
            viewport
                .layout
                .snapshot(&editor.document.buffer)
                .offset_to_point(selection.head)
                .row
        });
        let affinity = editor.document.affinity();
        let caret_visible = editor.caret_visible;
        let primary = editor.input_caret();
        let numbered_lines = editor.numbered.clone();
        let highlights = if frame.is_none() {
            editor.highlights.clone()
        } else {
            Arc::from([])
        };
        let readers = editor.readers();
        let comment_highlights = if frame.is_none() {
            editor.comment_highlights()
        } else {
            Vec::new()
        };
        let occurrences = editor
            .occurrence
            .as_ref()
            .filter(|_| frame.is_none())
            .zip(editor.occurrence_color)
            .map(|(word, color)| (viewport.occurrence_highlights(word), color));
        let misspellings = if frame.is_some() {
            Default::default()
        } else {
            editor.spelling.visible.clone()
        };
        let hovered_field = editor
            .inline_hover
            .as_ref()
            .filter(|_| drag.is_none())
            .map(|range| range.start);
        #[cfg(debug_assertions)]
        let hovered_field = editor
            .feedback_field()
            .map(|range| range.start)
            .or(hovered_field);
        let pointer = window.mouse_position();
        let text_drag = editor.active_text_drag();
        let copy = text_drag::copy_modifier(window.modifiers());
        let drop_target = text_drag
            .filter(|_| hitbox.is_hovered(window))
            .and_then(|drag| editor.text_drop_target(drag, original, pointer, copy));
        let dragging_text = text_drag.is_some();
        let hover = !dragging_text && hitbox.is_hovered(window);
        let hovered_unit = hover
            .then(|| editor.hovered_drag_unit(original, pointer))
            .flatten();
        let fold_hovered = hover && editor.fold_button_at(original, pointer).is_some();
        let gutter_hovered = hovered_unit.is_some() && original.layout.in_gutter(pointer.x);
        let show_folds = hover
            && (fold_hovered
                || (original.layout.bounds.left()..original.layout.text_left).contains(&pointer.x));
        #[cfg(debug_assertions)]
        let show_folds = show_folds || matches!(editor.feedback, Some(Feedback::FoldChevron(_)));
        let lit_unit = drag.map(|drag| drag.unit.clone()).or_else(|| {
            // Only a pointer over the line numbers lights the line up.
            hovered_unit
                .as_ref()
                .filter(|_| gutter_hovered && original.layout.shows_numbers())
                .map(|_| editor.physical_line(original.row_at_y(pointer.y)))
        });
        #[cfg(debug_assertions)]
        let lit_unit =
            if let Some(Feedback::HoverRow(at) | Feedback::FoldChevron(at)) = editor.feedback {
                original
                    .rows
                    .iter()
                    .find(|row| row.drag_start() == at)
                    .map(|row| editor.physical_line(row))
                    .or(lit_unit)
            } else {
                lit_unit
            };
        let accent = palette.accent_ink;
        let visible_bounds = editor.visible_bounds;
        let resize_cursor = editor.results_cursor(original, pointer, window);
        let resize_cursor = resize_cursor.or_else(|| editor.resize_cursor(original, pointer));
        let hovered = hover && drag.is_none() && editor.drag.is_none();
        let table_head = hovered
            .then(|| editor.table_head_at(original, pointer))
            .flatten();
        if dragging_text {
            window.set_window_cursor_style(text_drag::cursor(drop_target.is_some(), copy));
        } else if drag.is_some() {
            window.set_window_cursor_style(CursorStyle::ClosedHand);
        } else {
            window.set_cursor_style(
                if fold_hovered || original.contents_entry_at(pointer).is_some() {
                    CursorStyle::PointingHand
                } else if gutter_hovered {
                    CursorStyle::OpenHand
                } else {
                    resize_cursor.unwrap_or(CursorStyle::IBeam)
                },
                hitbox,
            );
        }
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );

        let fold_controls = editor.fold_controls.clone();
        let open_folds: Vec<_> = if show_folds && drag.is_none() && fold_controls.is_some() {
            viewport
                .rows
                .iter()
                .filter(|row| row.is_first() && editor.folds.group(row.drag_start()).is_some())
                .map(|row| row.drag_start())
                .collect()
        } else {
            Vec::new()
        };

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(gap) = gap {
                let rect = Bounds::new(
                    point(viewport.layout.text_left, gap.start),
                    size(viewport.layout.figure_column(), gap.end - gap.start),
                );
                window.paint_quad(quad(
                    rect,
                    px(4.),
                    accent.opacity(0.10),
                    px(1.),
                    accent.opacity(0.55),
                    BorderStyle::Dashed,
                ));
            }
            let scale = viewport.point_scale();
            viewport.paint_repeats(window);
            for frame in viewport.frames() {
                frame.paint(scale, dark, window);
            }
            let mut occurrences = occurrences
                .as_ref()
                .into_iter()
                .flat_map(|(rects, color)| rects.iter().map(move |rect| (*rect, *color)))
                .peekable();
            for (index, row) in viewport.rows.iter().enumerate() {
                if lifted(row) {
                    continue;
                }
                let y = row.text_y();
                let height = row.height;
                let active = !viewport.layout.is_formatted()
                    && has_paper
                    && Some(row.source_row()) == active_row;
                if active {
                    // A soft band in the gutter's grey, inset inside the white
                    // text area so it never touches the gutter or the page edge.
                    let page = viewport.layout.bounds;
                    let left = viewport.layout.gutter_right.max(page.left()) + px(4.);
                    let line =
                        Bounds::new(point(left, y), size(page.right() - px(4.) - left, height));
                    window.paint_quad(fill(line, color(0xf5f5f5, 0x292929)).corner_radii(px(4.)));
                }
                let visible = row.range();
                let selected_row = table_row_selection
                    && selections
                        .first()
                        .is_some_and(|selection| selection.range() == visible);
                row.paint_grid(
                    selected_row,
                    column,
                    active_table.map(|table| {
                        (
                            table,
                            (column.is_none() && !table_row_selection && selections.len() == 1)
                                .then_some(primary.offset),
                        )
                    }),
                    palette,
                    window,
                );
                if viewport.layout.review_changed(row) {
                    let bar = Bounds::new(point(bounds.left() + px(2.), y), size(px(3.), height));
                    window.paint_quad(fill(bar, layout::review_color(dark)));
                }
                for (rect, background) in viewport.style_backgrounds(index) {
                    // Inset within the row so marks on neighbouring rows and
                    // the current-row band do not touch.
                    let inset = rect.size.height * 0.1;
                    let rect = Bounds::new(
                        rect.origin + point(px(0.), inset),
                        size(rect.size.width, rect.size.height - inset * 2.),
                    );
                    window.paint_quad(fill(rect, background).corner_radii(px(3.)));
                }
                while let Some((rect, color)) = occurrences.next_if(|(rect, _)| rect.top() <= y) {
                    window.paint_quad(quad(
                        rect,
                        px(3.),
                        color,
                        px(0.),
                        transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
                let first = highlights.partition_point(|range| range.end <= visible.start);
                for range in highlights[first..]
                    .iter()
                    .take_while(|range| range.start <= visible.end)
                {
                    for rect in viewport.highlights(index, range.clone(), true) {
                        window.paint_quad(fill(rect, color(0xffde81, 0x66501e)));
                    }
                }
                for range in selections
                    .iter()
                    .map(|selection| selection.range())
                    .chain(picked_number.clone())
                {
                    if !range.is_empty() && !selected_row {
                        for rect in viewport.highlights(index, range, true) {
                            window.paint_quad(fill(
                                rect,
                                if focused {
                                    palette.text_selection
                                } else {
                                    color(0xdbe2ea, 0x3c4653).into()
                                },
                            ));
                        }
                    }
                }
                for reader in &readers {
                    for selection in &reader.selections {
                        for rect in viewport.highlights(index, selection.range(), true) {
                            window.paint_quad(fill(rect, reader.color.opacity(0.22)));
                        }
                    }
                }
                for (range, active) in &comment_highlights {
                    if range.end < visible.start || range.start > visible.end {
                        continue;
                    }
                    let amber = if *active {
                        color(0xbf7816, 0xffc363)
                    } else {
                        color(0xe4c181, 0x9a7849)
                    };
                    let paint = |window: &mut Window, rect: Bounds<Pixels>| {
                        let underline = Bounds::new(
                            point(rect.left(), rect.bottom() - px(2.)),
                            size(rect.size.width.max(px(4.)), px(2.)),
                        );
                        window.paint_quad(fill(underline, amber));
                    };
                    if range.is_empty() {
                        if let Some(rect) = viewport.caret_bounds(Caret {
                            offset: range.start,
                            affinity: Affinity::After,
                        }) && (y..y + height).contains(&rect.top())
                        {
                            paint(window, rect);
                        }
                    } else {
                        for rect in viewport.highlights(index, range.clone(), false) {
                            paint(window, rect);
                        }
                    }
                }
                for (field, rect) in viewport.filled_field_bounds(index) {
                    let mut x = rect.left();
                    while x < rect.right() {
                        window.paint_quad(fill(
                            Bounds::new(point(x, rect.bottom() - px(2.)), size(px(1.), px(1.))),
                            color(0x687d98, 0x8cabc9),
                        ));
                        x += px(3.);
                    }
                    if hovered_field == Some(field) {
                        window.paint_quad(quad(
                            rect,
                            px(3.),
                            transparent_black(),
                            px(1.),
                            color(0xb9c9dc, 0x596c86),
                            BorderStyle::Solid,
                        ));
                    }
                }
                for word in misspellings.iter() {
                    for piece in word
                        .pieces()
                        .iter()
                        .filter(|piece| piece.start < visible.end && piece.end > visible.start)
                    {
                        for rect in viewport.highlights(index, piece.clone(), false) {
                            window.paint_underline(
                                point(rect.left(), rect.bottom() - px(3.)),
                                rect.size.width,
                                &UnderlineStyle {
                                    color: Some(color(0xca202e, 0xff6d7a).into()),
                                    thickness: px(1.),
                                    wavy: true,
                                },
                            );
                        }
                    }
                }
                for rect in row.review_dots() {
                    let mut x = rect.left();
                    while x < rect.right() {
                        window.paint_quad(fill(
                            Bounds::new(point(x, rect.bottom() - px(2.)), size(px(1.), px(1.))),
                            layout::review_color(dark),
                        ));
                        x += px(3.);
                    }
                }
                if let Some(range) = &marked {
                    for rect in viewport.highlights(index, range.clone(), false) {
                        let underline = Bounds::new(
                            point(rect.left(), rect.bottom() - px(2.)),
                            size(rect.size.width, px(1.)),
                        );
                        window.paint_quad(fill(underline, accent));
                    }
                }
            }

            if let Some(tint) = lit_unit
                .as_ref()
                .and_then(|unit| original.lifted_rows(unit))
            {
                let left = original.layout.bounds.left() + px(2.);
                let right = original.layout.handle_right() - px(2.);
                let rect = Bounds::new(
                    point(left, tint.start),
                    size(right - left, tint.end - tint.start),
                );
                // The same tint as a selected row in the Explorer.
                window.paint_quad(fill(rect, palette.selection).corner_radii(px(4.)));
            }

            if let Some(controls) = &fold_controls {
                viewport.paint_folds(controls, &open_folds, lifted_unit.as_ref(), window, cx);
            }

            // During a drag, gutter numbers belong to the settled arrangement.
            if numbered.layout.shows_numbers() {
                for row in &numbered.rows {
                    let Some(line) = row.number() else {
                        continue;
                    };
                    let Some(number) = numbered_lines.at(line as usize) else {
                        continue;
                    };
                    let is_active = Some(line) == active_row;
                    numbered.paint_number(row, number.to_string(), is_active, window, cx);
                }
            }

            for row in &viewport.rows {
                if lifted(row) {
                    continue;
                }
                if let Some((image, bounds)) = row.figure() {
                    layout::paint_figure(image.clone(), bounds, dark, window);
                    if selected_figure
                        .as_ref()
                        .is_some_and(|span| span.start == row.drag_start())
                    {
                        let paper = color(0xffffff, 0x202020).into();
                        match &cropping {
                            Some(cropping) => cropping.frame.paint(bounds, accent, paper, window),
                            None => figure_edit::Handle::paint_all(bounds, accent, paper, window),
                        }
                        if let Some(label) = figure_width_label.clone() {
                            figure_edit::paint_width(
                                label,
                                bounds.top_right(),
                                accent,
                                color(0xffffff, 0x102033).into(),
                                window,
                                cx,
                            );
                        }
                    }
                }
                for (at, image, bounds) in row.pictures(&viewport.layout) {
                    layout::paint_picture(image, bounds, dark, window);
                    if picked_picture == Some(at) {
                        let paper = color(0xffffff, 0x202020).into();
                        match &cropping {
                            Some(cropping) => cropping.frame.paint(bounds, accent, paper, window),
                            None => figure_edit::Handle::paint_all(bounds, accent, paper, window),
                        }
                    }
                }
                viewport.paint_decorations(row, window, cx);
                row.paint_text(window, cx);
                row.paint_contents(
                    &viewport.layout,
                    color(0x3f4b59, 0xc4c9d1).into(),
                    window,
                    cx,
                );
            }

            for results in viewport.results(window) {
                results.paint(&numbered_lines, window, cx);
            }

            for reader in &readers {
                reader.paint_cursors(viewport, bounds, window, cx);
            }
            if focused && caret_visible && column.is_none() && !dragging_text {
                for (index, selection) in selections.iter().enumerate() {
                    if selection.anchor == selection.head || (index == 0 && marked.is_some()) {
                        let caret = if index == 0 {
                            primary
                        } else {
                            Caret {
                                offset: selection.head,
                                affinity,
                            }
                        };
                        if let Some(rect) = viewport.caret_bounds(caret) {
                            let rect = Bounds::new(
                                rect.origin + point(px(0.), px(2.)),
                                size(rect.size.width, rect.size.height - px(4.)),
                            );
                            window.paint_quad(fill(rect, accent));
                        }
                    }
                }
            }
            if let Some((_, rect)) = drop_target {
                text_drag::paint_drop_caret(rect, accent, window);
                #[cfg(target_os = "windows")]
                if copy {
                    text_drag::paint_copy_badge(pointer, visible_bounds, accent, window);
                }
            }
            if let Some((card, pointer)) = card {
                card.paint(pointer, visible_bounds, dark, window, cx);
            }
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let at = hovered.then_some(pointer);
            let editor = self.editor.read(cx);
            editor.paint_table_heads(original, at, palette, window);
            let unit = editor.formatted.as_ref();
            let unit = unit.map(|options| options.figure_width_unit.clone());
            if let Some(((width, at), unit)) = editor.column_label().zip(unit) {
                figure_edit::paint_width(
                    format!("{width} {unit}").into(),
                    at + point(px(4.), px(-40.)),
                    accent,
                    color(0xffffff, 0x102033).into(),
                    window,
                    cx,
                );
            }
        });
        self.listen_mouse(
            hitbox,
            &focus,
            hovered_unit,
            (gutter_hovered, fold_hovered, show_folds),
            resize_cursor,
            table_head,
            window,
        );
    }
}

/// Text that stays at one height while its size changes.
struct Held {
    text: Anchor,
    /// Which part of the way down its row.
    within: f32,
    /// How far down the view.
    down: Pixels,
    /// Where the view was left. When it is elsewhere, the reader moved on.
    scroll: Scroll,
    waits: bool,
}

impl EditorElement {
    fn listen_mouse(
        &self,
        hitbox: &Hitbox,
        focus: &FocusHandle,
        hovered_unit: Option<Range<usize>>,
        hover_state: (bool, bool, bool),
        resize_cursor: Option<CursorStyle>,
        table_head: Option<(usize, table_heads::TableHead)>,
        window: &mut Window,
    ) {
        let editor = self.editor.clone();
        let target = hitbox.clone();
        let focus = focus.clone();
        let scrolling = editor.clone();
        let scroll_target = target.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if !phase.bubble() || !scroll_target.is_hovered(window) {
                return;
            }
            scrolling.update(cx, |editor, cx| {
                let Some(view) = editor.viewport.as_ref() else {
                    return;
                };
                let row = view.row_at_y(event.position.y);
                let Some((table, limit)) = row.horizontal_grid(event.position.x) else {
                    return;
                };
                let delta = event.delta.pixel_delta(view.layout.row_height);
                let dx = if event.modifiers.shift && delta.x == px(0.) {
                    delta.y
                } else {
                    delta.x
                };
                if dx == px(0.) || dx.abs() < delta.y.abs() && !event.modifiers.shift {
                    return;
                }
                if editor.grid_state.borrow_mut().scroll(table, -dx, limit) {
                    editor.viewport_dirty = true;
                    cx.notify();
                    cx.stop_propagation();
                }
            });
        });
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble() && event.button == MouseButton::Left && target.is_hovered(window) {
                window.focus(&focus, cx);
                editor.update(cx, |editor, cx| editor.mouse_down(event, window, cx));
                cx.stop_propagation();
            }
        });
        let editor = self.editor.clone();
        let target = hitbox.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() {
                return;
            }
            if event.dragging() && editor.read(cx).is_dragging_crop() {
                editor.update(cx, |editor, cx| editor.drag_crop(event.position, cx));
                cx.stop_propagation();
            } else if event.dragging() && editor.read(cx).figure_resize.is_some() {
                editor.update(cx, |editor, cx| {
                    editor.update_figure_resize(event.position, cx)
                });
                cx.stop_propagation();
            } else if event.dragging() && editor.read(cx).column_resize.is_some() {
                editor.update(cx, |editor, cx| {
                    editor.update_column_resize(event.position, cx)
                });
                cx.stop_propagation();
            } else if event.dragging() && editor.read(cx).column_drag.is_some() {
                editor.update(cx, |editor, cx| {
                    editor.update_column_drag(event.position, cx)
                });
                cx.stop_propagation();
            } else if event.dragging() && editor.read(cx).row_drag.is_some() {
                editor.update(cx, |editor, cx| editor.update_row_drag(event.position, cx));
                cx.stop_propagation();
            } else if event.dragging() && editor.read(cx).drag.is_some() {
                editor.update(cx, |editor, cx| editor.mouse_move(event, window, cx));
                cx.stop_propagation();
            } else {
                if matches!(editor.read(cx).drag, Some(Drag::Text(_))) {
                    editor.update(cx, |editor, cx| {
                        editor.cancel_text_drag();
                        cx.notify();
                    });
                }
                let state = editor.read(cx);
                let viewport = state
                    .viewport
                    .as_ref()
                    .filter(|_| target.is_hovered(window));
                let next = viewport.and_then(|view| state.hovered_drag_unit(view, event.position));
                let next_gutter = next.is_some()
                    && viewport.is_some_and(|view| view.layout.in_gutter(event.position.x));
                let next_fold = viewport
                    .is_some_and(|view| state.fold_button_at(view, event.position).is_some());
                let next_show = viewport
                    .is_some_and(|view| next_fold || view.layout.in_gutter(event.position.x));
                let inline = viewport.and_then(|view| state.hover_at(view, event.position));
                let cursor = viewport.and_then(|view| state.resize_cursor(view, event.position));
                let head = viewport.and_then(|view| state.table_head_at(view, event.position));
                if next != hovered_unit
                    || (next_gutter, next_fold, next_show) != hover_state
                    || inline != state.inline_hover
                    || cursor != resize_cursor
                    || head != table_head
                {
                    editor.update(cx, |editor, cx| {
                        editor.inline_hover = inline;
                        cx.notify();
                    });
                }
            }
        });
        let editor = self.editor.clone();
        let target = hitbox.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if event.button != MouseButton::Left {
                return;
            }
            if !phase.bubble() && matches!(editor.read(cx).drag, Some(Drag::Selection { .. })) {
                editor.update(cx, |editor, cx| {
                    editor.drag = None;
                    editor.pointer_selection = true;
                    editor.pick_number(event.position, cx);
                    editor.pick_contents(cx);
                    editor.click_checkbox(event, window, cx);
                    cx.emit(EditorEvent::PointerSelected);
                    cx.notify();
                });
            }
            if !phase.bubble() && matches!(editor.read(cx).drag, Some(Drag::Text(_))) {
                let inside = target.is_hovered_at(event.position, window);
                editor.update(cx, |editor, cx| {
                    editor.finish_text_drag(event, inside, window, cx)
                });
                cx.stop_propagation();
            }
            if !phase.bubble() {
                return;
            }
            if editor.read(cx).is_dragging_crop() {
                editor.update(cx, |editor, cx| {
                    editor.finish_crop(event.position, window, cx)
                });
                cx.stop_propagation();
            } else if editor.read(cx).figure_resize.is_some() {
                editor.update(cx, |editor, cx| {
                    editor.finish_figure_resize(event.position, window, cx)
                });
                cx.stop_propagation();
            } else if editor.read(cx).column_resize.is_some() {
                editor.update(cx, |editor, cx| {
                    editor.finish_column_resize(event.position, window, cx)
                });
                cx.stop_propagation();
            } else if editor.read(cx).column_drag.is_some() {
                editor.update(cx, |editor, cx| {
                    editor.finish_column_drag(event.position, window, cx)
                });
                cx.stop_propagation();
            } else if editor.read(cx).row_drag.is_some() {
                editor.update(cx, |editor, cx| {
                    editor.finish_row_drag(event.position, window, cx)
                });
                cx.stop_propagation();
            } else if editor.read(cx).drag.is_some() {
                editor.update(cx, |editor, _| editor.drag = None);
            }
        });
    }
}

#[cfg(test)]
mod tests;
