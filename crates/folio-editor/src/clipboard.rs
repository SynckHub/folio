mod html_export;
mod markdown_import;

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{HashMap, HashSet},
    ffi::OsString,
    ops::Range,
    path::{Path, PathBuf},
};

use crate::buffer::{Point, normalize_newlines};
use folio_format::{
    Document, Kind, Node,
    clipboard::{self, Imported, PastedPicture},
    commands::order_marks,
    parse,
};
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::{
    EditKind, Editor, EditorEvent, Selection, TableCommand, TableRefusal, projection::Projection,
    table::CellInput,
};

#[derive(Deserialize, Serialize)]
struct FolioCopy {
    folio_text: CopyData,
}

#[derive(Deserialize, Serialize)]
struct CopyData {
    fragments: Vec<Fragment>,
    folio: Option<OsString>,
    pending_cut: bool,
}

#[derive(Deserialize, Serialize)]
struct Fragment {
    source: String,
    whole_line: bool,
}

pub(super) struct CopyRange {
    priority: usize,
    range: Range<usize>,
    whole_line: bool,
}

type Edits = Vec<(Range<usize>, String)>;

struct Paste {
    selections: Vec<Selection>,
    // Source order for editing, with the original priority for the resulting carets.
    replacements: Vec<(usize, Range<usize>, String)>,
}

/// A Folio text paste routed through the workspace for package assets and anchors.
pub struct FolioPaste {
    source: String,
    clipboard: Option<ClipboardItem>,
    origin: Option<OsString>,
    pictures: Vec<PastedPicture>,
    paste: Paste,
}

/// Supplies a picture from clipboard representations GPUI does not read as images.
pub struct ClipboardPictureFallback(pub fn(Option<&str>) -> Option<ClipboardEntry>);

impl Global for ClipboardPictureFallback {}

/// Supplies native rich representations missing from GPUI's clipboard item.
pub struct ClipboardRichText(pub fn() -> Option<RichText>);

impl Global for ClipboardRichText {}

/// Adds the HTML of a copy to the clipboard, beside the text GPUI wrote.
pub struct ClipboardHtml(pub fn(&str));

impl Global for ClipboardHtml {}

/// The HTML of the last cut. Its first paste writes the clipboard again.
struct CutHtml(String);

impl Global for CutHtml {}

pub enum RichText {
    Html {
        fragment: String,
        context: Option<String>,
        source_url: Option<String>,
    },
    Rtf(Vec<u8>),
}

impl RichText {
    pub fn html(fragment: impl Into<String>) -> Self {
        Self::Html {
            fragment: fragment.into(),
            context: None,
            source_url: None,
        }
    }
}

enum PasteSelection {
    Carets,
    Inserted,
}

impl Editor {
    pub fn set_clipboard_folio(&mut self, folio: Option<PathBuf>) {
        self.clipboard_folio = folio;
    }

    pub(crate) fn copy_or_cut(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.document.break_typing();
        let column = self
            .document
            .column_selection()
            .and_then(|_| self.table_selection_spans());
        let selecting_column = column.is_some();
        let copied = self.copy_ranges(column);
        let (strings, fragments): (Vec<_>, Vec<_>) = self
            .copy_fragments(&copied)
            .map(|(range, fragment)| {
                let visible = if selecting_column {
                    let projection = self.projection.as_ref().unwrap().borrow();
                    let cell = projection.cell_at(range.start, false).unwrap();
                    let written = cell.segments.iter().filter(|part| !part.is_inlay());
                    written
                        .map(|part| &cell.text[part.display.clone()])
                        .collect()
                } else if self.formatted.is_some() {
                    self.copy_visible(range.clone())
                } else {
                    fragment.source.clone()
                };
                (visible, fragment)
            })
            .unzip();
        let html = self.projection.as_ref().map(|projection| {
            let ranges: Vec<_> = copied.iter().map(|copy| copy.range.clone()).collect();
            html_export::page(&projection.borrow(), &self.figures, &ranges)
        });
        let before = self.snapshot().generation();
        let handled = cut
            && if let Some(target) = self.table_context() {
                if self.table_selection_spans().is_some() {
                    self.delete_in_table(false, false, window, cx)
                } else if self.selections().len() == 1 && self.document.primary().range().is_empty()
                {
                    if target.allows(TableCommand::DeleteRow) {
                        self.run_table_command(TableCommand::DeleteRow, window, cx);
                    } else {
                        cx.emit(EditorEvent::TableRefused(TableRefusal::Boundaries));
                    }
                    true
                } else {
                    self.replace_in_table(
                        self.selections(),
                        "",
                        CellInput::Typed,
                        EditKind::Command,
                        window,
                        cx,
                    )
                }
            } else {
                false
            };
        let data = FolioCopy {
            folio_text: CopyData {
                fragments,
                folio: self
                    .clipboard_folio
                    .as_ref()
                    .map(|path| path.as_os_str().to_owned()),
                pending_cut: cut && (!handled || self.snapshot().generation() != before),
            },
        };
        cx.write_to_clipboard(ClipboardItem::new_string_with_json_metadata(
            strings.join("\n"),
            data,
        ));
        if let Some(html) = html {
            write_html(&html, cx);
            if cut {
                cx.set_global(CutHtml(html));
            }
        }

        if cut
            && !handled
            && self.projection_without_marks().is_some()
            && !copied.iter().any(|copy| copy.whole_line)
        {
            // As Delete does, with the marks that nothing is left of.
            self.replace_visible(self.selections(), "", EditKind::Clipboard, window, cx);
        } else if cut && !handled {
            let mut paste = Paste {
                selections: self.selections(),
                replacements: copied
                    .iter()
                    .map(|copy| (copy.priority, self.cut_range(copy), String::new()))
                    .collect(),
            };
            paste.merge_deletions();
            self.apply_paste(paste, PasteSelection::Carets, window, cx);
        }
    }

