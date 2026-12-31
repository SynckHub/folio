use std::{cell::RefCell, collections::HashMap, io, path::Path, rc::Rc, sync::Arc};

use folio_editor::{
    Contents, ContentsLine, FolioReferences, LabelTarget, Selection, StructureChange,
};
use folio_format::{
    AllExpanded, ClauseCounter, ContentsEntry, ContentsPart, Document, Fields, Lists, Node,
    NumberingStyle, commands, parse, written_numbers,
};
use folio_package::{Folio, FolioDocument, PartKind};
use gpui_kit::*;
use slide_format::Deck;

use super::{Overlay, PickerKind, Workspace, member_edit::ClosedMemberEdit};
use crate::{
    commands::Command,
    document_view::DiskStamp,
    documents::{DocumentView, Mode},
    footnote::FootnoteReference,
    formatting::relocate,
    l10n::tr,
    structure::preserve_selections,
};

pub(crate) struct FolioMembers {
    stamp: DiskStamp,
    members: Vec<StoredMember>,
    parts: Vec<StoredPart>,
}

struct StoredMember {
    entry: FolioDocument,
    syntax: Document,
    footnotes: usize,
    display: RefCell<Option<MemberLabels>>,
}

struct MemberLabels {
    revision: Option<(EntityId, u64)>,
    lists: Arc<Lists>,
    before: ClauseCounter,
    after: ClauseCounter,
    labels: Vec<(String, LabelTarget)>,
}

pub(crate) struct Member<'a> {
    pub entry: &'a FolioDocument,
    pub syntax: &'a Document,
    pub tab: Option<&'a Entity<DocumentView>>,
    footnotes: usize,
    display: &'a RefCell<Option<MemberLabels>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceRevision {
    Open(EntityId, u64),
    Package(DiskStamp),
}

impl SourceRevision {
    fn open(tab: &Entity<DocumentView>, cx: &App) -> Self {
        Self::Open(tab.entity_id(), tab.read(cx).syntax.revision)
    }
}

#[derive(Clone)]
pub(crate) struct ReferenceTarget {
    pub file: Option<String>,
    pub member: Option<SharedString>,
    pub start: usize,
    pub text: SharedString,
    pub label: Option<SharedString>,
    revision: SourceRevision,
}

/// A part of the folio, as its table of contents sees it.
struct StoredPart {
    entry: FolioDocument,
    /// That of a presentation as it was saved.
    deck: Option<Deck>,
}

