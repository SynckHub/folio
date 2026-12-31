use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use folio_editor::{Anchor, Editor, ReviewMark, normalized_source};
use folio_format::{
    Document, Fields,
    compare::{
        Change, ChangeKind, Comparison, ComparisonCache, apply, apply_renumbered, replace, revert,
        revert_renumbered, shifted,
    },
};
use folio_package::{Folio, FolioArchive};
use gpui_kit::{ScrollHandle, SharedString};

use crate::{
    agent::{clause_at, clause_label},
    documents::{is_package, path_name},
    file_commands::read_word,
    l10n::{key, tr, tr_args},
};

pub(crate) struct ReviewFile {
    pub name: SharedString,
    pub source: Option<Vec<u8>>,
    /// What did not come from a Word file.
    pub losses: Vec<folio_docx::Loss>,
    pub package: PackageChanges,
}

#[derive(Default)]
pub(crate) struct ReviewNotes {
    pub missing_member: bool,
    pub package: PackageChanges,
}

#[derive(Default)]
pub(crate) struct PackageChanges {
    pub documents: bool,
    pub order: bool,
    pub names: bool,
    pub pages: bool,
    pub fields: bool,
    pub assets: bool,
}

impl PackageChanges {
    pub fn labels(&self) -> impl Iterator<Item = SharedString> {
        [
            (self.documents, key("review-package-documents")),
            (self.order, key("review-package-order")),
            (self.names, key("review-package-names")),
            (self.pages, key("review-package-pages")),
            (self.fields, key("review-package-fields")),
            (self.assets, key("review-package-assets")),
        ]
        .into_iter()
        .filter(|(changed, _)| *changed)
        .map(|(_, label)| tr(label))
    }
}

pub(crate) struct ReviewTarget {
    pub root: PathBuf,
    pub id: String,
    pub fields: Arc<Fields>,
    pub siblings: HashMap<String, Vec<u8>>,
}

/// The text of a Word file to compare a document with: that of the same document if the file has
/// as many as the folio, or all of it.
fn word_text(import: &folio_docx::Import, target: Option<&ReviewTarget>) -> io::Result<String> {
    let texts: Vec<_> = import.texts().collect();
    if let Some(target) = target {
        let folio = Folio::open(&target.root)?;
        let documents = folio.documents();
        let at = documents.iter().position(|entry| entry.id() == target.id);
        if let Some(at) = at.filter(|_| documents.len() == texts.len()) {
            return Ok(texts[at].to_owned());
        }
    }
    Ok(texts.join("[page break]\n"))
}

impl ReviewFile {
    pub fn head(path: &Path, target: Option<&ReviewTarget>) -> io::Result<Option<Self>> {
        git_head(path)?
            .map(|bytes| Self::version(tr("review-head"), path, bytes, target))
            .transpose()
    }

    pub fn open(path: &Path, target: Option<&ReviewTarget>) -> io::Result<Self> {
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
        let name = path_name(path);
        if crate::file_commands::is_word_path(path) {
            let import = read_word(path)?;
            Ok(Self {
                name,
                source: Some(word_text(&import, target)?.into_bytes()),
                losses: import.losses,
                package: PackageChanges::default(),
            })
        } else if is_package(path) {
            let folio = Folio::open(path)?;
            Self::folio(name, folio.archive().expect("opened a .folio"), target)
        } else if ["fdoc", "txt", "md"]
            .into_iter()
            .any(|ext| extension.eq_ignore_ascii_case(ext))
        {
            Self::text(name, fs::read(path)?)
        } else {
            Err(io::Error::other(tr("unsupported-path").to_string()))
        }
    }

    pub fn version(
        name: SharedString,
        path: &Path,
        bytes: Vec<u8>,
        target: Option<&ReviewTarget>,
    ) -> io::Result<Self> {
        if is_package(path) {
            let archive = FolioArchive::from_bytes(&bytes)?;
            Self::folio(name, &archive, target)
        } else {
            Self::text(name, bytes)
        }
    }

