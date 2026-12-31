use std::{ops::Range, rc::Rc, sync::Arc};

use fluent_bundle::FluentArgs;
use folio_editor::{Anchor, BufferSnapshot, Editor, ReviewMark};
use folio_format::{
    ClauseCounter, ClauseNumber, Document, FieldValue, Fields,
    compare::{self, ChangeKind},
};
use gpui_kit::SharedString;

use crate::{
    explorer::properties::{page_choices, page_label},
    l10n::{tr, tr_args},
};

/// The document as an assistant has it: its text, its fields and its page
/// settings.
#[derive(Clone, PartialEq)]
pub(crate) struct WorkingCopy {
    pub text: String,
    pub fields: Option<Arc<Fields>>,
}

impl Proposals {
    /// The proposals to decide on. A setting that has its new value by now
    /// needs no decision.
    pub fn open(&self, editor: &Editor) -> impl Iterator<Item = (usize, &Proposal)> {
        self.pending().filter(|(_, item)| !item.is_done(editor))
    }

    /// The proposals that nobody accepted or rejected.
    pub fn pending(&self) -> impl Iterator<Item = (usize, &Proposal)> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.pending)
    }

    /// The document with the suggestions that are still open, so that a request
    /// can build on them.
    pub fn working_copy(&self, editor: &Editor) -> WorkingCopy {
        let mut text = editor.snapshot().text();
        let mut edits = self
            .pending()
            .filter_map(|(_, item)| Some((item.resolve(editor)?, &item.after)))
            .collect::<Vec<_>>();
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        for (range, after) in edits.into_iter().rev() {
            text.replace_range(range, after);
        }
        let mut fields = editor.package_fields().cloned();
        if let Some(fields) = &mut fields {
            for (_, item) in self.open(editor) {
                if let Target::Field { name, after, .. } = &item.target
                    && item.is_valid(editor)
                {
                    let _ = Arc::make_mut(fields).set_field(name, after.clone());
                }
            }
        }
        WorkingCopy { text, fields }
    }

    /// Whether the document may show some of its proposals.
    pub fn has_any(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn marks(&self, editor: &Editor) -> Vec<ReviewMark> {
        self.pending()
            .filter_map(|(id, item)| item.mark(id, editor))
            .collect()
    }

    pub fn decision(&self, id: Option<usize>, accept: bool, editor: &Editor) -> Option<Decided> {
        let mut ids = self
            .open(editor)
            .filter(|(index, _)| id.is_none_or(|id| id == *index))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return None;
        }
        let mut edits = Vec::new();
        let mut fields = Vec::new();
        if accept {
            for &id in &ids {
                let item = &self.items[id];
                match &item.target {
                    Target::Text(_) => edits.push((item.resolve(editor)?, item.after.to_string())),
                    Target::Field { name, after, .. } => {
                        item.is_valid(editor).then_some(())?;
                        fields.push((name.clone(), after.clone()));
                    }
                }
            }
            // The value tells whether a setting was accepted, after an undo as
            // well.
            ids.retain(|&id| matches!(self.items[id].target, Target::Text(_)));
            edits.sort_by_key(|(range, _)| (range.start, range.end));
            if edits
                .windows(2)
                .any(|pair| touches_target(&pair[0].0, &pair[1].0))
            {
                return None;
            }
        }
        Some(Decided {
            decision: Decision {
                batch: self.batch.clone(),
                ids,
            },
            edits,
            fields,
        })
    }

    pub fn restore(&mut self, decision: &Decision, redo: bool) -> bool {
        if !Rc::ptr_eq(&self.batch, &decision.batch) {
            return false;
        }
        for &id in &decision.ids {
            self.items[id].pending = !redo;
        }
        true
    }
}

type SourceEdit = (Range<usize>, String);

/// A decision and what it does to the document.
pub(crate) struct Decided {
    pub decision: Decision,
    pub edits: Vec<SourceEdit>,
    pub fields: Vec<(String, FieldValue)>,
}