/// What the table of contents lists, with the file that each entry is in.
fn listed(
    members: &[Member<'_>],
    parts: &[StoredPart],
    decks: &[(&str, &Deck)],
    cx: &App,
) -> Vec<(ContentsEntry, String)> {
    let Some(tab) = members.iter().find_map(|member| member.tab) else {
        return Vec::new();
    };
    let fields = tab.read(cx).field_values(cx);
    let titles = decks.iter();
    let titles: HashMap<_, _> = titles
        .map(|(file, deck)| (*file, crate::slides::printed_titles(deck, &fields)))
        .collect();
    let lists = lists(members, cx);
    let written = members.iter().map(|member| member.syntax);
    let made = AllExpanded::of(written, &|from| lists.get(from).cloned());
    let place = |file: &str| {
        members
            .iter()
            .position(|member| member.entry.file() == file)
    };
    let seen: Vec<_> = parts
        .iter()
        .map(|part| {
            let file = part.entry.file();
            let document = place(file).map(|index| made.document(index, members[index].syntax));
            match (document, part.entry.is_listed(), part.entry.kind()) {
                (Some(document), true, _) => ContentsPart::Document(document),
                (None, true, PartKind::Sheet | PartKind::Slides) => {
                    ContentsPart::Named(part.entry.name(), titles.get(file).map_or(&[], |all| all))
                }
                (document, ..) => ContentsPart::Unlisted(document),
            }
        })
        .collect();
    let entries = folio_format::contents(&seen, &fields).unwrap_or_default();
    let entries = entries.into_iter().map(|mut entry| {
        let file = parts[entry.part].entry.file().to_owned();
        if let Some(index) = place(&file) {
            entry.start = made.old(index, entry.start);
        }
        (entry, file)
    });
    entries.collect()
}

impl Workspace {
    pub(crate) fn members<'a>(&'a self, root: &Path, cx: &'a App) -> Vec<Member<'a>> {
        let open: HashMap<_, _> = self
            .tabs
            .entries()
            .iter()
            .filter_map(|tab| {
                let view = tab.read(cx);
                (view.folio_path().as_deref() == Some(root))
                    .then(|| Some((view.document_file()?, tab)))
                    .flatten()
            })
            .collect();
        self.folio_members
            .get(root)
            .into_iter()
            .flat_map(|folio| &folio.members)
            .map(|stored| {
                let tab = open.get(stored.entry.file()).copied();
                let (syntax, footnotes) = tab.map_or((&stored.syntax, stored.footnotes), |tab| {
                    let view = tab.read(cx);
                    (&view.syntax.document, view.footnotes)
                });
                Member {
                    entry: &stored.entry,
                    syntax,
                    tab,
                    footnotes,
                    display: &stored.display,
                }
            })
            .collect()
    }

    pub(crate) fn following_documents<'a>(
        &'a self,
        tab: &Entity<DocumentView>,
        cx: &'a App,
    ) -> Vec<&'a Document> {
        let Some(root) = tab.read(cx).folio_path() else {
            return Vec::new();
        };
        self.members(&root, cx)
            .into_iter()
            .skip_while(|member| member.tab != Some(tab))
            .skip(1)
            .map(|member| member.syntax)
            .collect()
    }

    /// Cache package syntax on package changes. Buffer edits reuse it and the
    /// incremental syntax trees of open members.
    pub(crate) fn sync_folio_projections(&mut self, root: &Path, cx: &mut Context<Self>) {
        if !self
            .tabs
            .entries()
            .iter()
            .any(|tab| tab.read(cx).folio_path().as_deref() == Some(root))
        {
            self.folio_members.remove(root);
            self.terms.remove(root);
            self.pages.remove(root);
            return;
        }
        let loaded = (|| -> io::Result<_> {
            let stamp = DiskStamp::read(root)?;
            if self
                .folio_members
                .get(root)
                .is_some_and(|folio| folio.stamp == stamp)
            {
                return Ok(None);
            }
            let folio = Folio::open(root)?;
            let members = folio
                .documents()
                .iter()
                .map(|entry| {
                    let syntax = parse(&folio.document_text(entry.file())?);
                    Ok(StoredMember {
                        entry: entry.clone(),
                        footnotes: syntax.footnotes().count(),
                        syntax,
                        display: RefCell::new(None),
                    })
                })
                .collect::<io::Result<_>>()?;
            let parts = folio.parts().iter().map(|entry| {
                let deck = match entry.kind() {
                    PartKind::Slides => Some(Deck::parse(&folio.document_text(entry.file())?)),
                    _ => None,
                };
                Ok(StoredPart {
                    entry: entry.clone(),
                    deck,
                })
            });
            let parts = parts.collect::<io::Result<_>>()?;
            Ok(Some(FolioMembers {
                stamp: DiskStamp::Present(folio.file_stamp()),
                members,
                parts,
            }))
        })();
        if let Ok(Some(folio)) = loaded {
            self.folio_members.insert(root.to_owned(), folio);
        }
        self.refresh_folio_projections(root, cx);
        self.refresh_output(true, cx);
    }

    pub(super) fn refresh_folio_projections(&mut self, root: &Path, cx: &mut Context<Self>) {
        self.schedule_terms(root, cx);
        self.schedule_pages(root, cx);
        self.refresh_output(false, cx);
        let members = self.members(root, cx);
        if members.is_empty() {
            return;
        }
        let mut updates = Vec::new();
        let mut labels = HashMap::new();
        let mut counter = ClauseCounter::new(numbering_style(&members, cx));
        let lists = lists(&members, cx);
        let mut notes = 0;
        for (index, member) in members.iter().enumerate() {
            if let Some(tab) = member.tab {
                let editor = tab.read(cx).editor.clone();
                updates.push((index, editor, counter.clone(), notes));
            }
            notes += member.footnotes;
            if members.len() == 1 {
                continue;
            }
            let revision = member
                .tab
                .map(|tab| (tab.entity_id(), tab.read(cx).syntax.revision));
            let mut display = member.display.borrow_mut();
            let display = match display.as_ref() {
                Some(display)
                    if display.revision == revision
                        && display.before == counter
                        && Arc::ptr_eq(&display.lists, &lists) =>
                {
                    counter.clone_from(&display.after);
                    display
                }
                _ => {
                    let before = counter.clone();
                    let labels = numbered_labels(member.syntax, &lists, &mut counter)
                        .map(|(label, node, number)| {
                            (
                                label.to_owned(),
                                LabelTarget::new(
                                    Some(member.entry.file()),
                                    member.syntax.source(),
                                    node,
                                    number.as_deref(),
                                ),
                            )
                        })
                        .collect();
                    display.insert(MemberLabels {
                        revision,
                        lists: lists.clone(),
                        before,
                        after: counter.clone(),
                        labels,
                    })
                }
            };
            for (label, target) in &display.labels {
                labels
                    .entry(label.clone())
                    .or_insert_with(|| target.clone());
            }
        }

        let labels = Rc::new(labels);
        let updates: Vec<_> = updates
            .into_iter()
            .map(|(index, editor, before, notes)| {
                let references = (members.len() > 1).then(|| FolioReferences {
                    file: members[index].entry.file().to_owned(),
                    before,
                    labels: labels.clone(),
                });
                (editor, references, notes)
            })
            .collect();
        for (editor, references, notes) in updates {
            editor.update(cx, |editor, cx| {
                editor.set_folio_references(references, cx);
                editor.set_footnotes_before(notes, cx);
            });
        }
        self.refresh_contents(root, cx);
    }

    /// Show the table of contents in the document that holds it, with the
    /// pages as of the last layout.
    pub(crate) fn refresh_contents(&mut self, root: &Path, cx: &mut Context<Self>) {
        let members = self.members(root, cx);
        let entries = self.contents_entries(root, &members, cx);
        let home = members
            .iter()
            .position(|member| member.syntax.contents_line().is_some());
        let mut pages = self.pages.get(root).map(|pages| pages.contents());
        let mut lines = Vec::new();
        for in_file in entries.chunk_by(|(_, one), (_, next)| one == next) {
            let found = pages.as_mut().and_then(|pages| pages.get(&in_file[0].1));
            // While a layout for a changed list is on its way there are none.
            let found = found.filter(|found| found.len() == in_file.len());
            for (index, (entry, _)) in in_file.iter().enumerate() {
                lines.push(ContentsLine {
                    level: entry.level,
                    text: match &entry.number {
                        Some(number) => format!("{number} {}", entry.title),
                        None => entry.title.clone(),
                    }
                    .into(),
                    page: found.map(|found| found[index]),
                });
            }
        }
        let lines: Rc<[ContentsLine]> = lines.into();
        let editors: Vec<_> = members
            .iter()
            .enumerate()
            .filter_map(|(index, member)| {
                let contents = if home.is_some_and(|home| index > home) {
                    Contents::Elsewhere
                } else {
                    Contents::Here(lines.clone())
                };
                Some((member.tab?.read(cx).editor.clone(), contents))
            })
            .collect();
        for (editor, contents) in editors {
            editor.update(cx, |editor, cx| editor.set_contents(contents, cx));
        }
    }

    fn contents_entries(
        &self,
        root: &Path,
        members: &[Member<'_>],
        cx: &App,
    ) -> Vec<(ContentsEntry, String)> {
        let folio = self.folio_members.get(root);
        folio.map_or_else(Vec::new, |folio| {
            listed(members, &folio.parts, &self.decks(root, cx), cx)
        })
    }

    /// The parts of a folio that has a document or a presentation open, in their order.
    pub(crate) fn known_parts(
        &self,
        root: &Path,
    ) -> Option<impl Iterator<Item = &FolioDocument> + use<'_>> {
        let folio = self.folio_members.get(root)?;
        Some(folio.parts.iter().map(|part| &part.entry))
    }

    /// The presentations of a folio by their files, as they are now.
    pub(crate) fn decks<'a>(&'a self, root: &Path, cx: &'a App) -> Vec<(&'a str, &'a Deck)> {
        let parts = self.folio_members.get(root).into_iter();
        let parts = parts.flat_map(|folio| &folio.parts);
        let open = self.tabs.entries().iter().map(|tab| tab.read(cx));
        let open: Vec<_> = open
            .filter(|view| view.is_slides() && view.folio_path().as_deref() == Some(root))
            .collect();
        parts
            .filter_map(|part| {
                let file = part.entry.file();
                let mut open = open.iter();
                let open = open.find(|view| view.document_file().as_deref() == Some(file));
                let deck = open.and_then(|view| view.deck()).or(part.deck.as_ref())?;
                Some((file, deck))
            })
            .collect()
    }

    /// Insert the table of contents, or show the one the folio already has.
    pub(super) fn insert_contents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let root = tab.read(cx).folio_path();
        if root.is_some_and(|root| self.go_to_contents(&root, window, cx)) {
            return;
        }
        tab.update(cx, |document, cx| {
            document.format(Command::InsertContents, window, cx)
        });
    }

    /// Go to the table of contents the folio has, if it has one.
    pub(crate) fn go_to_contents(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let found = self.members(root, cx).iter().find_map(|member| {
            let (line, _) = member.syntax.contents_line()?;
            let file = member.entry.file().to_owned();
            Some((file, line.span().start, member.tab.is_some()))
        });
        let Some((file, start, open)) = found else {
            return false;
        };
        self.show_range(root, &file, start..start, open, window, cx);
        self.status = Some(tr("contents-already-here"));
        cx.notify();
        true
    }

    /// Go to the heading or clause an entry of the table of contents names.
    pub(super) fn follow_contents(
        &mut self,
        origin: EntityId,
        entry: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self
            .tabs
            .get(origin)
            .and_then(|tab| tab.read(cx).folio_path())
        else {
            return;
        };
        let members = self.members(&root, cx);
        let entries = self.contents_entries(&root, &members, cx);
        let Some((entry, file)) = entries.into_iter().nth(entry) else {
            return;
        };
        let member = members.iter().find(|member| member.entry.file() == file);
        if let Some(member) = member {
            let open = member.tab.is_some();
            return self.show_range(&root, &file, entry.start..entry.start, open, window, cx);
        }
        self.show_part(&root, &file, window, cx);
        let slides = self.tabs.active().cloned();
        if let Some(tab) = slides.filter(|tab| tab.read(cx).is_slides())
            && let Some(slide) = tab.read(cx).printed_slide(entry.start)
        {
            self.show_slide(&tab, slide, window, cx);
        }
    }

    /// Go to the target of a reference in a footnote.
    pub(super) fn follow_note_reference(
        &mut self,
        tab: &Entity<DocumentView>,
        reference: &FootnoteReference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = reference.label.as_str();
        if let Some(file) = &reference.file {
            return self.browse(window, cx, |workspace, window, cx| {
                workspace.follow_reference(tab.entity_id(), file, label, window, cx);
            });
        }
        let target = tab
            .read(cx)
            .syntax
            .document
            .labels()
            .find_map(|(name, node)| (name == label).then(|| node.span().start));
        if let Some(at) = target {
            let caret = Selection::caret(at);
            self.jump_to_tab(tab.entity_id(), Mode::RichText, caret, window, cx);
        }
    }

    pub(super) fn follow_reference(
        &mut self,
        origin: EntityId,
        file: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self
            .tabs
            .get(origin)
            .and_then(|tab| tab.read(cx).folio_path())
        else {
            return;
        };
        let Some(id) = self.open_folio_document(&root, file, window, cx) else {
            return;
        };
        let target = self
            .tabs
            .get(id)
            .unwrap()
            .read(cx)
            .syntax
            .document
            .labels()
            .find_map(|(name, node)| (name == label).then(|| node.span().start));
        if let Some(at) = target {
            self.jump_to_tab(id, Mode::RichText, Selection::caret(at), window, cx);
        }
    }
}