    fn text(name: SharedString, bytes: Vec<u8>) -> io::Result<Self> {
        std::str::from_utf8(&bytes).map_err(io::Error::other)?;
        Ok(Self {
            name,
            source: Some(bytes),
            losses: Vec::new(),
            package: PackageChanges::default(),
        })
    }

    fn folio(
        name: SharedString,
        earlier: &FolioArchive,
        target: Option<&ReviewTarget>,
    ) -> io::Result<Self> {
        let mut file = Self {
            name,
            source: None,
            losses: Vec::new(),
            package: PackageChanges::default(),
        };
        let Some(target) = target else {
            return Ok(file);
        };
        if let Some(entry) = earlier.documents().iter().find(|doc| doc.id() == target.id) {
            file.source = Some(earlier.document_bytes(entry.file())?.to_vec());
        }
        let current = Folio::open(&target.root)?;
        file.package = target.changes(earlier, current.archive().expect("opened a .folio"))?;
        Ok(file)
    }
}

impl ReviewTarget {
    fn changes(
        &self,
        earlier: &FolioArchive,
        current: &FolioArchive,
    ) -> io::Result<PackageChanges> {
        let before: HashMap<_, _> = earlier
            .documents()
            .iter()
            .map(|doc| (doc.id(), doc))
            .collect();
        let after: HashSet<_> = current.documents().iter().map(|doc| doc.id()).collect();
        let mut changes = PackageChanges {
            fields: earlier.fields() != self.fields.as_ref(),
            assets: !earlier.assets().eq(current.assets()),
            // Only IDs present in both versions have an order to compare.
            order: !earlier
                .documents()
                .iter()
                .map(|doc| doc.id())
                .filter(|id| after.contains(id))
                .eq(current
                    .documents()
                    .iter()
                    .map(|doc| doc.id())
                    .filter(|id| before.contains_key(id))),
            documents: before
                .keys()
                .any(|id| *id != self.id && !after.contains(id)),
            ..PackageChanges::default()
        };
        for doc in current.documents() {
            let Some(old) = before.get(doc.id()) else {
                changes.documents |= doc.id() != self.id;
                continue;
            };
            changes.names |= old.name() != doc.name();
            changes.pages |= old.pages() != doc.pages() || old.cover() != doc.cover();
            if doc.id() != self.id && !changes.documents {
                let live = match self.siblings.get(doc.id()) {
                    Some(bytes) => bytes,
                    None => current.document_bytes(doc.file())?,
                };
                changes.documents = live != earlier.document_bytes(old.file())?;
            }
        }
        Ok(changes)
    }
}

/// Read the committed file relative to its own directory in the Git worktree.
pub(crate) fn git_head(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let Some(name) = path.file_name() else {
        return Ok(None);
    };
    let folder = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut revision = OsString::from("HEAD:./");
    revision.push(name);
    let output = crate::history::git_show(folder, &revision)?;
    Ok(output.status.success().then_some(output.stdout))
}

pub(crate) struct ReviewItem {
    index: usize,
    pub range: Range<usize>,
    /// Where the change is and what kind it is.
    pub title: SharedString,
    pub before: Option<String>,
    pub after: Option<String>,
    pub mark: ReviewMark,
    /// Somebody else and the person here both changed this line.
    pub is_clash: bool,
}

/// A line that two people changed, as mine and as theirs have it.
pub(crate) type Clash = [Option<String>; 2];

