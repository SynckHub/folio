use std::{
    any::Any,
    borrow::Cow,
    ops::Range,
    rc::Rc,
    str::{Utf8Error, from_utf8},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::buffer::{Anchor, Bias, Buffer, Edit, Inverses, Rope, normalize_newlines};
use folio_format::Fields;
use unicode_segmentation::UnicodeSegmentation;

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// A directed selection in the buffer's LF-normalized UTF-8 bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection<T = usize> {
    pub anchor: T,
    pub head: T,
}

impl Selection {
    pub fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
        }
    }

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// From where a drag started to the unit under the pointer.
    pub(crate) fn extended(origin: &Range<usize>, target: Range<usize>) -> Self {
        if target.start < origin.start {
            Self {
                anchor: origin.end,
                head: target.start,
            }
        } else {
            Self {
                anchor: origin.start,
                head: target.end.max(origin.end),
            }
        }
    }

    pub(crate) fn anchored(self, buffer: &Buffer) -> Selection<Anchor> {
        let (anchor_bias, head_bias) = if self.anchor < self.head {
            (Bias::Left, Bias::Right)
        } else if self.anchor > self.head {
            (Bias::Right, Bias::Left)
        } else {
            (Bias::Right, Bias::Right)
        };
        Selection {
            anchor: buffer.anchor_at(self.anchor, anchor_bias),
            head: buffer.anchor_at(self.head, head_bias),
        }
    }
}