impl Decision {
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

pub(crate) struct Decision {
    batch: Rc<()>,
    ids: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct Proposals {
    batch: Rc<()>,
    items: Vec<Proposal>,
}

/// What a proposal changes.
enum Target {
    Text(Range<Anchor>),
    Field {
        name: String,
        before: FieldValue,
        after: FieldValue,
    },
}

pub(crate) struct Proposal {
    target: Target,
    pub before: SharedString,
    pub after: SharedString,
    pub title: SharedString,
    pending: bool,
}

impl Proposal {
    /// Whether it changes a field or a page setting instead of the text.
    pub fn is_field(&self) -> bool {
        matches!(self.target, Target::Field { .. })
    }

    /// Whether the document still has what this would change.
    pub fn is_valid(&self, editor: &Editor) -> bool {
        match &self.target {
            Target::Text(_) => self.resolve(editor).is_some(),
            Target::Field { name, before, .. } => field(editor, name) == *before,
        }
    }

    fn is_done(&self, editor: &Editor) -> bool {
        match &self.target {
            Target::Text(_) => false,
            Target::Field { name, after, .. } => field(editor, name) == *after,
        }
    }

    /// Where the text that this would change is.
    pub fn resolve(&self, editor: &Editor) -> Option<Range<usize>> {
        let Target::Text(anchors) = &self.target else {
            return None;
        };
        let snapshot = editor.snapshot();
        let start = editor.resolve_visible_anchor(anchors.start)?;
        let end = editor.resolve_visible_anchor(anchors.end)?;
        (end.checked_sub(start) == Some(self.before.len())
            && snapshot.contains_str_at(start, self.before.as_ref()))
        .then_some(start..end)
    }