/// A change that somebody accepted, as it is kept while its document is not open. The places are
/// in the earlier text and in the one of the document.
#[derive(Clone, Debug, serde::Deserialize, PartialEq, serde::Serialize)]
pub(crate) struct AcceptedText {
    baseline: Range<usize>,
    text: String,
    insertion: Option<Range<usize>>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Identity {
    baseline: Range<usize>,
    new_text: String,
}

struct Accepted {
    identity: Identity,
    // More than one identical paragraph can be inserted at the same baseline
    // gap. Anchors distinguish those insertions as the draft moves around them.
    insertion: Option<Range<Anchor>>,
}

type SourceEdit = (Range<usize>, String);
type Decide = fn(&Document, &Document, &Comparison, &[usize]) -> Vec<SourceEdit>;

enum DecisionEffect {
    Keep(Vec<Accepted>),
    Discard {
        redo: Vec<SourceEdit>,
        undo: Vec<SourceEdit>,
    },
    Edit,
}

pub(crate) struct Decision {
    session: Rc<()>,
    current: usize,
    effect: DecisionEffect,
}

pub(crate) struct Review {
    session: Rc<()>,
    name: SharedString,
    proposal: bool,
    other: Document,
    comparison: Comparison,
    comparison_cache: ComparisonCache,
    accepted: HashMap<Identity, HashSet<Option<Range<Anchor>>>>,
    clashes: Vec<Clash>,
    pub items: Vec<ReviewItem>,
    /// Changes that only follow from the others, such as the numbers of the
    /// clauses after a new one. They are counted and not listed.
    shifted: HashSet<usize>,
    pub current: usize,
    pub scroll: ScrollHandle,
}

impl Review {
    /// The edits of the earlier text that accept a change.
    pub fn accept_tracked(
        &self,
        item: usize,
        baseline: &str,
        live: &str,
    ) -> Option<Vec<SourceEdit>> {
        let change = self.change(item)?;
        Some(replace(
            &folio_format::parse(baseline),
            &folio_format::parse(live),
            &[(change.old.clone(), change.new.clone())],
        ))
    }

    pub fn change(&self, item: usize) -> Option<&Change> {
        self.comparison.changes.get(self.items.get(item)?.index)
    }

    pub fn new(
        name: SharedString,
        proposal: bool,
        bytes: &[u8],
    ) -> Result<Self, std::str::Utf8Error> {
        Ok(Self {
            session: Rc::new(()),
            name,
            proposal,
            other: folio_format::parse(&normalized_source(bytes)?),
            comparison: Comparison::default(),
            comparison_cache: ComparisonCache::default(),
            accepted: HashMap::new(),
            clashes: Vec::new(),
            items: Vec::new(),
            shifted: HashSet::new(),
            current: 0,
            scroll: ScrollHandle::new(),
        })
    }

    /// The lines that both changed are said to be so.
    pub fn set_clashes(&mut self, clashes: Vec<Clash>) {
        self.clashes = clashes;
    }

    /// What was accepted, for another review of the same texts.
    pub fn accepted(&self, editor: &Editor) -> Vec<AcceptedText> {
        let all = self.accepted.iter();
        let all = all.flat_map(|(of, places)| places.iter().map(move |place| (of, place)));
        let mut all: Vec<_> = all
            .filter_map(|(of, place)| {
                let insertion = match place {
                    None => None,
                    Some(range) => Some(
                        editor.resolve_anchor(range.start)?..editor.resolve_anchor(range.end)?,
                    ),
                };
                Some(AcceptedText {
                    baseline: of.baseline.clone(),
                    text: of.new_text.clone(),
                    insertion,
                })
            })
            .collect();
        all.sort_by_key(|one| {
            (
                one.baseline.start,
                one.insertion.as_ref().map(|at| at.start),
            )
        });
        all
    }

    pub fn accept_again(&mut self, all: &[AcceptedText], editor: &Editor) {
        let end = editor.snapshot().len();
        for one in all {
            let insertion = match &one.insertion {
                Some(range) if range.start > range.end || range.end > end => continue,
                Some(range) => Some(editor.snapshot().anchor_range_inside(range.clone())),
                None => None,
            };
            let identity = Identity {
                baseline: one.baseline.clone(),
                new_text: one.text.clone(),
            };
            self.accepted.entry(identity).or_default().insert(insertion);
        }
    }

