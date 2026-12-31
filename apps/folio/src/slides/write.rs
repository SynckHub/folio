//! Writing on the slide. A small editor stands where the text is, and what it says goes into
//! the presentation at once: all of it is one step to undo.

use std::ops::Range;

use folio_editor::{
    BoxStyle, Editor, EditorAppearance, EditorEvent, PageStyle, Selection,
    command::{Enter, Outdent, PasteAndMatchStyle, SoftEnter, Tab},
};
use folio_format::{Document, parse, parse_note, table};
use folio_print::PlacedText;
use gpui_kit::{prelude::*, *};
use slide_format::{Deck, Id, Kind, Slide};

use super::cells::Cells;

use crate::{
    document_view::{DocumentView, options_on_slide, spelling_options},
    l10n::tr,
};

/// Where the caret starts.
#[derive(Clone, Copy, Debug)]
pub(super) enum Caret {
    All,
    End,
    /// A place in the text of the thing.
    At(usize),
}

#[derive(Clone, Debug)]
pub(super) struct Cell {
    pub row: usize,
    pub column: usize,
    /// Where it is in the text of the table.
    pub place: Range<usize>,
}

pub(super) struct Writing {
    pub id: Id,
    pub cell: Option<Cell>,
    pub editor: Entity<Editor>,
    pub syntax: Document,
    /// The step to undo is there already, and the next words are a part of it.
    pub is_written: bool,
    _subscription: Subscription,
}

/// The text to write in, for a cell of a table.
pub(super) fn words_of_cell(rows: &str, place: &Range<usize>) -> String {
    let document = parse(rows);
    let mut cells = table::tables(&document)
        .flat_map(table::grid)
        .flatten()
        .map(|cell| cell.node);
    let cell = cells.find(|cell| table::cell_content(*cell) == *place);
    cell.map_or_else(String::new, table::cell_lines)
}

impl DocumentView {
    /// The text that somebody writes in: one on a slide, or what to say to it.
    pub(crate) fn slides_writing(&self) -> Option<(&Document, &Entity<Editor>)> {
        let slides = self.slides.as_ref()?;
        match &slides.writing {
            Some(writing) => Some((&writing.syntax, &writing.editor)),
            None => slides.notes.as_ref()?.writing(),
        }
    }

