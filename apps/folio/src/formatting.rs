use folio_format::{
    BlockAlignment, RunningPages,
    commands::{self, BlockStyle, Case, Change, InlineStyle, LookChange, Selection},
};
use gpui_kit::*;

use crate::{
    commands::Command,
    documents::DocumentView,
    l10n::{key, tr},
};

impl Command {
    pub(crate) fn inline_style(self) -> Option<InlineStyle> {
        Some(match self {
            Self::Bold => InlineStyle::Bold,
            Self::Italic => InlineStyle::Italic,
            Self::Underline => InlineStyle::Underline,
            Self::Strike => InlineStyle::Strike,
            Self::Superscript => InlineStyle::Superscript,
            Self::Subscript => InlineStyle::Subscript,
            Self::Highlight => InlineStyle::Highlight,
            _ => return None,
        })
    }

    pub(crate) fn block_style(self) -> Option<BlockStyle> {
        Some(match self {
            Self::Normal => BlockStyle::Normal,
            Self::Heading1 => BlockStyle::Heading(1),
            Self::Heading2 => BlockStyle::Heading(2),
            Self::Heading3 => BlockStyle::Heading(3),
            Self::Quote => BlockStyle::Quote,
            _ => return None,
        })
    }

    fn case(self) -> Option<Case> {
        Some(match self {
            Self::ChangeCase => Case::Next,
            Self::SentenceCase => Case::Sentence,
            Self::LowerCase => Case::Lower,
            Self::UpperCase => Case::Upper,
            Self::WordsCase => Case::Words,
            _ => return None,
        })
    }

    pub(crate) fn list_kind(self) -> Option<BlockStyle> {
        match self {
            Self::BulletList => Some(BlockStyle::Bullet),
            Self::NumberedList => Some(BlockStyle::Clause),
            _ => None,
        }
    }
}

/// The format of a text that was copied, in any document.
struct CopiedFormat(commands::Format);
impl Global for CopiedFormat {}

impl DocumentView {
    pub(crate) fn format_selections(&self, cx: &App) -> Vec<Selection> {
        self.text_target().1.read(cx).formatting_selections()
    }

    pub(crate) fn format(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        if self.shows_slides() && self.format_thing(command, window, cx) {
            return;
        }
        if matches!(command, AlignLeft | AlignCenter | AlignRight)
            && !self.is_slides()
            && self.editor.read(cx).selected_figure().is_some()
        {
            let alignment = match command {
                AlignCenter => Some(BlockAlignment::Center),
                AlignRight => Some(BlockAlignment::Right),
                _ => None,
            };
            self.editor.update(cx, |editor, cx| {
                editor.align_figure(alignment, window, cx);
                editor.focus_handle(cx).focus(window, cx);
            });
            return;
        }
        let doc = self.text_target().0;
        let selections = self.format_selections(cx);
        let change = if let Some(style) = command.inline_style() {
            commands::toggle_inline(doc, &selections, style)
        } else if let Some(case) = command.case() {
            commands::change_case(doc, &selections, case)
        } else if let Some(kind) = command.list_kind() {
            commands::toggle_list(doc, &selections, kind)
        } else if let Some(style) = command.block_style() {
            commands::set_block(doc, &selections, style)
        } else {
            match command {
                AlignLeft => commands::set_alignment(doc, &selections, None),
                AlignCenter => {
                    commands::set_alignment(doc, &selections, Some(BlockAlignment::Center))
                }
                AlignRight => {
                    commands::set_alignment(doc, &selections, Some(BlockAlignment::Right))
                }
                Indent | Outdent => commands::indent(doc, &selections, command == Outdent),
                ClearFormatting => commands::clear_formatting(doc, &selections),
                NumberHeadings => commands::toggle_heading_numbers(doc, &selections),
                DesignHeader | DesignFooter | DesignLetterhead | DesignFirstFooter => {
                    let is_header = matches!(command, DesignHeader | DesignLetterhead);
                    let pages = match command {
                        DesignHeader | DesignFooter => RunningPages::All,
                        _ => RunningPages::First,
                    };
                    let line = match (pages, self.editor.read(cx).package_fields()) {
                        (RunningPages::All, Some(fields)) => {
                            let width = fields.page_setup(self.own_pages).page().text_width();
                            let name = if is_header { "header" } else { "footer" };
                            fields.running_source(name, width)
                        }
                        _ => String::new(),
                    };
                    commands::design_running(doc, is_header, pages, &line, selections[0])
                }
                InsertPageBreak | InsertHorizontalLine | InsertContents | InsertBox => {
                    let insert = match command {
                        InsertBox => commands::toggle_box,
                        InsertPageBreak => commands::insert_page_break,
                        InsertContents => commands::insert_contents,
                        _ => commands::insert_horizontal_line,
                    };
                    let mut change = insert(doc, selections[0]);
                    // The directive goes at the primary head. Keep other
                    // selections attached to their source as it is inserted.
                    change
                        .selections
                        .extend(selections.iter().skip(1).map(|selection| Selection {
                            anchor: relocate(&change.edits, selection.anchor, true),
                            head: relocate(&change.edits, selection.head, true),
                        }));
                    change
                }
                _ => return,
            }
        };
        self.apply_format_change(change, window, cx);
    }