    /// The earlier text is another one now. What was accepted where it changed is open again.
    pub fn set_other(&mut self, text: &str) {
        let edits = folio_room::edits_between(self.other.source(), text, Vec::new());
        if edits.is_empty() {
            return;
        }
        let moved = |range: &Range<usize>| {
            let mut by = 0;
            for (old, new) in &edits {
                if old.end <= range.start {
                    by += new.len() as isize - old.len() as isize;
                } else if old.start < range.end {
                    return None;
                }
            }
            Some(range.start.checked_add_signed(by)?..range.end.checked_add_signed(by)?)
        };
        self.accepted = std::mem::take(&mut self.accepted)
            .into_iter()
            .filter_map(|(of, places)| {
                let baseline = moved(&of.baseline)?;
                Some((Identity { baseline, ..of }, places))
            })
            .collect();
        self.other = folio_format::parse(text);
        self.comparison_cache = ComparisonCache::default();
    }

    fn sides<'a>(
        other: &'a Document,
        live: &'a Document,
        proposal: bool,
    ) -> (&'a Document, &'a Document) {
        if proposal {
            (live, other)
        } else {
            (other, live)
        }
    }

    pub fn refresh(&mut self, live: &Document, editor: &Editor) {
        let (old, new) = Self::sides(&self.other, live, self.proposal);
        let comparison = self.comparison_cache.compare(old, new);
        let shifted: HashSet<_> = shifted(old, new, &comparison).into_iter().collect();
        let numbers = editor.clause_counter().numbers(live);
        let items = comparison
            .changes
            .iter()
            .enumerate()
            .filter(|(index, _)| !shifted.contains(index))
            .filter_map(|(index, change)| {
                let before = &old.source()[change.old.clone()];
                let after = &new.source()[change.new.clone()];
                if !self.proposal && !self.accepted.is_empty() {
                    let key = Identity {
                        baseline: change.old.clone(),
                        new_text: after.to_owned(),
                    };
                    if self.accepted.get(&key).is_some_and(|accepted| {
                        accepted.iter().any(|insertion| {
                            insertion.as_ref().is_none_or(|range| {
                                editor.resolve_anchor(range.start) == Some(change.new.start)
                                    && editor.resolve_anchor(range.end) == Some(change.new.end)
                            })
                        })
                    }) {
                        return None;
                    }
                }
                let range = if self.proposal {
                    &change.old
                } else {
                    &change.new
                };
                let deleted = (!self.proposal
                    && matches!(change.kind, ChangeKind::Delete | ChangeKind::Replace))
                .then(|| SharedString::from(before.to_owned()));
                let proposed = (self.proposal
                    && matches!(change.kind, ChangeKind::Insert | ChangeKind::Replace))
                .then(|| SharedString::from(after.to_owned()));
                let text = &live.source()[range.clone()];
                let at = range.start + text.len() - text.trim_start().len();
                let kind = tr(match change.kind {
                    ChangeKind::Insert => key("review-inserted"),
                    ChangeKind::Delete => key("review-deleted"),
                    ChangeKind::Replace => key("review-replaced"),
                    ChangeKind::Format => key("review-format"),
                    ChangeKind::Renumber => key("review-renumbered"),
                });
                let title = clause_at(&numbers, at).map_or(kind.clone(), |number| {
                    format!("{} · {kind}", clause_label(number)).into()
                });
                let shown = |text: &str| (!text.is_empty()).then(|| text.to_owned());
                Some(ReviewItem {
                    index,
                    range: range.clone(),
                    title,
                    before: shown(before),
                    after: shown(after),
                    mark: ReviewMark {
                        range: range.clone(),
                        kind: change.kind,
                        deleted,
                        proposed,
                        remove_live: self.proposal
                            && matches!(change.kind, ChangeKind::Delete | ChangeKind::Replace),
                        agent_proposal: None,
                    },
                    is_clash: is_clash(&self.clashes, old.source(), new.source(), change),
                })
            })
            .collect();
        self.comparison = comparison;
        self.shifted = shifted;
        self.items = items;
        self.current = self.current.min(self.items.len().saturating_sub(1));
    }