    /// Opens the text of a thing, or of a cell of a table. `false` if it has none.
    pub(super) fn write_in(
        &mut self,
        id: Id,
        cell: Option<(usize, usize)>,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.finish_writing(window, cx);
        self.lay_out(cx);
        let Some(slides) = &mut self.slides else {
            return false;
        };
        let Some(thing) = slides.current().and_then(|slide| slide.thing(id)) else {
            return false;
        };
        let text = thing.lines.join("\n");
        let (words, cell) = if thing.kind == Kind::Table {
            let Some(placed) = slides
                .shown()
                .and_then(|shown| shown.layout.get(id))
                .and_then(|placed| {
                    let mut cells = placed.cells.iter();
                    match cell {
                        Some(at) => cells.find(|cell| (cell.row, cell.column) == at),
                        None => cells.next(),
                    }
                })
            else {
                return false;
            };
            let cell = Cell {
                row: placed.row,
                column: placed.column,
                place: placed.source.clone(),
            };
            (words_of_cell(&text, &cell.place), Some(cell))
        } else if thing.kind.is_text() {
            (text.clone(), None)
        } else {
            return false;
        };
        let end = words.len();
        let selection = match caret {
            Caret::All => Selection {
                anchor: 0,
                head: end,
            },
            Caret::End => Selection::caret(end),
            Caret::At(at) => {
                let at = match &cell {
                    // A new line is shorter here than in the row.
                    Some(cell) => {
                        let before = text.get(cell.place.start..at).unwrap_or_default();
                        before.replace(" \\ ", "\n").len()
                    }
                    None => at,
                };
                let mut at = at.min(end);
                while !words.is_char_boundary(at) {
                    at -= 1;
                }
                Selection::caret(at)
            }
        };
        slides.chosen = vec![id];
        slides.cells = cell
            .as_ref()
            .map(|cell| Cells::one((cell.row, cell.column)));
        slides.hover = None;
        let is_cell = cell.is_some();
        let main = self.editor.read(cx);
        let fields = main.package_fields().cloned();
        let resources = main.resources();
        let folio = self.folio_path();
        let is_fixed = !self.may_write();
        let editor = cx.new(|cx| {
            let mut editor = if is_cell {
                Editor::footnote(&words, cx)
            } else {
                Editor::from_bytes(words.as_bytes(), cx).expect("text")
            };
            editor.set_whole();
            // The first words can come before it is drawn, and go between the marks.
            editor.set_formatted(Some(options_on_slide(false)), cx);
            editor.set_fixed(is_fixed);
            editor.set_accessible_names(tr("slides-slide"), tr("slides-slide"));
            editor.set_missing_reference_label(crate::diagnostics::missing_reference);
            editor.set_clipboard_folio(folio);
            editor.set_resources(resources, cx);
            editor.set_package_fields(fields, cx);
            editor.set_selections(vec![selection], window, cx);
            editor.focus_handle(cx).focus(window, cx);
            editor
        });
        let subscription =
            cx.subscribe_in(
                &editor,
                window,
                |view, editor, event, window, cx| match event {
                    // What others wrote is in the presentation.
                    EditorEvent::Edited {
                        is_received: false, ..
                    } => {
                        view.write_back(window, cx);
                    }
                    EditorEvent::SelectionChanged => cx.notify(),
                    EditorEvent::PointerSelected => view.paint_look(window, cx),
                    // A picture is a thing by itself.
                    EditorEvent::PasteFolio(paste) if !paste.pictures().is_empty() => {
                        window.dispatch_action(Box::new(PasteAndMatchStyle), cx);
                    }
                    EditorEvent::PasteFolio(paste) => editor.update(cx, |editor, cx| {
                        editor.finish_folio_paste(
                            paste,
                            Default::default(),
                            &Default::default(),
                            window,
                            cx,
                        );
                    }),
                    _ => {}
                },
            );
        let read = if is_cell { parse_note } else { parse };
        if let Some(slides) = &mut self.slides {
            slides.writing = Some(Writing {
                id,
                cell,
                editor,
                syntax: read(&words),
                is_written: false,
                _subscription: subscription,
            });
        }
        cx.notify();
        true
    }

    /// What is written now belongs to the step that made the thing.
    pub(super) fn writes_on(&mut self) {
        if let Some(writing) = self.slides.as_mut().and_then(|it| it.writing.as_mut()) {
            writing.is_written = true;
        }
    }