impl Workspace {
    /// Open a document of a folio with a range selected. The range is in the
    /// editor's text when the document was already `open`, else in its bytes.
    pub(crate) fn show_range(
        &mut self,
        root: &Path,
        file: &str,
        range: std::ops::Range<usize>,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.open_folio_document(root, file, window, cx) else {
            return;
        };
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let view = tab.read(cx);
        let mode = match view.mode {
            Mode::Output => Mode::RichText,
            mode => mode,
        };
        let editor = view.editor.clone();
        let range = if open {
            Some(range)
        } else {
            let editor = editor.read(cx);
            let raw = String::from_utf8(editor.bytes()).expect("UTF-8 editor");
            let offsets = editor.source_offsets(&raw);
            offsets
                .to_buffer(range.start)
                .zip(offsets.to_buffer(range.end))
                .map(|(start, end)| start..end)
        };
        if let Some(range) = range {
            let selection = Selection {
                anchor: range.start,
                head: range.end,
            };
            self.jump_to_tab(id, mode, selection, window, cx);
        }
        editor.read(cx).focus_handle(cx).focus(window, cx);
    }
}

fn append_targets(
    targets: &mut Vec<ReferenceTarget>,
    syntax: &Document,
    fields: &Fields,
    lists: &Lists,
    counter: &mut ClauseCounter,
    entry: Option<&FolioDocument>,
    revision: SourceRevision,
    labels: &mut HashMap<String, (Option<String>, usize)>,
) {
    let file = entry.map(|entry| entry.file().to_owned());
    let by_offset: HashMap<_, _> = syntax
        .labels()
        .map(|(label, node)| {
            let start = node.span().start;
            labels
                .entry(label.to_owned())
                .or_insert_with(|| (file.clone(), start));
            (start, label)
        })
        .collect();
    for (start, (_, text, _)) in
        crate::outline::entries_with_numbering(syntax, fields, lists, counter)
    {
        let label = by_offset.get(&start).copied();
        if label.is_some_and(|label| {
            let (first_file, first_start) = &labels[label];
            *first_file != file || *first_start != start
        }) {
            continue;
        }
        targets.push(ReferenceTarget {
            file: file.clone(),
            member: entry.map(|entry| SharedString::from(entry.name().to_owned())),
            start,
            text: text.into(),
            label: label.map(|label| format!("#{label}").into()),
            revision,
        });
    }
}