    fn mark(&self, id: usize, editor: &Editor) -> Option<ReviewMark> {
        let range = self.resolve(editor)?;
        let kind = if self.before.is_empty() {
            ChangeKind::Insert
        } else if self.after.is_empty() {
            ChangeKind::Delete
        } else {
            ChangeKind::Replace
        };
        Some(ReviewMark {
            range,
            kind,
            deleted: None,
            proposed: (!self.after.is_empty()).then(|| self.after.clone()),
            remove_live: !self.before.is_empty(),
            agent_proposal: Some(id),
        })
    }
}

fn field(editor: &Editor, name: &str) -> FieldValue {
    let fields = editor.package_fields();
    let value = fields.and_then(|fields| fields.get(name));
    value.cloned().unwrap_or_default()
}

/// How a value of a field or a page setting reads on a card.
fn value_text(name: &str, value: &FieldValue) -> SharedString {
    let shown = value.display().unwrap_or_default();
    if let Some(choices) = page_choices(name) {
        let chosen = choices.iter().find(|(choice, _)| *choice == shown);
        // An empty field holds the first.
        let chosen = chosen.or_else(|| shown.is_empty().then(|| &choices[0]));
        if let Some((_, label)) = chosen {
            return tr(label);
        }
    }
    if shown.is_empty() {
        tr("properties-empty")
    } else {
        shown.to_owned().into()
    }
}

/// Edits in the same batch can abut. Each insertion needs its own gap.
fn touches_target(left: &Range<usize>, right: &Range<usize>) -> bool {
    left.end > right.start || left.start == right.start
}

/// The innermost clause at a place in the text.
pub(crate) fn clause_at<'a, 'b>(
    numbers: &'b [ClauseNumber<'a>],
    at: usize,
) -> Option<&'b ClauseNumber<'a>> {
    numbers.iter().rfind(|number| {
        let span = number.clause.node.span();
        span.start <= at && at <= span.end
    })
}

pub(crate) fn clause_label(number: &ClauseNumber<'_>) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("number", folio_format::reference_text(&number.display));
    tr_args("agent-clause", &args)
}

impl Proposals {
    /// What turns `old`, the text of `snapshot`, into `new`. The changes within
    /// one line are one proposal: half a rewritten sentence is no use to anyone.
    pub fn between(
        snapshot: &BufferSnapshot,
        old: &Document,
        new: &Document,
        counter: &ClauseCounter,
    ) -> Self {
        let ends_line = |text: &str| text.ends_with('\n');
        let starts_line = |text: &str| text.starts_with('\n');
        let source = old.source();
        let comparison = compare::compare(old, new);
        let all = (0..comparison.changes.len()).collect::<Vec<_>>();
        let mut edits: Vec<SourceEdit> = Vec::new();
        for (range, after) in compare::apply(old, new, &comparison, &all) {
            if let Some((last, text)) = edits.last_mut()
                && (touches_target(last, &range)
                    || !(ends_line(&source[last.clone()])
                        || ends_line(text)
                        || source[last.end..range.start].contains('\n')
                        || starts_line(&source[range.clone()])
                        || starts_line(&after)))
            {
                text.push_str(&source[last.end..range.start]);
                text.push_str(&after);
                last.end = range.end;
            } else {
                edits.push((range, after));
            }
        }

        let old_numbers = counter.clone().numbers(old);
        let new_numbers = counter.clone().numbers(new);
        // Where the previous edit ends in both texts.
        let (mut old_end, mut new_end) = (0, 0);
        let mut items = Vec::with_capacity(edits.len());
        for (range, after) in edits {
            let before = &source[range.clone()];
            let new_start = new_end + range.start - old_end;
            // An insertion holds on to the text before it, unless that is
            // absent or part of the previous proposal.
            let follows = range.start == old_end;
            (old_end, new_end) = (range.end, new_start + after.len());
            let (numbers, start, text) = if before.is_empty() {
                (&new_numbers, new_start, after.as_str())
            } else {
                (&old_numbers, range.start, before)
            };
            let at = start + text.len() - text.trim_start().len();
            let anchors = if range.is_empty() {
                let at = if follows {
                    snapshot.anchor_after(range.start)
                } else {
                    snapshot.anchor_before(range.start)
                };
                at..at
            } else {
                snapshot.anchor_range_inside(range)
            };
            items.push(Proposal {
                target: Target::Text(anchors),
                before: before.to_owned().into(),
                title: clause_at(numbers, at).map_or_else(|| tr("agent-change"), clause_label),
                after: after.into(),
                pending: true,
            });
        }
        Self {
            items,
            ..Self::default()
        }
    }