    pub(super) fn copy_ranges(&self, column: Option<Vec<Range<usize>>>) -> Vec<CopyRange> {
        let selections: Vec<_> = if let Some(spans) = column {
            spans.into_iter().map(|range| (range, false)).collect()
        } else {
            self.selections()
                .into_iter()
                .map(|selection| {
                    if selection.range().is_empty() {
                        (self.clipboard_line(selection.head), true)
                    } else {
                        (selection.range(), false)
                    }
                })
                .collect()
        };
        let mut selections: Vec<_> = selections.into_iter().enumerate().collect();
        selections.sort_unstable_by_key(|(_, (range, _))| (range.start, range.end));
        let mut copied: Vec<CopyRange> = Vec::new();
        for (priority, (range, whole_line)) in selections {
            if let Some(previous) = copied.last_mut()
                && (range.start < previous.range.end || range.start == previous.range.start)
            {
                previous.priority = previous.priority.min(priority);
                previous.whole_line = (previous.whole_line && range.end <= previous.range.end)
                    || (whole_line && range.start == previous.range.start);
                previous.range.end = previous.range.end.max(range.end);
            } else {
                copied.push(CopyRange {
                    priority,
                    range,
                    whole_line,
                });
            }
        }
        copied
    }

    fn copy_fragments<'a>(
        &'a self,
        copied: &'a [CopyRange],
    ) -> impl Iterator<Item = (&'a Range<usize>, Fragment)> {
        let mut priority: Vec<_> = copied.iter().collect();
        priority.sort_unstable_by_key(|copy| copy.priority);
        priority.into_iter().map(move |copy| {
            (
                &copy.range,
                Fragment {
                    source: self.source_to_copy(&copy.range),
                    whole_line: copy.whole_line,
                },
            )
        })
    }

    fn source_to_copy(&self, range: &Range<usize>) -> String {
        let source = |range| self.document.source_for_range(range);
        match self.projection_without_marks() {
            Some(projection) => {
                crate::formatted_edit::whole_marks(&projection.borrow(), range, source)
            }
            None => source(range.clone()),
        }
    }

    /// That of Rich Text, unless it shows the marks.
    fn projection_without_marks(&self) -> Option<&RefCell<Projection>> {
        let options = self.formatted.as_ref()?;
        self.projection
            .as_ref()
            .filter(|_| !options.show_markup)
            .map(|projection| &**projection)
    }

    fn cut_range(&self, copy: &CopyRange) -> Range<usize> {
        let mut range = copy.range.clone();
        // A final unterminated row owns the separator before it for Cut.
        if copy.whole_line
            && range.end == self.snapshot().len()
            && range.start > 0
            && self.clipboard_line(range.start).end == range.end
            && self.snapshot().offset_to_point(range.end).column != 0
        {
            range.start -= 1;
        }
        range
    }

    fn clipboard_line(&self, at: usize) -> Range<usize> {
        let buffer = self.snapshot();
        let row = buffer.offset_to_point(at).row;
        let start = buffer.point_to_offset(Point::new(row, 0));
        let end = (start + buffer.line_len(row) as usize + 1).min(buffer.len());
        start..end
    }

    fn copy_visible(&self, selection: Range<usize>) -> String {
        copy_visible(&self.projection.as_ref().unwrap().borrow(), selection)
    }

    pub(crate) fn paste_clipboard(
        &mut self,
        item: Option<ClipboardItem>,
        match_style: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = item.unwrap_or_else(|| ClipboardItem {
            entries: Vec::new(),
        });
        let copy = folio_copy(&item);
        if !match_style
            && item.entries().iter().any(|entry| match entry {
                ClipboardEntry::Image(_) => true,
                ClipboardEntry::ExternalPaths(paths) => !paths.paths().is_empty(),
                ClipboardEntry::String(_) => false,
            })
        {
            self.document.break_typing();
            cx.emit(EditorEvent::PasteAssets(item));
            return;
        }
        if !match_style
            && copy.is_none()
            && let Some(fallback) = cx.try_global::<ClipboardPictureFallback>()
        {
            let text = match item.entries() {
                [ClipboardEntry::String(string)] => Some(string.text().as_str()),
                _ => None,
            };
            if let Some(picture) = (fallback.0)(text) {
                self.document.break_typing();
                cx.emit(EditorEvent::PasteAssets(ClipboardItem {
                    entries: vec![picture],
                }));
                return;
            }
        }
        let selections = self.selections();
        let in_table = self.table_context().is_some();
        let rich_import =
            self.formatted.is_some() && !match_style && !in_table && selections.len() == 1;
        // ClipboardItem::text conflates an empty string entry with no text.
        // A figure can carry source metadata and an empty visible string.
        let mut text = match copy.as_ref() {
            Some((string, _)) => Some(Cow::Borrowed(string.text().as_str())),
            None => item.text().map(Cow::Owned),
        };
        let rich = (copy.is_none() && (rich_import || text.is_none()))
            .then(|| (cx.try_global::<ClipboardRichText>()?.0)())
            .flatten();
        let offered_rich = rich.is_some();
        let native = match rich {
            Some(RichText::Html {
                fragment,
                context,
                source_url,
            }) => clipboard::import_html_fragment(
                &fragment,
                context.as_deref(),
                source_url.as_deref(),
            ),
            Some(RichText::Rtf(bytes)) => clipboard::import_rtf(&bytes),
            None => None,
        };
        if !rich_import && text.is_none() {
            text = native
                .as_ref()
                .map(|imported| Cow::Owned(literal_import(imported)));
        }
        let identical = !match_style
            && copy.as_ref().is_some_and(|(_, data)| {
                data.fragments.len() == selections.len()
                    && data
                        .fragments
                        .iter()
                        .zip(&selections)
                        .all(|(fragment, selection)| {
                            !selection.range().is_empty()
                                && fragment.source == self.source_to_copy(&selection.range())
                        })
            });
        if !identical && in_table {
            let source = !match_style && copy.is_some();
            let value = if let Some((_, data)) = copy.as_ref().filter(|_| source) {
                Some(Cow::Owned(
                    data.fragments
                        .iter()
                        .map(|fragment| fragment.source.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ))
            } else {
                text.as_deref().map(Cow::Borrowed)
            };
            if let Some(value) = value {
                let kind = if source {
                    CellInput::FolioSource
                } else {
                    CellInput::LiteralPaste
                };
                if self.replace_in_table(selections, &value, kind, EditKind::Clipboard, window, cx)
                {
                    consume_cut(&item, cx);
                    return;
                }
            }
        }
        self.document.break_typing();
        if !match_style && let Some((_, data)) = copy {
            let mut paste = self.plan_paste(self.paste_selections(), "", Some(&data), false);
            if identical {
                for (_, range, text) in &mut paste.replacements {
                    *text = self.snapshot().text()[range.clone()].to_owned();
                }
            }
            self.start_line_after_divider(&mut paste);
            self.submit_folio_paste(paste, Some(item), data.folio, window, cx);
            return;
        }
        let imported = if rich_import {
            if offered_rich {
                native
            } else {
                text.as_ref()
                    .and_then(|text| markdown_import::import(&normalize(text, false)))
            }
        } else {
            None
        };
        if imported.is_none() && text.is_none() {
            return;
        }
        let mut paste = match &imported {
            Some(imported) => self.plan_paste(self.paste_selections(), &imported.text, None, false),
            None => self.plan_paste(
                self.paste_selections(),
                text.as_deref().unwrap_or_default(),
                None,
                self.formatted.is_some(),
            ),
        };
        if self.formatted.is_some() {
            let lead = self.start_line_after_divider(&mut paste);
            let moved = |text: &str, offset: usize| {
                let lines = 1 + text[..offset].matches('\n').count();
                offset + lead.map_or(0, |indent| 1 + indent * lines)
            };
            let syntax: Vec<_> = imported
                .iter()
                .flat_map(|imported| imported.syntax.iter().map(|at| moved(&imported.text, *at)))
                .collect();
            let source = self.snapshot().text();
            escape_foreign(&source, &mut paste, false, &syntax);
            if imported.is_some() {
                order_pasted_marks(&source, &mut paste);
                self.continue_first_clause(&source, &mut paste);
            }
            let pictures = imported.map_or(Vec::new(), |imported| imported.pictures);
            if !pictures.is_empty() {
                cx.emit(EditorEvent::PasteFolio(FolioPaste {
                    source,
                    clipboard: Some(item),
                    origin: None,
                    pictures,
                    paste,
                }));
                return;
            }
        }
        self.apply_paste(paste, PasteSelection::Carets, window, cx);
        consume_cut(&item, cx);
    }

    /// A list that starts at one needs no start value where no clause comes
    /// before it.
    fn continue_first_clause(&self, source: &str, paste: &mut Paste) {
        let counter = self.projection.as_ref().unwrap().borrow().clause_counter();
        if !counter.is_new() {
            return;
        }
        let (candidate, ranges) = paste.candidate(source);
        let document = parse(&candidate);
        let Some(clause) = document.clauses().next() else {
            return;
        };
        if clause.start == Some(1)
            && let Some(attributes) = child(clause.node, Kind::Attributes)
            && attributes.text().trim() == "{start=1}"
            && let Some(i) = inserted(&attributes.span(), &ranges)
        {
            let span = relative(attributes.span(), &ranges[i]);
            let text = &mut paste.replacements[i].2;
            let start = text[..span.start].trim_end_matches(' ').len();
            // An item without text keeps the space after its number.
            let start = start.max(text[..span.start].rfind("#.").map_or(0, |at| at + 3));
            text.replace_range(start..span.end, "");
        }
    }

    /// A caret on a divider pastes at the end of its line.
    fn paste_selections(&self) -> Vec<Selection> {
        let selections = self.selections();
        if let [selection] = selections.as_slice()
            && selection.range().is_empty()
            && let Some(at) = self.after_divider(selection.head)
        {
            return vec![Selection::caret(at)];
        }
        selections
    }

    /// Text pasted on a divider starts a line after it, as typed text does. Returns how far in its
    /// lines are then, as those of an item.
    fn start_line_after_divider(&self, paste: &mut Paste) -> Option<usize> {
        let [(_, range, text)] = paste.replacements.as_mut_slice() else {
            return None;
        };
        if text.is_empty()
            || range.start != range.end
            || self.after_divider(range.start) != Some(range.start)
        {
            return None;
        }
        if text.ends_with('\n') {
            text.pop();
        }
        let indent = self.held_indent(range.start);
        *text = format!("\n{indent}{}", text.replace('\n', &format!("\n{indent}")));
        Some(indent.len())
    }

    /// `trim` drops the leading whitespace of foreign lines, but not between two words.
    fn plan_paste(
        &self,
        selections: Vec<Selection>,
        text: &str,
        copy: Option<&CopyData>,
        trim: bool,
    ) -> Paste {
        let fragments = copy
            .filter(|data| data.fragments.len() == selections.len())
            .map(|data| &data.fragments);
        let joined = copy.filter(|_| fragments.is_none()).map(|data| {
            data.fragments
                .iter()
                .map(|part| normalize_newlines(Cow::Borrowed(&part.source)))
                .collect::<Vec<_>>()
                .join("\n")
        });
        let whole_line = copy.is_some_and(|data| data.fragments.iter().all(|part| part.whole_line));
        let trim = trim && copy.is_none();
        let lead = if trim {
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
        } else {
            ""
        };
        let text = joined.unwrap_or_else(|| normalize(text, trim));
        let source = self.snapshot().text();
        // A final newline terminates the last pasted line. It does not create
        // another line to distribute unless there is a second newline.
        let lines: Vec<_> = if copy.is_none() && selections.len() > 1 {
            text.split_terminator('\n').collect()
        } else {
            Vec::new()
        };

        let mut replacements: Vec<_> = selections
            .iter()
            .enumerate()
            .map(|(i, selection)| {
                let mut range = selection.range();
                let (mut value, whole_line) = if let Some(fragments) = fragments {
                    let part = &fragments[i];
                    // Copy metadata already excludes the document BOM.
                    // A leading U+FEFF in a fragment is source content.
                    let value = normalize_newlines(Cow::Borrowed(&part.source)).into_owned();
                    (value, part.whole_line)
                } else if lines.len() == selections.len() {
                    (lines[i].to_owned(), false)
                } else {
                    let line = self.clipboard_line(range.start).start;
                    let lead = if keeps_space(&source[line..range.start]) {
                        lead
                    } else {
                        ""
                    };
                    (format!("{lead}{text}"), whole_line)
                };
                if whole_line && range.is_empty() {
                    let at = self.clipboard_line(range.start).start;
                    range = at..at;
                    if !value.ends_with('\n') {
                        value.push('\n');
                    }
                }
                (i, range, value)
            })
            .collect();
        replacements.sort_by_key(|(i, range, _)| (range.start, range.end, *i));
        Paste {
            selections,
            replacements,
        }
    }

    pub(super) fn text_drag_destination(
        &self,
        copied: &[CopyRange],
        offset: usize,
        copy: bool,
    ) -> Option<usize> {
        let destination = if copied.iter().all(|part| part.whole_line) {
            self.clipboard_line(offset).start
        } else {
            offset
        };
        let overlaps = copied.iter().any(|fragment| {
            let range = if copy {
                fragment.range.clone()
            } else {
                self.cut_range(fragment)
            };
            let range = range.start..=range.end;
            range.contains(&offset) || range.contains(&destination)
        });
        (!overlaps).then_some(destination)
    }

    pub(super) fn drop_text(
        &mut self,
        copied: &[CopyRange],
        offset: usize,
        copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fragments = self
            .copy_fragments(copied)
            .map(|(_, fragment)| fragment)
            .collect();
        let data = CopyData {
            fragments,
            folio: None,
            pending_cut: false,
        };
        let mut paste = self.plan_paste(vec![Selection::caret(offset)], "", Some(&data), false);
        paste.selections = self.selections();
        let insertion = &mut paste.replacements[0].2;
        if let Err(reason) = self.format_table_drop(offset, insertion) {
            cx.emit(EditorEvent::TableRefused(reason));
            return;
        }
        if copy {
            self.submit_folio_paste(paste, None, None, window, cx);
        } else {
            let (priority, destination, text) = paste.replacements.pop().unwrap();
            if let Some(projection) = self.projection_without_marks()
                && !copied.iter().any(|copy| copy.whole_line)
            {
                let selections: Vec<_> = copied
                    .iter()
                    .map(|copy| Selection {
                        anchor: copy.range.start,
                        head: copy.range.end,
                    })
                    .collect();
                let (mut edits, _) = crate::formatted_edit::visible_edit(
                    &projection.borrow(),
                    &selections,
                    "",
                    false,
                );
                // Marks that go with the words may stand on both sides of the place.
                let at = edits
                    .iter()
                    .find(|(range, _)| {
                        range.start < destination.start && destination.start < range.end
                    })
                    .map_or(destination.start, |(range, _)| range.end);
                let mut joined = Vec::new();
                let pieces = crate::formatted_edit::fit_marks(
                    &projection.borrow(),
                    &destination,
                    at,
                    &text,
                    &mut joined,
                );
                joined.retain(|new| {
                    let mut old = edits.iter().map(|(range, _)| range);
                    old.all(|old| old.end <= new.start || new.end <= old.start)
                });
                edits.extend(joined.into_iter().map(|range| (range, String::new())));
                edits.sort_by_key(|(range, _)| (range.start, range.end));
                let mut selection = Selection::caret(at);
                let words = pieces.iter().map(|(_, text)| text.trim().len()).max();
                for (at, text) in pieces {
                    let i = edits.partition_point(|(range, _)| range.end <= at);
                    let start = edits[..i]
                        .iter()
                        .fold(at, |at, (range, text)| at + text.len() - range.len());
                    if words == Some(text.trim().len()) {
                        selection = Selection {
                            anchor: start,
                            head: start + text.len(),
                        };
                    }
                    edits.insert(i, (at..at, text));
                }
                if let Some(reason) = self.verify_text_drag_cells(&edits) {
                    cx.emit(EditorEvent::TableRefused(reason));
                    return;
                }
                let kind = EditKind::Clipboard;
                self.apply_validated_edits(edits, vec![selection], kind, window, cx);
                return;
            }
            paste.replacements = copied
                .iter()
                .filter_map(|copy| {
                    let range = self.cut_range(copy);
                    (!range.is_empty()).then_some((copy.priority, range, String::new()))
                })
                .collect();
            paste.merge_deletions();
            let at = paste
                .replacements
                .partition_point(|(_, range, _)| range.end < destination.start);
            paste.replacements.insert(at, (priority, destination, text));
            self.apply_paste(paste, PasteSelection::Inserted, window, cx);
        }
    }

    fn submit_folio_paste(
        &mut self,
        paste: Paste,
        clipboard: Option<ClipboardItem>,
        origin: Option<OsString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paste = FolioPaste {
            source: self.snapshot().text(),
            clipboard,
            origin,
            pictures: Vec::new(),
            paste,
        };
        if self.clipboard_folio.is_some() {
            cx.emit(EditorEvent::PasteFolio(paste));
        } else {
            self.finish_folio_paste(&paste, HashSet::new(), &HashMap::new(), window, cx);
        }
    }

    pub fn finish_folio_paste(
        &mut self,
        paste: &FolioPaste,
        labels: HashSet<String>,
        assets: &HashMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut edits = Paste {
            selections: paste.paste.selections.clone(),
            replacements: paste.paste.replacements.clone(),
        };
        if edits.candidate(&paste.source).0 != paste.source {
            edits.rewrite(&paste.source, labels, assets, paste.pictures.len());
        }
        let selection = if paste.clipboard.is_some() {
            PasteSelection::Carets
        } else {
            PasteSelection::Inserted
        };
        self.apply_paste(edits, selection, window, cx);
        if let Some(clipboard) = &paste.clipboard {
            consume_cut(clipboard, cx);
        }
    }

    fn apply_paste(
        &mut self,
        paste: Paste,
        selection: PasteSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut selections = Vec::new();
        let mut edits = Vec::new();
        let mut original_end = 0;
        let mut new_end = 0;
        for (priority, range, text) in paste.replacements {
            let start = new_end + range.start - original_end;
            new_end = start + text.len();
            original_end = range.end;
            match selection {
                PasteSelection::Carets => selections.push((priority, Selection::caret(new_end))),
                PasteSelection::Inserted if !text.is_empty() || range.is_empty() => {
                    selections.push((
                        priority,
                        Selection {
                            anchor: start,
                            head: new_end,
                        },
                    ));
                }
                PasteSelection::Inserted => {}
            }
            if range.len() != text.len()
                || !self
                    .snapshot()
                    .text_for_range(range.clone())
                    .equals_str(&text)
            {
                edits.push((range, text));
            }
        }
        selections.sort_unstable_by_key(|(i, _)| *i);
        let selections: Vec<_> = selections
            .into_iter()
            .map(|(_, selection)| selection)
            .collect();
        match selection {
            PasteSelection::Carets => {
                let formatted =
                    (self.formatted.as_ref()).is_some_and(|options| !options.show_markup);
                let (edits, selections) = match (edits.as_slice(), &self.projection) {
                    ([(range, text)], Some(projection))
                        if formatted
                            && selections.len() == 1
                            && !text.is_empty()
                            && !self
                                .snapshot()
                                .text_for_range(range.clone())
                                .equals_str(text) =>
                    {
                        let paste =
                            crate::formatted_edit::paste_edit(&projection.borrow(), range, text);
                        let Some(paste) = paste else {
                            cx.emit(EditorEvent::TableRefused(TableRefusal::Blocks));
                            return;
                        };
                        paste
                    }
                    _ => (edits, selections),
                };
                self.apply_edits(edits, selections, EditKind::Clipboard, window, cx)
            }
            PasteSelection::Inserted => {
                if let Some(reason) = self.verify_text_drag_cells(&edits) {
                    cx.emit(EditorEvent::TableRefused(reason));
                    return;
                }
                self.apply_validated_edits(edits, selections, EditKind::Clipboard, window, cx);
            }
        }
    }
}

