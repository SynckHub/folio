use folio_editor::StructureChange;
use folio_format::{
    Document,
    commands::{Change, Direction, Movement, NumberingContext, Scope, Selection},
};
use gpui_kit::*;

use crate::{
    commands::Command, documents::DocumentView, formatting::relocate, workspace::Workspace,
};

impl Workspace {
    pub(crate) fn edit_structure(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let following = self.following_documents(&tab, cx);
        let change = tab.read(cx).plan_structure(command, &following, cx);
        if matches!(
            command,
            Command::FreezeNumbers | Command::MakeNumbersAutomatic
        ) {
            tab.read(cx).editor.clone().update(cx, |editor, cx| {
                editor.apply_structure_change(change, window, cx);
            });
        } else {
            self.apply_numbering_change(tab, change, window, cx);
        }
    }
}

/// Planning a move reads the whole document, so it waits for a change.
pub(crate) struct StuckMoves {
    place: (u64, Vec<folio_editor::Selection>),
    commands: Vec<Command>,
}

impl DocumentView {
    /// The moves the numbered text at the caret has no room for.
    pub(crate) fn stuck_moves(&self, cx: &App) -> Vec<Command> {
        use Command::*;
        let editor = self.editor.read(cx);
        let place = (editor.snapshot().generation(), editor.selections());
        let mut known = self.stuck_moves.borrow_mut();
        if known.as_ref().is_none_or(|known| known.place != place) {
            let commands = [PromoteClause, DemoteClause, MoveClauseUp, MoveClauseDown]
                .into_iter()
                .filter(|&command| self.plan_structure(command, &[], cx).is_empty())
                .collect();
            *known = Some(StuckMoves { place, commands });
        }
        known.as_ref().unwrap().commands.clone()
    }

    fn plan_structure(
        &self,
        command: Command,
        following: &[&Document],
        cx: &App,
    ) -> StructureChange {
        use Command::*;
        let doc = &self.syntax.document;
        let editor = self.editor.read(cx);
        let before = editor.clause_counter();
        let selections: Vec<_> = editor
            .selections()
            .into_iter()
            .map(|s| Selection {
                anchor: s.anchor,
                head: s.head,
            })
            .collect();
        if matches!(
            command,
            MoveClauseUp | MoveClauseDown | PromoteClause | DemoteClause
        ) {
            return self
                .editor
                .read(cx)
                .plan_structure_change(doc, |doc, offset| {
                    let selections: Vec<_> = selections
                        .iter()
                        .map(|selection| Selection {
                            anchor: offset(selection.anchor),
                            head: offset(selection.head),
                        })
                        .collect();
                    let movement = Movement {
                        doc,
                        before: &before,
                    };
                    match command {
                        MoveClauseUp => movement.move_block(&selections, Direction::Up),
                        MoveClauseDown => movement.move_block(&selections, Direction::Down),
                        PromoteClause => movement.promote(&selections),
                        DemoteClause => movement.demote(&selections),
                        _ => unreachable!(),
                    }
                });
        }
        let change = match command {
            Renumber | FreezeNumbers | MakeNumbersAutomatic => {
                let scope = if selections.iter().any(|s| s.anchor != s.head) {
                    // A caret alongside a range is not part of the numbering scope.
                    Scope::Selection(
                        selections
                            .iter()
                            .copied()
                            .filter(|s| s.anchor != s.head)
                            .collect(),
                    )
                } else {
                    Scope::Document
                };
                let numbering = NumberingContext { before, following };
                match command {
                    Renumber => numbering.renumber(doc, scope),
                    FreezeNumbers => numbering.freeze_numbers(doc, scope),
                    MakeNumbersAutomatic => numbering.make_automatic(doc, scope),
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        };
        StructureChange::new(preserve_selections(
            change,
            self.editor.read(cx).selections(),
        ))
    }
}

pub(crate) fn preserve_selections(
    mut change: Change,
    selections: Vec<folio_editor::Selection>,
) -> Change {
    change.selections = selections
        .into_iter()
        .map(|s| {
            relocate_selection(
                &change,
                Selection {
                    anchor: s.anchor,
                    head: s.head,
                },
            )
        })
        .collect();
    change
}

fn relocate_selection(change: &Change, selection: Selection) -> Selection {
    let start = relocate(&change.edits, selection.anchor.min(selection.head), true);
    let end = if selection.anchor == selection.head {
        start
    } else {
        relocate(&change.edits, selection.anchor.max(selection.head), false).max(start)
    };
    if selection.anchor <= selection.head {
        Selection {
            anchor: start,
            head: end,
        }
    } else {
        Selection {
            anchor: end,
            head: start,
        }
    }
}