    /// Propose the values that `new` has and `old` has not.
    pub fn add_fields(&mut self, old: &Fields, new: &Fields) {
        for (name, after) in new.iter() {
            let before = old.get(name).cloned().unwrap_or_default();
            if before != *after {
                self.items.push(Proposal {
                    before: value_text(name, &before),
                    after: value_text(name, after),
                    title: page_label(name).map_or_else(|| name.to_owned().into(), tr),
                    target: Target::Field {
                        name: name.to_owned(),
                        before,
                        after: after.clone(),
                    },
                    pending: true,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{AppContext as _, TestAppContext};

    fn between(editor: &Editor, new: &str) -> Proposals {
        let snapshot = editor.snapshot();
        Proposals::between(
            snapshot,
            &folio_format::parse(&snapshot.text()),
            &folio_format::parse(new),
            &editor.clause_counter(),
        )
    }

    fn proposed(proposals: &Proposals) -> Vec<(&str, &str, &str)> {
        let items = proposals.items.iter();
        items
            .map(|item| (&*item.title, &*item.before, &*item.after))
            .collect()
    }

    const OLD: &str = "# Deed\n\n#. **Law.** The laws of New York apply to this deed.\n#. Keep this.\n   #. Remove this.\n";

    const NEW: [&str; 5] = [
        "# Deed\n\n#. **Law.** The laws of England apply to this contract.\n#. Keep this.\n",
        "# Deed\n\n#. First.\n#. **Law.** Dutch law governs.\n#. Keep this.\n   #. Remove this.\n#. Last.\n",
        "# Agreement\n#. Keep this.\n   #. Remove this.\n\n#. Café.",
        "# Deed\n\n#. **Law.** The laws of New York apply to it.\n#. New.\n#. Keep that.\n#. Added.\n",
        "",
    ];

    #[gpui_kit::test]
    fn proposals_can_be_accepted_in_any_order(cx: &mut TestAppContext) {
        for new in NEW {
            for backwards in [false, true] {
                let window = cx.add_window(|_, cx| Editor::from_bytes(OLD.as_bytes(), cx).unwrap());
                window
                    .update(cx, |editor, window, cx| {
                        let mut proposals = between(editor, new);
                        let mut ids: Vec<_> = proposals.pending().map(|(id, _)| id).collect();
                        if backwards {
                            ids.reverse();
                        }
                        for id in ids {
                            let decided = proposals.decision(Some(id), true, editor).unwrap();
                            proposals.restore(&decided.decision, true);
                            for (range, after) in decided.edits {
                                editor.replace_source_range(range, &after, window, cx);
                            }
                        }
                        assert_eq!(editor.snapshot().text(), new);
                    })
                    .unwrap();
            }
        }
    }

    #[gpui_kit::test]
    fn changes_become_one_proposal_for_each_line(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let editor = cx.new(|cx| Editor::from_bytes(OLD.as_bytes(), cx).unwrap());
            let editor = editor.read(cx);
            for new in NEW {
                let proposals = between(editor, new);
                // The open suggestions are all that is missing from the text.
                assert_eq!(proposals.working_copy(editor).text, new);
                let edits = proposals.decision(None, true, editor).unwrap().edits;
                let mut text = OLD.to_owned();
                for (range, after) in edits.into_iter().rev() {
                    text.replace_range(range, &after);
                }
                assert_eq!(text, new);
            }
            assert!(between(editor, OLD).items.is_empty());
            let new = OLD
                .replace("New York", "England")
                .replace("this deed", "this contract")
                .replace("   #. Remove this.\n", "#. Added.\n");
            assert_eq!(
                proposed(&between(editor, &new)),
                [
                    (
                        "Paragraph 1",
                        "New York apply to this deed",
                        "England apply to this contract"
                    ),
                    ("Paragraph 2.1", "   #. Remove this.", "#. Added."),
                ]
            );
            // A new clause stands apart from a change at the end of the one before.
            let new = OLD.replace("deed.\n", "contract\n#. Added.\n");
            assert_eq!(
                proposed(&between(editor, &new)),
                [
                    ("Paragraph 1", "deed.", "contract"),
                    ("Paragraph 2", "", "#. Added.\n"),
                ]
            );
            let new = format!("{OLD}#. Added.\n");
            assert_eq!(
                proposed(&between(editor, &new)),
                [("Paragraph 3", "", "\n#. Added.")]
            );
        });
    }

    #[gpui_kit::test]
    fn decisions_belong_to_their_own_proposals(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let editor = cx.new(|cx| Editor::from_bytes(OLD.as_bytes(), cx).unwrap());
            let editor = editor.read(cx);
            let new = OLD.replace("New York", "England");
            let new = new.replace("   #. Remove this.\n", "");
            let mut proposals = between(editor, &new);
            let marks = proposals.marks(editor);
            assert_eq!(marks.len(), 2);
            assert_eq!(marks[0].kind, ChangeKind::Replace);
            assert_eq!(marks[1].kind, ChangeKind::Delete);
            let decision = proposals.decision(Some(0), false, editor).unwrap().decision;
            assert!(proposals.restore(&decision, true));
            assert_eq!(proposals.pending().count(), 1);
            assert!(proposals.restore(&decision, false));
            assert_eq!(proposals.pending().count(), 2);
            proposals = Proposals::default();
            assert!(!proposals.restore(&decision, false));
        });
    }
}