    /// Make a table of the selected lines, or lines of the table at the caret.
    pub(crate) fn convert_table(
        &mut self,
        to_table: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_document() {
            return;
        }
        let selection = self.format_selections(cx)[0];
        let doc = &self.syntax.document;
        let change = match to_table {
            true => commands::text_to_table(doc, selection),
            false => folio_format::table::tables(doc)
                .find(|table| {
                    let span = table.span();
                    span.start <= selection.head && selection.head <= span.end
                })
                .map(|table| commands::table_to_text(doc, table)),
        };
        let Some(change) = change else {
            self.notice = Some(tr(match to_table {
                true => key("text-to-table-lines"),
                false => key("table-to-text-caret"),
            }));
            cx.notify();
            return;
        };
        self.apply_format_change(change, window, cx);
    }

    /// Copy the format of what is selected, and give it to something else: at once, or to
    /// what the pointer selects next.
    pub(crate) fn run_look(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.brush && command == Command::PaintLook {
            return self.put_brush_down(cx);
        }
        let is_text = !self.shows_slides() || self.slides_writing().is_some();
        if command != Command::PasteLook {
            if is_text {
                let selection = self.format_selections(cx)[0];
                let format = commands::copy_format(self.text_target().0, selection);
                cx.set_global(CopiedFormat(format));
            } else {
                self.copy_look_of_thing(cx);
            }
            self.brush = command == Command::PaintLook;
            cx.notify();
        } else if !is_text {
            self.paste_look_on_things(window, cx);
        } else if let Some(CopiedFormat(format)) = cx.try_global() {
            let selections = self.format_selections(cx);
            let change = commands::paste_format(self.text_target().0, &selections, format);
            self.apply_format_change(change, window, cx);
        }
    }

    /// The pointer selected something, which gets the format if the brush is in the hand.
    pub(crate) fn paint_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.brush {
            self.run_look(Command::PasteLook, window, cx);
            self.put_brush_down(cx);
        }
    }

    pub(crate) fn put_brush_down(&mut self, cx: &mut Context<Self>) {
        self.brush = false;
        cx.notify();
    }

    /// Give the selected text a colour, a font or a size, or take it away.
    pub(crate) fn set_look(
        &mut self,
        change: LookChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shows_slides() && self.look_of_thing(change, window, cx) {
            return;
        }
        let selections = self.format_selections(cx);
        let change = commands::set_look(self.text_target().0, &selections, change);
        self.apply_format_change(change, window, cx);
    }

    pub(crate) fn insert_link(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selections = self.format_selections(cx);
        let mut change = commands::insert_link(self.text_target().0, selections[0], target);
        if change.edits.is_empty() {
            return false;
        }
        change
            .selections
            .extend(selections.iter().skip(1).map(|selection| Selection {
                anchor: relocate(&change.edits, selection.anchor, true),
                head: relocate(&change.edits, selection.head, true),
            }));
        self.apply_format_change(change, window, cx);
        true
    }

    /// Where the link at the caret goes, outside of the folio.
    pub(crate) fn address(&self, cx: &App) -> Option<String> {
        let editor = self.text_target().1.read(cx);
        editor.address_at(self.format_selections(cx)[0].head)
    }

    /// The address of the link at the caret, if it is written beside its text.
    pub(crate) fn link_to_change(&self, cx: &App) -> Option<String> {
        let at = self.format_selections(cx)[0].head;
        commands::link_at(self.text_target().0, at)?;
        self.address(cx)
    }

    /// Gives the link at the caret another address, or leaves only its text.
    pub(crate) fn change_link(
        &mut self,
        target: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = self.format_selections(cx)[0];
        let change = commands::set_link(self.text_target().0, selection, target);
        let is_changed = !change.edits.is_empty();
        if is_changed {
            self.apply_format_change(change, window, cx);
        }
        is_changed
    }

    /// Make the clause at the caret start counting at `start`, or continue the
    /// count with `None`.
    pub(crate) fn set_start(
        &mut self,
        start: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selections = self.format_selections(cx);
        let change = commands::set_start(&self.syntax.document, &selections, start);
        self.apply_format_change(change, window, cx);
    }

    pub(crate) fn apply_format_change(&self, change: Change, window: &mut Window, cx: &mut App) {
        self.text_target().1.update(cx, |editor, cx| {
            editor.apply_format_change(change, window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
    }
}

pub(crate) fn relocate(
    edits: &[(std::ops::Range<usize>, String)],
    at: usize,
    right: bool,
) -> usize {
    let (mut old, mut new) = (0, 0);
    for (range, text) in edits {
        if at < range.start || (at == range.start && !right) {
            break;
        }
        new += range.start - old;
        if at < range.end {
            return new + if right { text.len() } else { 0 };
        }
        new += text.len();
        old = range.end;
    }
    new + at - old
}