    /// Writes over what is selected in the open text.
    pub(super) fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(writing) = self
            .slides
            .as_ref()
            .and_then(|slides| slides.writing.as_ref())
        {
            let editor = writing.editor.clone();
            editor.update(cx, |editor, cx| editor.insert(text, window, cx));
        }
    }

    /// Whether these words are a step to undo.
    fn write_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(slides) = &mut self.slides else {
            return false;
        };
        let index = slides.slide;
        let Some(writing) = &mut slides.writing else {
            return false;
        };
        let words = writing.editor.read(cx).snapshot().text();
        let id = writing.id;
        let continues = writing.is_written;
        let mut cell = writing.cell.clone();
        writing.syntax = match cell {
            Some(_) => parse_note(&words),
            None => parse(&words),
        };
        let change = |deck: &mut Deck| {
            let place = cell.as_mut().map(|cell| &mut cell.place);
            let slide = deck.slide_mut(index);
            slide.is_some_and(|slide| write_words(slide, id, place, words))
        };
        let is_changed = self.change_deck(continues, change, window, cx);
        let Some(slides) = &mut self.slides else {
            return false;
        };
        if let Some(writing) = &mut slides.writing {
            writing.cell = cell;
            writing.is_written |= is_changed;
        }
        let is_there = slides
            .current()
            .is_some_and(|slide| slide.thing(id).is_some());
        if !is_there {
            self.finish_writing(window, cx);
        }
        cx.notify();
        continues || is_changed
    }

    /// Closes the text that somebody writes in. If nothing is left in it, the thing goes.
    pub(crate) fn finish_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        if let Some(notes) = &mut slides.notes {
            notes.leave();
        }
        let Some(writing) = slides.writing.take() else {
            return;
        };
        if writing.editor.focus_handle(cx).is_focused(window) {
            slides.focus.focus(window, cx);
        }
        let index = slides.slide;
        let id = writing.id;
        let is_left_empty = writing.is_written
            && slides
                .current()
                .and_then(|slide| slide.thing(id))
                .is_some_and(|thing| {
                    let is_empty = thing.lines.iter().all(|line| line.trim().is_empty());
                    let stays = matches!(thing.kind, Kind::Title | Kind::Subtitle | Kind::Table);
                    is_empty && !stays && thing.shape().is_none()
                });
        if is_left_empty {
            slides.choose(None);
            let change =
                |deck: &mut Deck| deck.slide_mut(index).is_some_and(|slide| slide.remove(id));
            self.change_deck(true, change, window, cx);
        }
        cx.notify();
    }

    /// Undoes what was written since the text was opened. When there is nothing of that, it is
    /// closed, and what goes is the step before.
    pub(crate) fn undo_writing(
        &mut self,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.slides_writing().map(|(_, editor)| editor.clone()) else {
            if self.is_shared() && self.is_slides() {
                self.undo_step(redo, window, cx);
                return true;
            }
            return false;
        };
        let mut step = |redo: bool, cx: &mut Context<Self>| {
            editor.update(cx, |editor, cx| {
                let was = editor.snapshot().text();
                editor.undo_or_redo(redo, window, cx);
                editor.snapshot().text() != was
            })
        };
        if step(redo, cx) || redo {
            return true;
        }
        // All that was written is one step of the presentation. It goes with its words, so that
        // they come back when it is done again.
        while step(true, cx) {}
        let text = |view: &Self, cx: &App| view.editor.read(cx).snapshot().text();
        let was = text(self, cx);
        let is_note = self.slides.as_ref().is_some_and(|it| it.writing.is_none());
        let is_written = match is_note {
            true => self.write_notes(window, cx),
            false => self.write_back(window, cx),
        };
        self.finish_writing(window, cx);
        self.undo_slides(false, window, cx);
        if is_written && text(self, cx) == was {
            self.undo_slides(false, window, cx);
        }
        true
    }

    /// Undoes the last step of the presentation, or does it again.
    fn undo_slides(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_shared() {
            return self.undo_step(redo, window, cx);
        }
        self.editor.update(cx, |editor, cx| {
            editor.undo_or_redo(redo, window, cx);
        });
    }

    /// Goes from one cell to another. After the last one, it ends.
    fn next_cell(&mut self, by: Next, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &self.slides else {
            return;
        };
        let Some((id, cell)) = slides
            .writing
            .as_ref()
            .and_then(|writing| Some((writing.id, writing.cell.clone()?)))
        else {
            return;
        };
        let cells = slides
            .shown()
            .and_then(|shown| shown.layout.get(id))
            .map_or(&[][..], |placed| &placed.cells);
        let at = cells
            .iter()
            .position(|placed| (placed.row, placed.column) == (cell.row, cell.column));
        let next = match by {
            Next::Right => at.and_then(|at| cells.get(at + 1)),
            Next::Left => at.and_then(|at| at.checked_sub(1)).map(|at| &cells[at]),
            Next::Down => cells
                .iter()
                .find(|placed| placed.row > cell.row && placed.column == cell.column),
        };
        match next.map(|next| (next.row, next.column)) {
            Some(next) => {
                self.write_in(id, Some(next), Caret::All, window, cx);
            }
            None => self.finish_writing(window, cx),
        }
    }

    pub(super) fn render_writing(
        &mut self,
        room: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let slides = self.slides.as_ref()?;
        let writing = slides.writing.as_ref()?;
        let placed = slides.shown()?.layout.get(writing.id)?;
        let mut text = placed.text?;
        let is_line = slides
            .current()
            .and_then(|slide| slide.thing(writing.id))
            .is_some_and(|thing| matches!(thing.kind, Kind::Title | Kind::Subtitle));
        let is_cell = writing.cell.is_some();
        if let Some(cell) = &writing.cell {
            let at = (cell.row, cell.column);
            let mut cells = placed.cells.iter();
            let cell = cells.find(|cell| (cell.row, cell.column) == at)?;
            text = PlacedText {
                rect: cell.inner,
                ink: cell.ink,
                bold: cell.is_header,
                alignment: cell.alignment,
                ..text
            };
        }
        let sheet = slides.sheet(slides.slide);
        let (zoom, bounds) = (sheet.zoom, sheet.on_screen(text.rect));
        // A line breaks where the slide breaks it, and not a hair before.
        let width = bounds.size.width + shell::metrics::SEPARATOR;
        let color = |[r, g, b]: [u8; 3]| -> Hsla { rgb(u32::from_be_bytes([0, r, g, b])).into() };
        let ink = color(text.ink);
        let editor = writing.editor.clone();
        let family = text.style.font.family();
        let size = px(text.style.size * zoom);
        let line_height = px(folio_print::line_height(text.style) * zoom);
        let fields = self.editor.read(cx).package_fields().cloned();
        let look = TextStyleRefinement {
            font_family: Some(family.into()),
            font_size: Some(size.into()),
            line_height: Some(line_height.into()),
            color: Some(ink),
            ..Default::default()
        };
        let height = window.with_text_style(Some(look), |window| {
            editor.update(cx, |editor, cx| {
                editor.set_appearance(
                    EditorAppearance {
                        line_numbers: false,
                        page: Some(PageStyle {
                            margin: Pixels::ZERO,
                            desk: Pixels::ZERO,
                            text_inset: Pixels::ZERO,
                            radius: Pixels::ZERO,
                            background: transparent_black(),
                            trailing: false,
                        }),
                        boxed: Some(BoxStyle {
                            alignment: text.alignment,
                            bold: text.bold,
                            lead: text.lead.map(|(times, ink)| (times, color(ink))),
                            paragraph_spacing: px(text.style.paragraph_spacing * zoom),
                        }),
                        ..EditorAppearance::default()
                    },
                    cx,
                );
                editor.set_spelling(spelling_options(cx), cx);
                editor.set_smart_typing(
                    cx.global::<crate::preferences::Settings>()
                        .editor
                        .smart_typing,
                );
                editor.set_formatted(Some(options_on_slide(ink.l > 0.7)), cx);
                editor.set_package_fields(fields, cx);
                editor.height_in(width, window)
            })
        });
        // The words of a cell are in the middle of its height.
        let above = if is_cell {
            ((bounds.size.height - height) / 2.).max(Pixels::ZERO)
        } else {
            Pixels::ZERO
        };
        let shown = div()
            .id("slide-writing")
            .absolute()
            .left(bounds.left() - room.left())
            .top(bounds.top() - room.top() + above)
            .w(width)
            .h(height.max(line_height))
            .font_family(family)
            .text_size(size)
            .line_height(line_height)
            .text_color(ink)
            .occlude()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    view.finish_writing(window, cx);
                }
            }))
            .when(is_line, |shown| {
                shown.capture_action(cx.listener(|view, _: &Enter, window, cx| {
                    cx.stop_propagation();
                    view.finish_writing(window, cx);
                }))
            })
            .when(is_cell, |shown| {
                shown
                    .capture_action(cx.listener(|view, _: &Enter, window, cx| {
                        cx.stop_propagation();
                        view.next_cell(Next::Down, window, cx);
                    }))
                    .capture_action(cx.listener(|view, _: &SoftEnter, window, cx| {
                        cx.stop_propagation();
                        view.type_text("\n", window, cx);
                    }))
                    .capture_action(cx.listener(|view, _: &Tab, window, cx| {
                        cx.stop_propagation();
                        view.next_cell(Next::Right, window, cx);
                    }))
                    .capture_action(cx.listener(|view, _: &Outdent, window, cx| {
                        cx.stop_propagation();
                        view.next_cell(Next::Left, window, cx);
                    }))
            })
            .child(editor);
        Some(shown.into_any_element())
    }
}