    pub fn prepare(
        &self,
        accept: bool,
        all: bool,
        live: &Document,
        editor: &Editor,
    ) -> Option<(Decision, Vec<SourceEdit>)> {
        let mut indices: Vec<_> = if all {
            self.items.iter().map(|item| item.index).collect()
        } else {
            vec![self.items.get(self.current)?.index]
        };
        if indices.is_empty() {
            return None;
        }
        // Every change together gives exactly the other version. With only some
        // of them, the numbers follow from the clauses that are there.
        let whole = indices.len() + self.shifted.len() == self.comparison.changes.len();
        let (apply, revert): (Decide, Decide) = if whole {
            indices.extend(&self.shifted);
            indices.sort_unstable();
            (apply, revert)
        } else {
            (apply_renumbered, revert_renumbered)
        };
        let (old, new) = Self::sides(&self.other, live, self.proposal);
        let mut edits = Vec::new();
        let effect = match (self.proposal, accept) {
            (false, true) => DecisionEffect::Keep(
                indices
                    .iter()
                    .map(|&index| {
                        let change = &self.comparison.changes[index];
                        Accepted {
                            identity: Identity {
                                baseline: change.old.clone(),
                                new_text: new.source()[change.new.clone()].to_owned(),
                            },
                            insertion: change
                                .old
                                .is_empty()
                                .then(|| editor.snapshot().anchor_range_inside(change.new.clone())),
                        }
                    })
                    .collect(),
            ),
            (true, false) => {
                let redo = revert(old, new, &self.comparison, &indices);
                let undo = inverse_edits(new.source(), &redo);
                DecisionEffect::Discard { redo, undo }
            }
            (true, true) => {
                edits = apply(old, new, &self.comparison, &indices);
                DecisionEffect::Edit
            }
            (false, false) => {
                edits = revert(old, new, &self.comparison, &indices);
                DecisionEffect::Edit
            }
        };
        Some((
            Decision {
                session: self.session.clone(),
                current: self.current,
                effect,
            },
            edits,
        ))
    }

    pub fn restore(&mut self, decision: &Decision, redo: bool) -> bool {
        if !Rc::ptr_eq(&self.session, &decision.session) {
            return false;
        }
        self.current = decision.current;
        match &decision.effect {
            DecisionEffect::Keep(accepted) => {
                for Accepted {
                    identity,
                    insertion,
                } in accepted
                {
                    if redo {
                        self.accepted
                            .entry(identity.clone())
                            .or_default()
                            .insert(insertion.clone());
                    } else if let Some(anchors) = self.accepted.get_mut(identity) {
                        anchors.remove(insertion);
                        if anchors.is_empty() {
                            self.accepted.remove(identity);
                        }
                    }
                }
            }
            DecisionEffect::Discard {
                redo: forward,
                undo,
            } => {
                let edits = if redo { forward } else { undo };
                for (range, text) in edits.iter().rev() {
                    self.other
                        .edit(range.clone(), text)
                        .expect("stored proposal edit");
                }
            }
            DecisionEffect::Edit => {}
        }
        true
    }

    /// Whether the text of the document is what a change takes away or what it
    /// brings.
    pub fn live_is_before(&self) -> bool {
        self.proposal
    }

    pub fn count(&self) -> SharedString {
        change_count(self.items.len(), self.renumbered())
    }

    /// How many clauses only have another number because of the changes.
    pub fn renumbered(&self) -> usize {
        let changes = &self.comparison.changes;
        (self.shifted.iter())
            .filter(|&&index| changes[index].kind == ChangeKind::Renumber)
            .count()
    }

    pub fn status(&self) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("name", self.name.to_string());
        args.set("changes", self.count().to_string());
        tr_args(
            if self.proposal {
                key("review-proposal-status")
            } else {
                key("review-baseline-status")
            },
            &args,
        )
    }
}

/// Whether a change is in a line that both changed.
fn is_clash(clashes: &[Clash], old: &str, new: &str, change: &Change) -> bool {
    let has = |text: &str, range: &Range<usize>, clash: &str| {
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let end = text[range.end..].find('\n');
        let end = end.map_or(text.len(), |at| range.end + at);
        let is_in = |line: &str| text[start..end].lines().any(|there| there == line);
        clash.lines().any(is_in)
    };
    clashes.iter().any(|[mine, theirs]| match (mine, theirs) {
        (Some(mine), _) => has(old, &change.old, mine),
        (None, Some(theirs)) => has(new, &change.new, theirs),
        (None, None) => false,
    })
}