fn folio_copy(item: &ClipboardItem) -> Option<(&ClipboardString, CopyData)> {
    let [ClipboardEntry::String(string)] = item.entries() else {
        return None;
    };
    let copy = string.metadata_json::<FolioCopy>()?.folio_text;
    (!copy.fragments.is_empty()).then_some((string, copy))
}

fn consume_cut(item: &ClipboardItem, cx: &App) {
    if let Some((string, mut copy)) = folio_copy(item)
        && copy.pending_cut
        && cx.read_from_clipboard().as_ref() == Some(item)
    {
        copy.pending_cut = false;
        cx.write_to_clipboard(ClipboardItem::new_string_with_json_metadata(
            string.text().clone(),
            FolioCopy { folio_text: copy },
        ));
        if let Some(CutHtml(html)) = cx.try_global() {
            write_html(html, cx);
        }
    }
}

fn write_html(html: &str, cx: &App) {
    if let Some(ClipboardHtml(write)) = cx.try_global() {
        write(html);
    }
}

/// Whether a space after this start of a line goes between words, and does not make a heading
/// or a list of it.
fn keeps_space(before: &str) -> bool {
    let kind = |line: &str| parse(line).block(0).map(|block| block.kind());
    before.ends_with(|last: char| !last.is_whitespace())
        && kind(before) == kind(&format!("{before} x"))
}