impl Selection<Anchor> {
    pub(crate) fn offsets(self, buffer: &Buffer) -> Selection {
        Selection {
            anchor: self.anchor.to_offset(buffer),
            head: self.head.to_offset(buffer),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    Lf,
    CrLf,
    Cr,
}

impl Ending {
    fn bytes(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    fn in_source(mut source: &str) -> impl Iterator<Item = (usize, Self)> {
        let mut offset = 0;
        std::iter::from_fn(move || {
            let at = source.find(['\r', '\n'])?;
            let ending = if source[at..].starts_with("\r\n") {
                Self::CrLf
            } else if source.as_bytes()[at] == b'\r' {
                Self::Cr
            } else {
                Self::Lf
            };
            let start = offset + at;
            let next = at + ending.bytes().len();
            offset += next;
            source = &source[next..];
            Some((start, ending))
        })
    }

    fn detect(source: &str) -> (Self, bool) {
        let mut endings = Self::in_source(source).map(|(_, ending)| ending);
        let first = endings.next().unwrap_or(Self::Lf);
        (first, endings.any(|ending| ending != first))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Affinity {
    Before,
    #[default]
    After,
}

#[derive(Clone)]
struct SelectionState {
    ranges: Vec<Selection<Anchor>>,
    affinity: Affinity,
    figure: bool,
    column: Option<crate::table::ColumnSelection>,
}

struct HistoryEntry {
    text: Inverses,
    encoding: Option<(Encoding, Encoding)>,
    before: SelectionState,
    after: SelectionState,
    effect: Option<HistoryEffect>,
}

#[derive(Clone)]
pub(crate) enum HistoryEffect {
    Review(Rc<dyn Any>),
    Linked(Rc<dyn Any>),
    Fields {
        before: Arc<Fields>,
        after: Arc<Fields>,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum EditKind {
    Typing(Instant),
    Command,
    Clipboard,
    RawReorder,
    Figure,
    Source,
    /// More of the edit before it: one undo takes back both.
    Continued,
}

pub(crate) struct Document {
    pub buffer: Buffer,
    selections: SelectionState,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    last_typed: Option<Instant>,
    /// Something outside of the document changed it.
    followed: bool,
    /// Only the host and others in a room change it.
    pub is_fixed: bool,
    encoding: Encoding,
}

#[derive(Clone, PartialEq, Eq)]
struct Encoding {
    ending: Ending,
    bom: bool,
    original_mixed: Option<Arc<[u8]>>,
}

impl Encoding {
    fn decode(bytes: &[u8]) -> Result<(Self, Cow<'_, str>), Utf8Error> {
        let source = bytes.strip_prefix(BOM).unwrap_or(bytes);
        let source_text = from_utf8(source)?;
        let (ending, is_mixed) = Ending::detect(source_text);
        Ok((
            Self {
                ending,
                bom: source.len() != bytes.len(),
                original_mixed: is_mixed.then(|| bytes.into()),
            },
            normalize_newlines(Cow::Borrowed(source_text)),
        ))
    }
}

pub fn normalized_source(bytes: &[u8]) -> Result<Cow<'_, str>, Utf8Error> {
    let source = from_utf8(bytes.strip_prefix(BOM).unwrap_or(bytes))?;
    Ok(normalize_newlines(Cow::Borrowed(source)))
}

impl Document {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Utf8Error> {
        let (encoding, normalized) = Encoding::decode(bytes)?;
        let buffer = Buffer::new(&normalized);
        let selections = SelectionState {
            ranges: vec![Selection::caret(0).anchored(&buffer)],
            affinity: Affinity::After,
            figure: false,
            column: None,
        };
        Ok(Self {
            buffer,
            selections,
            undo: Vec::new(),
            redo: Vec::new(),
            last_typed: None,
            followed: false,
            is_fixed: false,
            encoding,
        })
    }

    pub fn bytes(&self) -> Vec<u8> {
        Self::encode(self.buffer.as_rope(), &self.encoding)
    }

    pub(crate) fn byte_snapshot(&self) -> impl FnOnce() -> Vec<u8> + Send + use<> {
        let source = self.buffer.as_rope().clone();
        let encoding = self.encoding.clone();
        move || Self::encode(&source, &encoding)
    }

    fn encode(source: &Rope, encoding: &Encoding) -> Vec<u8> {
        if let Some(original) = &encoding.original_mixed {
            return original.to_vec();
        }
        let mut bytes = Vec::with_capacity(source.byte_len());
        if encoding.bom {
            bytes.extend_from_slice(BOM);
        }
        let newline = encoding.ending.bytes().as_bytes();
        for chunk in source.chunks() {
            if newline == b"\n" {
                bytes.extend_from_slice(chunk.as_bytes());
            } else {
                for part in chunk.split_inclusive('\n') {
                    if let Some(line) = part.strip_suffix('\n') {
                        bytes.extend_from_slice(line.as_bytes());
                        bytes.extend_from_slice(newline);
                    } else {
                        bytes.extend_from_slice(part.as_bytes());
                    }
                }
            }
        }
        bytes
    }

    fn newline(&self) -> &'static [u8] {
        self.encoding.ending.bytes().as_bytes()
    }

    /// The selection is in buffer coordinates. Reconstruct only its line endings.
    pub(crate) fn source_for_range(&self, range: Range<usize>) -> String {
        if let Some(raw) = self.mixed_source() {
            let lines = raw_lines(raw);
            let start = self.buffer.offset_to_point(range.start);
            let end = self.buffer.offset_to_point(range.end);
            return raw[lines[start.row as usize].0 + start.column as usize
                ..lines[end.row as usize].0 + end.column as usize]
                .to_owned();
        }
        let text: String = self.buffer.text_for_range(range).collect();
        if self.encoding.ending == Ending::Lf {
            text
        } else {
            text.replace('\n', self.encoding.ending.bytes())
        }
    }

    pub fn mixed_edit<'a>(
        &self,
        edits: impl Iterator<Item = (&'a Range<usize>, &'a str)>,
        adjacent: bool,
    ) -> Option<(String, Vec<usize>)> {
        let raw = self.mixed_source()?;
        let mut fusions = Vec::new();
        let lines = raw_lines(raw);
        let mut result = String::with_capacity(raw.len());
        let mut raw_end = 0;
        let mut old_end = 0;
        let mut new_end = 0;
        let mut append = |piece: &str, at: usize| {
            // A retained CR and LF can become adjacent across an edit.
            // Their bytes survive, but the buffer now has one terminator.
            if result.ends_with('\r') && piece.starts_with('\n') {
                fusions.push(at);
            }
            result.push_str(piece);
        };
        for (range, text) in edits {
            let start = self.buffer.offset_to_point(range.start);
            let end = self.buffer.offset_to_point(range.end);
            let row = start.row as usize;
            let (line_start, mut ending) = lines[row];
            if adjacent && row + 1 == lines.len() && row > 0 {
                ending = lines[row - 1].1;
            }
            let start = line_start + start.column as usize;
            let end = lines[end.row as usize].0 + end.column as usize;
            append(&raw[raw_end..start], new_end);
            new_end += range.start - old_end;
            if ending == Ending::Lf {
                append(text, new_end);
            } else {
                append(&text.replace('\n', ending.bytes()), new_end);
            }
            old_end = range.end;
            raw_end = end;
            new_end += text.len();
        }
        append(&raw[raw_end..], new_end);
        Some((result, fusions))
    }

    fn edit_encoding(&mut self, edits: &[(Range<usize>, Arc<str>)]) -> Vec<usize> {
        if let Some((result, fusions)) = self.mixed_edit(
            edits.iter().map(|(range, text)| (range, text.as_ref())),
            false,
        ) {
            self.set_raw_endings(&result);
            return fusions;
        } else if !edits.is_empty() && edits.iter().all(|(_, text)| !text.contains('\n')) {
            let removed: u32 = edits
                .iter()
                .map(|(range, _)| {
                    self.buffer.offset_to_point(range.end).row
                        - self.buffer.offset_to_point(range.start).row
                })
                .sum();
            if removed == self.buffer.max_point().row {
                self.encoding.ending = Ending::Lf;
            }
        }
        Vec::new()
    }

    fn set_raw_endings(&mut self, raw: &str) {
        let (ending, mixed) = Ending::detect(raw);
        self.encoding.ending = ending;
        self.encoding.original_mixed = mixed.then(|| {
            let mut bytes = Vec::with_capacity(raw.len() + BOM.len());
            if self.encoding.bom {
                bytes.extend_from_slice(BOM);
            }
            bytes.extend_from_slice(raw.as_bytes());
            bytes.into()
        });
    }

    pub fn matches_bytes(&self, bytes: &[u8]) -> bool {
        if let Some(original) = &self.encoding.original_mixed {
            return &**original == bytes;
        }
        let bytes = if self.encoding.bom {
            let Some(bytes) = bytes.strip_prefix(BOM) else {
                return false;
            };
            bytes
        } else {
            bytes
        };
        let newline = self.newline();
        let extra = usize::from(newline.len() == 2) * self.buffer.max_point().row as usize;
        if bytes.len() != self.buffer.len() + extra {
            return false;
        }
        let mut remaining = bytes;
        for chunk in self.buffer.text_for_range(0..self.buffer.len()) {
            if newline == b"\n" {
                let Some(rest) = remaining.strip_prefix(chunk.as_bytes()) else {
                    return false;
                };
                remaining = rest;
            } else {
                for part in chunk.split_inclusive('\n') {
                    let prefix = part.strip_suffix('\n');
                    let Some(rest) = remaining.strip_prefix(prefix.unwrap_or(part).as_bytes())
                    else {
                        return false;
                    };
                    remaining = if prefix.is_some() {
                        let Some(rest) = rest.strip_prefix(newline) else {
                            return false;
                        };
                        rest
                    } else {
                        rest
                    };
                }
            }
        }
        remaining.is_empty()
    }

    // Disk revisions participate in the same history as ordinary edits, including
    // revisions that only change the BOM or line endings.
    pub fn reload(
        &mut self,
        bytes: &[u8],
        selections: Vec<Selection>,
    ) -> Result<(Vec<Edit>, bool), Utf8Error> {
        let (encoding, source) = Encoding::decode(bytes)?;
        let previous_encoding = self.encoding.clone();
        let before = self.selections.clone();
        let edits = self.replace(
            vec![Selection {
                anchor: 0,
                head: self.buffer.len(),
            }],
            &source,
            EditKind::Source,
        );
        let changed_encoding = previous_encoding != encoding;
        if !edits.is_empty() {
            self.store_selections(selections, Affinity::After);
            let entry = self.undo.last_mut().expect("reload transaction");
            entry.after.clone_from(&self.selections);
            entry.encoding = changed_encoding.then(|| (previous_encoding, encoding.clone()));
        } else if changed_encoding {
            self.redo.clear();
            self.undo.push(HistoryEntry {
                text: Inverses::default(),
                encoding: Some((previous_encoding, encoding.clone())),
                before,
                after: self.selections.clone(),
                effect: None,
            });
        }
        self.encoding = encoding;
        Ok((edits, changed_encoding))
    }

    pub fn anchored_selections(&self) -> &[Selection<Anchor>] {
        &self.selections.ranges
    }

    pub fn selections(&self) -> Vec<Selection> {
        self.selections
            .ranges
            .iter()
            .map(|s| s.offsets(&self.buffer))
            .collect()
    }

    pub fn primary(&self) -> Selection {
        self.selections.ranges[0].offsets(&self.buffer)
    }

    pub fn affinity(&self) -> Affinity {
        self.selections.affinity
    }

    pub fn figure_selected(&self) -> bool {
        self.selections.figure
    }

    pub fn column_selection(&self) -> Option<crate::table::ColumnSelection> {
        self.selections.column
    }

    pub fn select_column(&mut self, column: crate::table::ColumnSelection) {
        self.selections.column = Some(column);
    }

    pub fn retain_column_after_edit(&mut self, column: crate::table::ColumnSelection) {
        self.select_column(column);
        self.undo
            .last_mut()
            .expect("table transaction")
            .after
            .column = Some(column);
    }

    pub fn select_figure(&mut self, selection: Selection) {
        self.set_selections(vec![selection], Affinity::Before);
        self.selections.figure = true;
    }

    pub fn set_selections(&mut self, selections: Vec<Selection>, affinity: Affinity) {
        self.break_typing();
        self.store_selections(selections, affinity);
    }

    fn store_selections(&mut self, selections: Vec<Selection>, affinity: Affinity) {
        let mut selections = ordered(selections.into_iter().map(|s| Selection {
            anchor: self.buffer.clip_offset(s.anchor, Bias::Left),
            head: self.buffer.clip_offset(s.head, Bias::Left),
        }));
        selections.sort_unstable_by_key(|(priority, _)| *priority);
        self.selections = SelectionState {
            ranges: selections
                .into_iter()
                .map(|(_, selection)| selection.anchored(&self.buffer))
                .collect(),
            affinity,
            figure: false,
            column: None,
        };
    }

    pub fn break_typing(&mut self) {
        self.last_typed = None;
    }

    pub fn replace(
        &mut self,
        selections: Vec<Selection>,
        input: &str,
        kind: EditKind,
    ) -> Vec<Edit> {
        let input: Arc<str> = normalize_newlines(Cow::Borrowed(input)).as_ref().into();
        let mut edits = Vec::new();
        let mut old_end = 0;
        let mut new_end = 0;
        let mut inserted = Vec::new();
        for (priority, selection) in ordered(selections) {
            let range = selection.range();
            let start = new_end + (range.start - old_end);
            old_end = range.end;
            new_end = start + input.len();
            if range.len() != input.len()
                || !self.buffer.text_for_range(range.clone()).equals_str(&input)
            {
                edits.push((range, input.clone()));
            }
            inserted.push((priority, start..new_end));
        }

        inserted.sort_unstable_by_key(|(priority, _)| *priority);
        let after = if matches!(kind, EditKind::Source | EditKind::Continued) {
            None
        } else {
            Some(
                inserted
                    .into_iter()
                    .map(|(_, range)| Selection::caret(range.end))
                    .collect(),
            )
        };
        self.transact(edits, after, kind)
    }

    /// Field names contain no line endings. Map their raw byte spans onto the
    /// normalized buffer, and retain mixed endings in the same transaction.
    pub(crate) fn rename_field_references(
        &mut self,
        raw: &str,
        edits: &[(Range<usize>, String)],
    ) -> Vec<Edit> {
        let bom = if self.encoding.bom { BOM.len() } else { 0 };
        let mut raw_end = bom;
        let mut normalized_end = 0;
        let edits_to_buffer = edits
            .iter()
            .map(|(range, name)| {
                normalized_end +=
                    normalize_newlines(Cow::Borrowed(&raw[raw_end..range.start])).len();
                let start = normalized_end;
                normalized_end += range.len();
                raw_end = range.end;
                (start..normalized_end, Arc::<str>::from(name.as_str()))
            })
            .collect();

        self.transact(edits_to_buffer, None, EditKind::Source)
    }

    /// Edits that follow something outside of the document. They are no step to
    /// undo by themselves: undo takes them back with the step before them, so
    /// that each step finds the text that it left. Whoever makes them is told
    /// to do so again.
    pub(crate) fn follow_edits(&mut self, edits: Vec<(Range<usize>, Arc<str>)>) -> Vec<Edit> {
        self.break_typing();
        self.followed = true;
        let encoding = self.encoding.clone();
        let fusions = self.edit_encoding(&edits);
        let (edits, text) = self.buffer.edit(edits, &fusions);
        self.store_selections(self.selections(), self.affinity());
        let changed = encoding != self.encoding;
        if changed {
            self.redo.clear();
        }
        if let Some(top) = self.undo.last_mut() {
            top.text.append(text);
            if let Some((_, after)) = &mut top.encoding {
                after.clone_from(&self.encoding);
            } else if changed {
                top.encoding = Some((encoding, self.encoding.clone()));
            }
        }
        edits
    }

    /// Edits of somebody else in a room. They are no step to undo, and undo leaves them alone.
    pub fn receive(&mut self, edits: Vec<(Range<usize>, String)>) -> Vec<Edit> {
        let edits = edits.into_iter();
        let edits: Vec<_> = edits
            .map(|(range, text)| (range, Arc::from(text)))
            .collect();
        let fusions = self.edit_encoding(&edits);
        let (edits, _) = self.buffer.edit(edits, &fusions);
        if self.selections.ranges.len() > 1 {
            // Two of them can stand in one place now.
            self.store_selections(self.selections(), self.affinity());
        }
        edits
    }

    /// Whether undo and redo may bring back what something else decides.
    pub(crate) fn followed(&self) -> bool {
        self.followed
    }

    /// Changes the fields that the steps to undo and redo know as well.
    pub(crate) fn follow_fields(&mut self, follow: impl Fn(&Fields) -> Option<Fields>) {
        for entry in self.undo.iter_mut().chain(&mut self.redo) {
            if let Some(HistoryEffect::Fields { before, after }) = &mut entry.effect {
                for fields in [before, after] {
                    if let Some(new) = follow(fields) {
                        *fields = Arc::new(new);
                    }
                }
            }
        }
    }

    pub fn edit(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        selections: Vec<Selection>,
        kind: EditKind,
    ) -> Vec<Edit> {
        self.transact(
            edits
                .into_iter()
                .map(|(range, text)| (range, Arc::from(text)))
                .collect(),
            Some(selections),
            kind,
        )
    }

    /// Edits that leave the selections where they are.
    pub fn edit_around(&mut self, edits: Vec<(Range<usize>, String)>) -> Vec<Edit> {
        let edits = edits.into_iter();
        let edits = edits.map(|(range, text)| (range, Arc::from(text)));
        self.transact(edits.collect(), None, EditKind::Source)
    }

    pub fn mixed_source(&self) -> Option<&str> {
        let bytes = self.encoding.original_mixed.as_deref()?;
        let bytes = if self.encoding.bom {
            &bytes[BOM.len()..]
        } else {
            bytes
        };
        Some(std::str::from_utf8(bytes).unwrap())
    }

    pub fn reorder(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        selections: Vec<Selection>,
        mixed: Option<String>,
    ) -> Vec<Edit> {
        let encoding = self.encoding.clone();
        let kind = if mixed.is_some() {
            EditKind::RawReorder
        } else {
            EditKind::Command
        };
        let edits = self.edit(edits, selections, kind);
        if let Some(source) = mixed {
            self.set_raw_endings(&source);
            self.undo.last_mut().expect("reorder transaction").encoding =
                (encoding != self.encoding).then(|| (encoding, self.encoding.clone()));
        }
        edits
    }

    pub fn record_effect(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        effect: HistoryEffect,
    ) -> Vec<Edit> {
        let before = self.selections.clone();
        let edits = self.transact(
            edits
                .into_iter()
                .map(|(range, text)| (range, Arc::from(text)))
                .collect(),
            None,
            EditKind::Source,
        );
        if edits.is_empty() {
            self.redo.clear();
            self.undo.push(HistoryEntry {
                text: Inverses::default(),
                encoding: None,
                before,
                after: self.selections.clone(),
                effect: Some(effect),
            });
        } else {
            let entry = self.undo.last_mut().expect("edit transaction");
            entry.effect = Some(effect);
        }
        edits
    }

    fn transact(
        &mut self,
        edits: Vec<(Range<usize>, Arc<str>)>,
        mut selections: Option<Vec<Selection>>,
        kind: EditKind,
    ) -> Vec<Edit> {
        if self.is_fixed && !edits.is_empty() {
            return Vec::new();
        }
        let group = match kind {
            EditKind::Typing(now) => {
                if edits.iter().any(|(range, text)| {
                    text.starts_with(|ch: char| !ch.is_whitespace())
                        && self
                            .buffer
                            .char_before(range.start)
                            .is_some_and(char::is_whitespace)
                }) {
                    self.break_typing();
                }
                self.last_typed
                    .is_some_and(|last| now.duration_since(last) < Duration::from_millis(300))
            }
            EditKind::Continued => {
                self.break_typing();
                self.undo.last().is_some_and(|top| top.effect.is_none())
            }
            EditKind::Command
            | EditKind::Clipboard
            | EditKind::RawReorder
            | EditKind::Figure
            | EditKind::Source => {
                self.break_typing();
                false
            }
        };

        let before = self.selections.clone();
        let encoding = self.encoding.clone();
        let (edits, text) = if edits.is_empty() {
            (Vec::new(), Inverses::default())
        } else {
            let fusions = if matches!(kind, EditKind::RawReorder) {
                // A row move already planned the exact raw result.
                Vec::new()
            } else {
                self.edit_encoding(&edits)
            };
            let result = self.buffer.edit(edits, &fusions);
            if !fusions.is_empty() {
                let adjust = |at| at - fusions.partition_point(|&offset| offset < at);
                for selection in selections.iter_mut().flatten() {
                    selection.anchor = adjust(selection.anchor);
                    selection.head = adjust(selection.head);
                }
            }
            if let EditKind::Typing(now) = kind {
                self.last_typed = Some(now);
            }
            self.redo.clear();
            result
        };

        if let Some(selections) = selections {
            self.store_selections(selections, Affinity::After);
            if matches!(kind, EditKind::Figure) {
                self.selections.affinity = Affinity::Before;
                self.selections.figure = true;
            }
        } else {
            self.store_selections(self.selections(), self.affinity());
        }
        if !text.is_empty() {
            if group {
                let top = self.undo.last_mut().expect("grouped edit");
                top.text.append(text);
                top.after.clone_from(&self.selections);
                if let Some((_, after)) = &mut top.encoding {
                    after.clone_from(&self.encoding);
                } else if encoding != self.encoding {
                    top.encoding = Some((encoding, self.encoding.clone()));
                }
            } else {
                self.undo.push(HistoryEntry {
                    text,
                    encoding: (encoding != self.encoding)
                        .then(|| (encoding, self.encoding.clone())),
                    before,
                    after: self.selections.clone(),
                    effect: None,
                });
            }
        } else if matches!(kind, EditKind::Clipboard) && before.ranges != self.selections.ranges {
            self.redo.clear();
            self.undo.push(HistoryEntry {
                text: Inverses::default(),
                encoding: None,
                before,
                after: self.selections.clone(),
                effect: None,
            });
        }
        edits
    }

    /// Whether the last change was to the fields, and they are still as it left them.
    pub(crate) fn field_history_matches(&self, fields: &Fields, redo: bool) -> bool {
        let stack = if redo { &self.redo } else { &self.undo };
        let entry = stack.last().filter(|entry| entry.text.is_empty());
        let Some(HistoryEffect::Fields { before, after }) =
            entry.and_then(|entry| entry.effect.as_ref())
        else {
            return false;
        };
        let expected = if redo { before } else { after };
        expected.as_ref() == fields
    }

    pub(crate) fn linked_history(&self, redo: bool) -> Option<Rc<dyn Any>> {
        let stack = if redo { &self.redo } else { &self.undo };
        match stack.last()?.effect.as_ref()? {
            HistoryEffect::Linked(group) => Some(group.clone()),
            _ => None,
        }
    }

    pub(crate) fn add_fields_to_last_edit(&mut self, before: Arc<Fields>, after: Arc<Fields>) {
        let entry = self.undo.last_mut().expect("edit transaction");
        debug_assert!(entry.effect.is_none());
        entry.effect = Some(HistoryEffect::Fields { before, after });
    }

    pub(crate) fn link_last_edit(&mut self, group: Rc<dyn Any>) {
        let entry = self.undo.last_mut().expect("linked edit transaction");
        debug_assert!(entry.effect.is_none());
        entry.effect = Some(HistoryEffect::Linked(group));
    }

    pub fn undo_or_redo(&mut self, redo: bool) -> (Vec<Edit>, bool, Option<HistoryEffect>) {
        if self.is_fixed {
            return (Vec::new(), false, None);
        }
        self.break_typing();
        let stack = if redo { &mut self.redo } else { &mut self.undo };
        let Some(mut entry) = stack.pop() else {
            return (Vec::new(), false, None);
        };
        let (edits, text) = self.buffer.reverse(entry.text);
        entry.text = text;
        if let Some((before, after)) = &entry.encoding {
            self.encoding = if redo { after.clone() } else { before.clone() };
        }
        let changed_encoding = entry.encoding.is_some();
        let effect = entry.effect.clone();
        if redo {
            self.selections.clone_from(&entry.after);
            self.undo.push(entry);
        } else {
            self.selections.clone_from(&entry.before);
            self.redo.push(entry);
        }
        (edits, changed_encoding, effect)
    }
}

// One entry per normalized buffer row, including the unterminated final row.
pub(super) fn raw_lines(raw: &str) -> Vec<(usize, Ending)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (at, ending) in Ending::in_source(raw) {
        lines.push((start, ending));
        start = at + ending.bytes().len();
    }
    let first = lines.first().map_or(Ending::Lf, |(_, ending)| *ending);
    lines.push((start, first));
    lines
}

// The first supplied selection is primary. Conflicting replacements are merged
// in source order while retaining the direction and priority of the primary.
fn ordered(selections: impl IntoIterator<Item = Selection>) -> Vec<(usize, Selection)> {
    let mut selections: Vec<_> = selections.into_iter().enumerate().collect();
    if selections.is_empty() {
        selections.push((0, Selection::caret(0)));
    }
    selections.sort_unstable_by_key(|&(_, s)| (s.range().start, s.range().end));
    let mut ordered: Vec<(usize, Selection)> = Vec::with_capacity(selections.len());
    for (priority, selection) in selections {
        if let Some((prev_priority, previous)) = ordered.last_mut() {
            let prev = previous.range();
            let next = selection.range();
            if next.start < prev.end || next.start == prev.start {
                let end = prev.end.max(next.end);
                let preferred = if priority < *prev_priority {
                    selection
                } else {
                    *previous
                };
                *prev_priority = priority.min(*prev_priority);
                *previous = if preferred.anchor > preferred.head {
                    Selection {
                        anchor: end,
                        head: prev.start,
                    }
                } else {
                    Selection {
                        anchor: prev.start,
                        head: end,
                    }
                };
                continue;
            }
        }
        ordered.push((priority, selection));
    }
    ordered
}

pub(crate) fn grapheme(buffer: &Buffer, offset: usize, forward: bool) -> usize {
    let row = buffer.offset_to_point(offset).row;
    let start = buffer.point_to_offset(crate::buffer::Point::new(row, 0));
    let end = start + buffer.line_len(row) as usize;
    if forward && offset == end {
        return (offset + 1).min(buffer.len());
    }
    if !forward && offset == start {
        return offset.saturating_sub(1);
    }
    let line: String = buffer.text_for_range(start..end).collect();
    if forward {
        line.grapheme_indices(true)
            .map(|(i, _)| start + i)
            .find(|&index| index > offset)
            .unwrap_or(end)
    } else {
        line.grapheme_indices(true)
            .map(|(i, _)| start + i)
            .take_while(|&index| index < offset)
            .last()
            .unwrap_or(start)
    }
}