impl Workspace {
    pub(super) fn open_cross_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let root = tab.read(cx).folio_path();
        if let Some(root) = &root {
            self.sync_folio_projections(root, cx);
        }
        let view = tab.read(cx);
        let fields = view.field_values(cx);
        let mut targets = Vec::new();
        let mut labels = HashMap::new();
        let lists = view.editor.read(cx).records();
        let mut counter = ClauseCounter::new(fields.numbering_style());
        let members = root
            .as_deref()
            .map_or_else(Vec::new, |root| self.members(root, cx));
        if members.is_empty() {
            append_targets(
                &mut targets,
                &view.syntax.document,
                &fields,
                lists,
                &mut counter,
                None,
                SourceRevision::open(&tab, cx),
                &mut labels,
            );
        } else {
            let stamp = self.folio_members[root.as_deref().unwrap()].stamp;
            for member in members {
                append_targets(
                    &mut targets,
                    member.syntax,
                    &fields,
                    lists,
                    &mut counter,
                    Some(member.entry),
                    member.tab.map_or(SourceRevision::Package(stamp), |tab| {
                        SourceRevision::open(tab, cx)
                    }),
                    &mut labels,
                );
            }
        }
        self.open_picker(PickerKind::References, window, cx);
        if let Some(Overlay::Picker(picker)) = &mut self.overlay {
            picker.targets = targets;
        }
    }

    pub(crate) fn insert_cross_reference(
        &mut self,
        target: &ReferenceTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let view = tab.read(cx);
        let root = view.folio_path();
        let members = root
            .as_deref()
            .map_or_else(Vec::new, |root| self.members(root, cx));
        let destination = target
            .file
            .as_deref()
            .and_then(|file| members.iter().find(|member| member.entry.file() == file));
        let revision = match (destination, target.file.as_ref()) {
            (Some(member), _) => member.tab.map_or_else(
                || {
                    root.as_deref()
                        .and_then(|root| DiskStamp::read(root).ok())
                        .map(SourceRevision::Package)
                },
                |tab| Some(SourceRevision::open(tab, cx)),
            ),
            (None, None) => Some(SourceRevision::open(&tab, cx)),
            (None, Some(_)) => None,
        };
        if revision != Some(target.revision) {
            self.status = Some(tr("reference-target-changed"));
            cx.notify();
            return;
        }
        let taken = |label: &str| {
            members
                .iter()
                .any(|member| member.syntax.labels().any(|(name, _)| name == label))
        };
        if let Some(label) = target
            .label
            .as_deref()
            .and_then(|label| label.strip_prefix('#'))
            && let Some((file, start)) = members.iter().find_map(|member| {
                let (_, node) = member.syntax.labels().find(|(name, _)| *name == label)?;
                Some((member.entry.file(), node.span().start))
            })
            && (target.file.as_deref() != Some(file) || start != target.start)
        {
            self.status = Some(tr("reference-target-changed"));
            cx.notify();
            return;
        }
        let selections = view.format_selections(cx);
        let external = destination.filter(|member| member.tab != Some(&tab));
        let in_footnote = view.footnote.is_some();
        let other = external.map_or_else(
            || in_footnote.then_some(&view.syntax.document),
            |member| Some(member.syntax),
        );
        let (mut reference, label) = match other {
            Some(other) => commands::insert_member_cross_reference(
                view.text_target().0,
                selections[0],
                other,
                target.start,
                taken,
            ),
            None => (
                commands::insert_cross_reference(
                    &view.syntax.document,
                    selections[0],
                    target.start,
                    taken,
                ),
                commands::Change {
                    edits: Vec::new(),
                    selections: Vec::new(),
                },
            ),
        };
        reference
            .selections
            .extend(
                selections
                    .iter()
                    .skip(1)
                    .map(|selection| commands::Selection {
                        anchor: relocate(&reference.edits, selection.anchor, true),
                        head: relocate(&reference.edits, selection.head, true),
                    }),
            );
        let footnote = tab.clone();
        let own = if in_footnote && external.is_none() {
            label.edits.clone()
        } else {
            Vec::new()
        };
        let mut open = Vec::new();
        let reference = if in_footnote {
            Some(reference)
        } else {
            open.push((tab.clone(), StructureChange::new(reference)));
            None
        };
        let mut closed = None;
        if !own.is_empty() {
            let selections = tab.read(cx).editor.read(cx).selections();
            let change = preserve_selections(label, selections);
            open.push((tab, StructureChange::new(change)));
        } else if !label.edits.is_empty() {
            let member = destination.expect("external label edit");
            if let Some(tab) = member.tab {
                let change = preserve_selections(label, tab.read(cx).editor.read(cx).selections());
                open.push((tab.clone(), StructureChange::new(change)));
            } else {
                let root = root.as_deref().expect("package member");
                match self.closed_edits(root, [(member, label.edits)]) {
                    Ok((folio, edits)) => closed = Some((root, folio, edits)),
                    Err(error) => {
                        self.file_error(root, error, cx);
                        return;
                    }
                }
            }
        }
        self.apply_member_edits(open, closed, window, cx);
        if let Some(reference) = reference {
            footnote.update(cx, |view, cx| {
                view.change_footnote(reference, &own, window, cx)
            });
        }
    }

    fn closed_edits<'a>(
        &self,
        root: &Path,
        edits: impl IntoIterator<Item = (&'a Member<'a>, Vec<(std::ops::Range<usize>, String)>)>,
    ) -> io::Result<(Folio, Vec<ClosedMemberEdit>)> {
        let folio = Folio::open(root)?;
        if self
            .folio_members
            .get(root)
            .is_none_or(|members| members.stamp != DiskStamp::Present(folio.file_stamp()))
        {
            return Err(folio_package::PackageError::StaleArchive.into());
        }
        let edits = edits
            .into_iter()
            .map(|(member, edits)| {
                ClosedMemberEdit::new(&folio, member.entry, member.syntax.source(), &edits)
            })
            .collect::<io::Result<_>>()?;
        Ok((folio, edits))
    }
}