/// What nobody decided about yet between two texts, as it is once it is accepted, and whether it
/// is a clash. It is what a [`Review`] of an open document lists.
pub(crate) fn undecided(
    before: &str,
    live: &str,
    accepted: &[AcceptedText],
    clashes: &[Clash],
) -> Vec<(AcceptedText, bool)> {
    let read =
        |text: &str| normalized_source(text.as_bytes()).map(|text| folio_format::parse(&text));
    let (Ok(old), Ok(new)) = (read(before), read(live)) else {
        return Vec::new();
    };
    let comparison = ComparisonCache::default().compare(&old, &new);
    let shifted: HashSet<_> = shifted(&old, &new, &comparison).into_iter().collect();
    let changes = comparison.changes.iter().enumerate();
    let changes = changes.filter(|(index, _)| !shifted.contains(index));
    let all = changes.map(|(_, change)| {
        let of = AcceptedText {
            baseline: change.old.clone(),
            text: new.source()[change.new.clone()].to_owned(),
            insertion: change.old.is_empty().then(|| change.new.clone()),
        };
        (of, is_clash(clashes, old.source(), new.source(), change))
    });
    all.filter(|(of, _)| !accepted.contains(of)).collect()
}

/// "2 changes · 5 renumbered clauses".
pub(crate) fn change_count(changes: usize, renumbered: usize) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", changes);
    let count = tr_args("review-count", &args);
    if renumbered == 0 {
        return count;
    }
    args.set("count", renumbered);
    args.set("changes", count.to_string());
    tr_args("review-count-renumbered", &args)
}

// Record only changed bytes for a discarded proposal, even when comparing a
// long document. The inverse uses coordinates in the patched proposal.
fn inverse_edits(source: &str, edits: &[SourceEdit]) -> Vec<SourceEdit> {
    let (mut old_end, mut new_end) = (0, 0);
    edits
        .iter()
        .map(|(range, text)| {
            let start = new_end + (range.start - old_end);
            new_end = start + text.len();
            old_end = range.end;
            (start..new_end, source[range.clone()].to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{fs, process::Command};

    use super::*;

    #[test]
    fn loads_loose_comparison_sources_byte_for_byte() {
        let directory = tempfile::tempdir().unwrap();
        let source = "\u{feff}# Draft\r\n\r\nThe agreement starts here.\r\n";
        for extension in ["fdoc", "txt", "md"] {
            let path = directory.path().join(format!("Draft.{extension}"));
            fs::write(&path, source.as_bytes()).unwrap();
            let file = ReviewFile::open(&path, None).unwrap();
            assert_eq!(file.source.as_deref(), Some(source.as_bytes()));
            assert!(file.losses.is_empty());
        }
    }

    #[test]
    fn git_head_reads_the_exact_committed_bytes_from_a_nested_directory() {
        let directory = tempfile::tempdir().unwrap();
        let nested = directory.path().join("Drafts");
        fs::create_dir(&nested).unwrap();
        let path = nested.join("text with spaces.txt");
        let bytes = b"\xef\xbb\xbf# Draft\r\n";
        fs::write(&path, bytes).unwrap();
        assert_eq!(git_head(&path).unwrap(), None);

        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(directory.path())
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "review-tests"]);
        assert_eq!(git_head(&path).unwrap(), None);
        git(&[
            "-c",
            "core.autocrlf=false",
            "add",
            "--",
            "Drafts/text with spaces.txt",
        ]);
        git(&[
            "-c",
            "user.name=Folio Test",
            "-c",
            "user.email=folio@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "Record draft",
        ]);
        fs::write(&path, b"Revised\n").unwrap();
        assert_eq!(git_head(&path).unwrap().as_deref(), Some(bytes.as_slice()));
    }
}