#[derive(Clone, Copy)]
enum Next {
    Left,
    Right,
    Down,
}

/// Writes a text of a slide, or the cell in a `place` of a table.
pub(super) fn write_words(
    slide: &mut Slide,
    id: Id,
    place: Option<&mut Range<usize>>,
    words: String,
) -> bool {
    let Some(thing) = slide.thing(id) else {
        return false;
    };
    let lines = match place {
        Some(place) => {
            let mut rows = thing.lines.join("\n");
            put_in_cell(&mut rows, place, &words);
            rows
        }
        None if words.trim().is_empty() => String::new(),
        None => words,
    };
    let lines = match lines.is_empty() {
        true => Vec::new(),
        false => lines.split('\n').map(str::to_owned).collect(),
    };
    slide.write(id, lines)
}

/// Writes the words of a cell into the rows of its table.
fn put_in_cell(rows: &mut String, place: &mut Range<usize>, words: &str) {
    let source = table::from_cell_lines(words);
    // An empty cell can have several spaces between its bars, or none.
    if place.start == place.end {
        let start = rows[..place.start].trim_end_matches(' ').len();
        let after = &rows[place.end..];
        let end = place.end + after.len() - after.trim_start_matches(' ').len();
        rows.replace_range(start..end, "  ");
        *place = start + 1..start + 1;
    }
    if !rows[..place.start].ends_with(' ') {
        rows.insert(place.start, ' ');
        *place = place.start + 1..place.end + 1;
    }
    if !rows[place.end..].starts_with(' ') {
        rows.insert(place.end, ' ');
    }
    rows.replace_range(place.clone(), &source);
    place.end = place.start + source.len();
}