fn normalize(input: &str, trim_leading: bool) -> String {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let normalized = normalize_newlines(Cow::Borrowed(input));
    if trim_leading {
        normalized
            .split_inclusive('\n')
            .map(|line| line.trim_start_matches([' ', '\t']))
            .collect()
    } else {
        normalized.into_owned()
    }
}

impl FolioPaste {
    pub fn is_current(&self, editor: &Editor) -> bool {
        self.paste.selections == editor.selections() && self.source == editor.snapshot().text()
    }

    pub fn origin(&self) -> Option<&Path> {
        self.origin.as_deref().map(Path::new)
    }

    /// The pictures of a paste from another app, in the order of their
    /// `clipboard::picture_name`.
    pub fn pictures(&self) -> &[PastedPicture] {
        &self.pictures
    }

    pub fn assets(&self) -> HashSet<String> {
        let (candidate, ranges) = self.paste.candidate(&self.source);
        if candidate == self.source {
            return HashSet::new();
        }
        let syntax = parse(&candidate);
        asset_targets(&syntax)
            .filter(|(span, _)| inserted(span, &ranges).is_some())
            .map(|(_, path)| path)
            .collect()
    }
}

impl Paste {
    fn merge_deletions(&mut self) {
        let mut merged: Vec<(usize, Range<usize>, String)> = Vec::new();
        for (i, range, text) in self.replacements.drain(..) {
            if let Some((prior, span, _)) = merged.last_mut()
                && range.start <= span.end
            {
                *prior = (*prior).min(i);
                span.end = span.end.max(range.end);
            } else {
                merged.push((i, range, text));
            }
        }
        self.replacements = merged;
    }