/// Open members share one set of field values. Without one, nothing displays.
fn numbering_style(members: &[Member<'_>], cx: &App) -> NumberingStyle {
    members
        .iter()
        .find_map(|member| member.tab)
        .map(|tab| tab.read(cx).field_values(cx).numbering_style())
        .unwrap_or_default()
}

/// What the sheets have for the text that repeats, which the open members share too.
fn lists(members: &[Member<'_>], cx: &App) -> Arc<Lists> {
    let tab = members.iter().find_map(|member| member.tab);
    tab.map_or_else(Arc::default, |tab| {
        tab.read(cx).editor.read(cx).records().clone()
    })
}

/// Carry the counter through every clause and format numbers only for labels.
fn numbered_labels<'a>(
    doc: &'a Document,
    lists: &Lists,
    counter: &mut ClauseCounter,
) -> impl Iterator<Item = (&'a str, Node<'a>, Option<String>)> {
    let mut numbers = written_numbers(doc, lists, counter);
    doc.labels()
        .map(move |(label, node)| (label, node, numbers.remove(&node.span().start)))
}

pub(crate) fn label_numbers<'a>(
    documents: impl IntoIterator<Item = &'a Document>,
    lists: &Lists,
    style: &NumberingStyle,
) -> HashMap<&'a str, (usize, Option<String>)> {
    let mut counter = ClauseCounter::new(style.clone());
    let mut labels = HashMap::new();
    for (index, doc) in documents.into_iter().enumerate() {
        for (label, _, number) in numbered_labels(doc, lists, &mut counter) {
            labels.entry(label).or_insert((index, number));
        }
    }
    labels
}