#[cfg(test)]
mod tests {
    use folio_format::{parse, table};

    use super::{put_in_cell, words_of_cell};

    #[test]
    fn a_cell_takes_what_was_written_and_nothing_else_changes() {
        let mut rows =
            "|= Buyer |=Price|\n| Alder |  |\n| Beech \\ Ltd | 3 {align=right} |".to_owned();
        let cells = |rows: &str| -> Vec<_> {
            let document = parse(rows);
            let grids = table::tables(&document).flat_map(table::grid).flatten();
            grids.map(|cell| table::cell_content(cell.node)).collect()
        };
        let places = cells(&rows);
        assert_eq!(words_of_cell(&rows, &places[4]), "Beech\nLtd");
        for (index, words) in [(5, "4.1"), (4, "Beech\n& Co"), (3, "2 | 3"), (1, "Offer")] {
            let mut place = places[index].clone();
            put_in_cell(&mut rows, &mut place, "?");
            put_in_cell(&mut rows, &mut place, words);
            assert_eq!(cells(&rows)[index], place, "{rows}");
            assert_eq!(words_of_cell(&rows, &place).replace("\\|", "|"), words);
        }
        assert_eq!(
            rows,
            "|= Buyer |= Offer |\n| Alder | 2 \\| 3 |\n| Beech \\ & Co | 4.1 {align=right} |"
        );
    }
}