    fn candidate(&self, source: &str) -> (String, Vec<Range<usize>>) {
        let mut candidate = String::with_capacity(source.len());
        let mut spans = Vec::new();
        let mut previous = 0;
        for (_, range, text) in &self.replacements {
            candidate.push_str(&source[previous..range.start]);
            let start = candidate.len();
            candidate.push_str(text);
            spans.push(start..candidate.len());
            previous = range.end;
        }
        candidate.push_str(&source[previous..]);
        (candidate, spans)
    }

    fn rewrite(
        &mut self,
        source: &str,
        mut occupied: HashSet<String>,
        assets: &HashMap<String, String>,
        pictures: usize,
    ) {
        let (candidate, ranges) = self.candidate(source);
        let document = parse(&candidate);
        let labels: Vec<_> = document
            .labels()
            .filter_map(|(name, node)| {
                let attributes = child(node, Kind::Attributes)?;
                let span = attributes.span();
                let start = span.start + attributes.text().find('{')?;
                let Some(i) = inserted(&(start..span.end), &ranges) else {
                    occupied.insert(name.to_owned());
                    return None;
                };
                let span = child(attributes, Kind::Label)?.span();
                Some((name, i, span))
            })
            .collect();
        let reserved: HashSet<_> = labels.iter().map(|(name, _, _)| *name).collect();
        let mut local = HashMap::new();
        let mut first = HashMap::new();
        let mut rewrites: Vec<Edits> = vec![vec![]; ranges.len()];
        for (name, i, span) in labels {
            let new = if occupied.insert(name.to_owned()) {
                name.to_owned()
            } else {
                (2..)
                    .map(|suffix| format!("{name}-{suffix}"))
                    .find(|new| !reserved.contains(new.as_str()) && occupied.insert(new.clone()))
                    .unwrap()
            };
            local.entry((i, name)).or_insert_with(|| new.clone());
            first.entry(name).or_insert_with(|| new.clone());
            if new != name {
                rewrites[i].push((relative(span, &ranges[i]), new));
            }
        }
        for reference in document.cross_references() {
            if let Some(i) = inserted(&reference.node.span(), &ranges)
                && let Some(name) = local
                    .get(&(i, reference.target))
                    .or_else(|| first.get(reference.target))
                && name != reference.target
            {
                let span = child(reference.node, Kind::Target).unwrap().span();
                rewrites[i].push((relative(span.start + 1..span.end, &ranges[i]), name.clone()));
            }
        }
        for (span, path) in asset_targets(&document) {
            if let Some(i) = inserted(&span, &ranges)
                && let Some(new) = assets.get(&path)
                && new != &path
            {
                rewrites[i].push((relative(span, &ranges[i]), quote_target(new)));
            }
        }
        // A picture that could not be read leaves its description.
        let missing: HashSet<_> = (0..pictures)
            .map(clipboard::picture_name)
            .filter(|name| !assets.contains_key(name))
            .collect();
        for figure in document
            .blocks()
            .flat_map(|node| std::iter::once(node).chain(node.descendants()))
            .filter(|node| node.kind() == Kind::Figure)
        {
            let span = figure.span();
            let line = figure.text().trim_end();
            let span = span.start + line.len() - line.trim_start().len()..span.start + line.len();
            if let Some(i) = inserted(&span, &ranges)
                && child(figure, Kind::Target).is_some_and(|node| missing.contains(node.text()))
            {
                let alt = child(figure, Kind::Alt).map_or("", Node::text).to_owned();
                rewrites[i].push((relative(span, &ranges[i]), alt));
            }
        }
        for ((_, _, text), mut rewrites) in self.replacements.iter_mut().zip(rewrites) {
            rewrites.sort_unstable_by_key(|(span, _)| span.start);
            for (span, new) in rewrites.into_iter().rev() {
                text.replace_range(span, &new);
            }
        }
    }
}