impl Workspace {
    pub(crate) fn apply_numbering_change(
        &mut self,
        tab: Entity<DocumentView>,
        change: StructureChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if change.is_empty() {
            return;
        }
        let view = tab.read(cx);
        let root = view.folio_path();
        let members = root
            .as_deref()
            .map_or_else(Vec::new, |root| self.members(root, cx));
        let closed_result = || {
            let Some(index) = members.iter().position(|member| member.tab == Some(&tab)) else {
                return Ok((Vec::new(), None));
            };
            if members.len() < 2 {
                return Ok((Vec::new(), None));
            }
            let mut source = view.syntax.document.source().to_owned();
            for (range, replacement) in change.edits().iter().rev() {
                source.replace_range(range.clone(), replacement);
            }
            let updated = parse(&source);
            let style = view.field_values(cx).numbering_style();
            let lists = view.editor.read(cx).records();
            let before = label_numbers(members.iter().map(|member| member.syntax), lists, &style);
            let after =
                label_numbers(
                    members.iter().enumerate().map(|(i, member)| {
                        if i == index { &updated } else { member.syntax }
                    }),
                    lists,
                    &style,
                );
            let mut open = Vec::new();
            let mut closed = Vec::new();
            for member in &members {
                if member.tab == Some(&tab) {
                    continue;
                }
                let edits: Vec<_> = member
                    .syntax
                    .cross_references()
                    .filter_map(|reference| {
                        let text = reference.text?;
                        let (old_member, old) = before.get(reference.target)?;
                        let (new_member, new) = after.get(reference.target)?;
                        if old_member != new_member {
                            return None;
                        }
                        let replacement = commands::renumber_reference(
                            text.text(),
                            old.as_deref()?,
                            new.as_deref()?,
                        )?;
                        Some((text.span(), replacement.to_owned()))
                    })
                    .collect();
                if edits.is_empty() {
                    continue;
                }
                if let Some(tab) = member.tab {
                    let change = preserve_selections(
                        commands::Change {
                            edits,
                            selections: Vec::new(),
                        },
                        tab.read(cx).editor.read(cx).selections(),
                    );
                    open.push((tab.clone(), StructureChange::new(change)));
                } else {
                    closed.push((member, edits));
                }
            }
            let archive = if closed.is_empty() {
                None
            } else {
                let root = root.as_deref().expect("package member");
                let (folio, edits) = self.closed_edits(root, closed)?;
                Some((root, folio, edits))
            };
            Ok((open, archive))
        };
        match closed_result() {
            Ok((mut open, closed)) => {
                open.insert(0, (tab, change));
                self.apply_member_edits(open, closed, window, cx);
            }
            Err(error) => self.file_error(root.as_deref().expect("package member"), error, cx),
        }
    }
}