fn child(node: Node<'_>, kind: Kind) -> Option<Node<'_>> {
    node.children().find(|child| child.kind() == kind)
}

fn asset_targets(document: &Document) -> impl Iterator<Item = (Range<usize>, String)> + '_ {
    document
        .blocks()
        .flat_map(|node| std::iter::once(node).chain(node.descendants()))
        .filter_map(|node| {
            if !matches!(node.kind(), Kind::Figure | Kind::Picture | Kind::Link) {
                return None;
            }
            let target = child(node, Kind::Target)?;
            let path = crate::projection::unescape(target.text());
            path.starts_with("assets/").then(|| (target.span(), path))
        })
}

fn quote_target(path: &str) -> String {
    let mut quoted = String::with_capacity(path.len());
    for ch in path.chars() {
        if matches!(ch, '(' | ')') {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted
}

fn inserted(span: &Range<usize>, ranges: &[Range<usize>]) -> Option<usize> {
    let i = ranges.partition_point(|range| range.end <= span.start);
    ranges
        .get(i)
        .filter(|range| span.start >= range.start && span.end <= range.end)
        .map(|_| i)
}

fn relative(span: Range<usize>, origin: &Range<usize>) -> Range<usize> {
    span.start - origin.start..span.end - origin.start
}

fn copy_visible(projection: &crate::projection::Projection, selection: Range<usize>) -> String {
    if selection.is_empty() {
        return String::new();
    }
    let mut text = String::new();
    for root in projection.root_at(selection.start)..=projection.root_at(selection.end) {
        for block in projection.clipboard_blocks(root) {
            for segment in &block.segments {
                if segment.is_review_inlay() {
                    continue;
                }
                let span = &segment.source;
                if span.is_empty() {
                    if selection.contains(&span.start) {
                        text.push_str(&block.text[segment.display.clone()]);
                    }
                } else {
                    let start = span.start.max(selection.start);
                    let end = span.end.min(selection.end);
                    if start < end {
                        let display = if segment.atomic {
                            segment.display.clone()
                        } else {
                            segment.display.start + start - span.start
                                ..segment.display.start + end - span.start
                        };
                        text.push_str(&block.text[display]);
                    }
                }
            }
            let end = block.source.end;
            if end > block.source.start
                && selection.contains(&(end - 1))
                && projection.syntax.source().as_bytes()[end - 1] == b'\n'
            {
                text.push('\n');
            }
        }
    }
    text
}

fn literal_import(imported: &Imported) -> String {
    let mut paste = Paste {
        selections: Vec::new(),
        replacements: vec![(0, 0..0, imported.text.clone())],
    };
    escape_foreign("", &mut paste, false, &imported.syntax);
    let (_, _, source) = paste.replacements.pop().unwrap();
    copy_visible(
        &crate::projection::Projection::new(&source),
        0..source.len(),
    )
}

pub(crate) fn escape_cell_paste(source: &str, range: Range<usize>, text: String) -> String {
    let mut paste = Paste {
        selections: Vec::new(),
        replacements: vec![(0, range, text)],
    };
    escape_foreign(source, &mut paste, true, &[]);
    paste.replacements.pop().unwrap().2
}

/// `syntax` holds the offsets of generated syntax. Reparse in context after
/// escaping other grammar tokens, since breaking an outer construct can
/// expose nested syntax.
/// What comes from elsewhere has its marks in an order of its own.
fn order_pasted_marks(source: &str, paste: &mut Paste) {
    let (candidate, ranges) = paste.candidate(source);
    for (span, text) in order_marks(&parse(&candidate), &ranges).into_iter().rev() {
        let is_in = |range: &Range<usize>| range.start <= span.start && span.end <= range.end;
        if let Some(i) = ranges.iter().position(is_in) {
            let span = relative(span, &ranges[i]);
            paste.replacements[i].2.replace_range(span, &text);
        }
    }
}

fn escape_foreign(source: &str, paste: &mut Paste, cell: bool, syntax: &[usize]) {
    let count = paste.replacements.len();
    let mut syntax = syntax.to_vec();
    syntax.sort_unstable();
    let mut kept: Vec<Vec<usize>> = vec![syntax; count];
    let mut escapes: Vec<HashSet<usize>> = vec![HashSet::new(); count];
    loop {
        let (candidate, ranges) = paste.candidate(source);
        let document = parse(&candidate);
        let mut changes = vec![Vec::new(); count];
        let mut covered = 0;
        for node in document
            .blocks()
            .flat_map(|node| std::iter::once(node).chain(node.descendants()))
        {
            if node.span().start < covered {
                continue;
            }
            let mut add = |at| {
                let Some(i) = inserted(&(at..at + 1), &ranges) else {
                    return false;
                };
                let offset = at - ranges[i].start;
                if escapes[i].contains(&offset) || kept[i].binary_search(&offset).is_ok() {
                    return false;
                }
                changes[i].push(offset);
                true
            };
            let escaped = match node.kind() {
                Kind::Quote => {
                    // A quote can have any number of separate line markers.
                    let mut escaped = false;
                    for line in node.children() {
                        escaped |= marker(line).is_some_and(&mut add);
                    }
                    escaped
                }
                Kind::HeaderRow | Kind::Row => {
                    let mut escaped = false;
                    for marker in node.children().filter(|child| child.kind() == Kind::Markup) {
                        for (offset, _) in marker.text().match_indices('|') {
                            escaped |= add(marker.span().start + offset);
                        }
                    }
                    escaped
                }
                Kind::Escape
                    if cell && matches!(node.text(), "\\|" | "\\\\" | "\\=" | "\\<" | "\\^") =>
                {
                    false
                }
                // Nobody writes `::: box` in a text that is not for Folio.
                kind if folio_format::is_fence(kind) => true,
                _ => opener(node).is_some_and(&mut add),
            };
            if escaped {
                covered = node.span().end;
            }
        }
        if changes.iter().all(Vec::is_empty) {
            break;
        }
        for ((((_, _, text), escapes), kept), mut changes) in paste
            .replacements
            .iter_mut()
            .zip(&mut escapes)
            .zip(&mut kept)
            .zip(changes)
        {
            if changes.is_empty() {
                continue;
            }
            changes.sort_unstable();
            for offset in kept {
                *offset += changes.partition_point(|&change| change < *offset);
            }
            let original = std::mem::take(text);
            text.reserve(original.len() + changes.len());
            let mut prior = 0;
            let mut next: HashSet<_> = escapes
                .drain()
                .map(|at| at + changes.partition_point(|&offset| offset <= at))
                .collect();
            for offset in changes {
                text.push_str(&original[prior..offset]);
                next.insert(text.len());
                text.push('\\');
                prior = offset;
            }
            text.push_str(&original[prior..]);
            *escapes = next;
        }
    }
}

fn marker(node: Node<'_>) -> Option<usize> {
    Some(node.span().start + node.text().find(|ch: char| !matches!(ch, ' ' | '\t'))?)
}

fn opener(node: Node<'_>) -> Option<usize> {
    match node.kind() {
        Kind::Heading(_)
        | Kind::Bullet
        | Kind::CodeFence
        | Kind::Figure
        | Kind::PageBreak
        | Kind::HorizontalLine
        | Kind::Contents
        | Kind::Header
        | Kind::Footer
        | Kind::TextBox
        | Kind::Attributes => marker(node),
        Kind::LiteralNumber
        | Kind::AutomaticNumber
        | Kind::Bold
        | Kind::Italic
        | Kind::Underline
        | Kind::Strike
        | Kind::Superscript
        | Kind::Subscript
        | Kind::Highlight
        | Kind::Styled
        | Kind::Code
        | Kind::Link
        | Kind::CrossReference
        | Kind::Picture
        | Kind::Field
        | Kind::RecordValue
        | Kind::Formula
        | Kind::Footnote
        | Kind::Escape
        | Kind::ClauseEscape => Some(node.span().start),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Paste, escape_foreign, normalize, parse};
    use crate::{Selection, projection::Projection};
    use proptest::prelude::*;

    fn page_break_on_last_line(source: &str) -> (Option<Kind>, Kind, String) {
        let syntax = parse(source);
        let last = syntax.blocks().last().unwrap();
        if let Some(child) = last
            .children()
            .find(|child| child.kind() == Kind::PageBreak)
        {
            (Some(last.kind()), child.kind(), child.text().into())
        } else {
            (None, last.kind(), last.text().into())
        }
    }

    proptest! {
        #[test]
        fn foreign_paste_reparses_literal_lines_without_editing_outside_bytes(
            lines in prop::collection::vec(
                prop_oneof![
                    4 => prop::sample::select(vec![
                        "# Heading", "#. Item", "(a) Item", "- bullet", "> quote", "[page break]",
                        "[line]", "\x60\x60\x60", "\x60\x60\x60info", "| --- | --- |", "x | y",
                        "![alt](assets/a.png)", "a[footnote: b]", r"\**x** and {{name}}",
                        " \tprice [draft] a_b", "a ~sub~ **bold** ^up^", "x {#id}", "",
                    ]).prop_map(str::to_owned),
                    1 => "[a-z#*|{}\\[\\] ._0-9]{0,20}",
                ],
                1..12,
            ),
            nested in any::<bool>(),
        ) {
            let prefix = if nested { "#. First\n" } else { "Before\n" };
            let suffix = if nested { "   [page break]\n" } else { "After\n" };
            let source = format!("{prefix}{suffix}");
            let external = format!("{}\n", lines.join("\n"));
            let at = prefix.len();
            let text = normalize(&external, true);
            let mut paste = Paste { selections: vec![Selection::caret(at)], replacements: vec![(0, at..at, text.clone())] };
            escape_foreign(&source, &mut paste, false, &[]);
            let (result, ranges) = paste.candidate(&source);
            let inserted = &ranges[0];
            prop_assert_eq!(&result[..inserted.start], prefix);
            prop_assert_eq!(&result[inserted.end..], suffix);

            let original = Projection::new(&source);
            let projection = Projection::new(&result);
            let first = original.blocks(0, false).remove(0);
            let new_first = projection.blocks(0, false).remove(0);
            prop_assert_eq!(first.kind, new_first.kind);
            prop_assert_eq!(first.text, new_first.text);
            let displayed: Vec<_> = (0..projection.syntax.blocks().count())
                .flat_map(|root| projection.blocks(root, false))
                .filter(|block| inserted.start <= block.source.start && block.source.end <= inserted.end)
                .map(|block| block.text)
                .collect();
            prop_assert_eq!(displayed, text.split_terminator('\n').collect::<Vec<_>>());

            let (parent, kind, before) = page_break_on_last_line(&source);
            let (new_parent, new_kind, after) = page_break_on_last_line(&result);
            prop_assert_eq!(before, after);
            if parent == new_parent {
                prop_assert_eq!(kind, new_kind);
            } else {
                prop_assert_eq!(parent, Some(Kind::Clause));
                prop_assert_eq!(new_parent, None);
                prop_assert_eq!(kind, Kind::PageBreak);
                prop_assert_eq!(new_kind, Kind::Paragraph);
            }
        }

        #[test]
        fn markdown_import_keeps_its_syntax_and_edits_only_the_paste(
            lines in prop::collection::vec(
                prop_oneof![
                    4 => prop::sample::select(vec![
                        "# Heading", "Title", "===", "1. one", "3) three", "- [ ] task", "* star",
                        "  - nested", "    indented", "> quote", "> > deep", "\x60\x60\x60",
                        "~~~rust", "| a | b |", "| - | :-: |", "---", "[^n]: note", "[r]: /x",
                        "**bold** _em_ ~~del~~ \x60code\x60", "[link](https://example.test \"t\")",
                        "![pic](a.png) [ref][r] [^n]", "<https://example.test> <b>x</b>",
                        "{{field}} {align=right} |x", "line  ", "",
                    ]).prop_map(str::to_owned),
                    1 => "[a-z#*_~`|{}\\[\\]()<>!=:. -0-9]{0,20}",
                    1 => prop::collection::vec(any::<char>(), 0..24).prop_map(|chars| chars.into_iter().collect()),
                ],
                1..12,
            ),
        ) {
            let source = "Before\nAfter\n";
            let at = "Before\n".len();
            let external = format!("{}\n", lines.join("\n"));
            let Some(imported) = super::markdown_import::import(&external) else {
                return Ok(());
            };
            for &offset in &imported.syntax {
                prop_assert!(imported.text.is_char_boundary(offset));
                prop_assert!(offset < imported.text.len());
            }
            let mut paste = Paste {
                selections: vec![Selection::caret(at)],
                replacements: vec![(0, at..at, imported.text.clone())],
            };
            escape_foreign(source, &mut paste, false, &imported.syntax);
            let (result, ranges) = paste.candidate(source);
            prop_assert_eq!(&result[..ranges[0].start], "Before\n");
            prop_assert_eq!(&result[ranges[0].end..], "After\n");
        }
    }
}
