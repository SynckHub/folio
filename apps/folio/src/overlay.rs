use gpui_kit::{
    component::{ActiveTheme, input::Input},
    prelude::*,
    *,
};
use shell::{
    picker::{PickerRow, fuzzy_score},
    quick_pick::PickItem,
};
use std::path::PathBuf;

use crate::{
    chrome::{ButtonLabel, button, input as input_control},
    commands::Command,
    documents::path_name,
    insert::{Insert, typed_symbol},
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    workspace::{Overlay, Picker, PickerKind, Workspace},
};

/// Cells to go to, by their name.
#[derive(Clone, PartialEq)]
struct Place {
    id: ElementId,
    label: SharedString,
    hint: Option<SharedString>,
    place: sheet_view::Place,
}

impl From<PickItem<sheet_view::Place>> for Place {
    fn from(item: PickItem<sheet_view::Place>) -> Self {
        Self {
            id: item.id,
            label: item.label,
            hint: item.hint,
            place: item.value,
        }
    }
}

#[derive(Clone, PartialEq)]
enum Match {
    Command(Command),
    Sheet(sheet_view::Command),
    Place(Place),
    Document(PathBuf),
    Reference(usize),
    Insert(Insert),
    /// A new field, with what was searched for as its name.
    NewField(String),
}

impl Picker {
    fn title(&self) -> SharedString {
        match self.kind {
            PickerKind::Commands => tr("command-palette"),
            PickerKind::Documents => tr("quick-open"),
            PickerKind::References => tr("insert-cross-reference"),
            PickerKind::Fields => Command::InsertField.label(),
            PickerKind::Sheets => Command::InsertFromSheet.label(),
            PickerKind::Records => Command::InsertRepeat.label(),
            PickerKind::Dates => Command::InsertDate.label(),
            PickerKind::Symbols => Command::InsertSymbol.label(),
            PickerKind::Places => sheet_view::Command::GoTo.label(),
            PickerKind::Presentations => sheet_view::Command::ShowOnSlide.label(),
        }
    }

    fn matches(&self, cx: &App) -> Vec<Match> {
        let written = self.input.read(cx).value();
        let query = written.to_lowercase();
        let score = |label: SharedString| fuzzy_score(&query, &label.to_lowercase());
        let mut matches: Vec<_> = match self.kind {
            PickerKind::Commands => {
                let own = Command::ALL
                    .iter()
                    .filter(|command| !self.of_sheet || command.is_beside_sheet())
                    .filter(|command| match command {
                        Command::OpenFromSynckHub => crate::synckhub::is_installed(cx),
                        Command::Share => self.can_share,
                        _ => true,
                    })
                    .filter_map(|command| {
                        Some((score(command.label())?, Match::Command(*command)))
                    });
                let sheet = sheet_view::Command::ALL
                    .iter()
                    .filter(|_| self.of_sheet)
                    .filter_map(|command| Some((score(command.label())?, Match::Sheet(*command))));
                let mut commands: Vec<_> = own.chain(sheet).collect();
                // Of names that match as well, the shorter one is nearer to what is written.
                if !query.is_empty() {
                    commands.sort_by_key(|(_, item)| match item {
                        Match::Command(command) => command.label().len(),
                        Match::Sheet(command) => command.label().len(),
                        _ => 0,
                    });
                }
                commands
            }
            PickerKind::Places => self
                .places
                .iter()
                .flat_map(|(items, _)| items)
                .filter_map(|item| {
                    let score = score(item.label.clone())
                        .or_else(|| score(item.words.clone()).map(|score| score + 100))?;
                    Some((score, Match::Place(item.clone().into())))
                })
                .collect(),
            PickerKind::Documents => self
                .documents
                .iter()
                .filter_map(|path| {
                    let score =
                        fuzzy_score(&query, &path_name(path).to_lowercase()).or_else(|| {
                            fuzzy_score(&query, &path.to_string_lossy().to_lowercase())
                                .map(|score| score + 100)
                        })?;
                    Some((score, Match::Document(path.clone())))
                })
                .collect(),
            PickerKind::References => self
                .targets
                .iter()
                .enumerate()
                .filter_map(|(index, target)| {
                    let score = fuzzy_score(&query, &target.text.to_lowercase())
                        .or_else(|| {
                            fuzzy_score(&query, &target.label.as_ref()?.to_lowercase())
                                .map(|score| score + 100)
                        })
                        .or_else(|| {
                            fuzzy_score(&query, &target.member.as_ref()?.to_lowercase())
                                .map(|score| score + 200)
                        })?;
                    Some((score, Match::Reference(index)))
                })
                .collect(),
            PickerKind::Fields
            | PickerKind::Sheets
            | PickerKind::Records
            | PickerKind::Dates
            | PickerKind::Symbols
            | PickerKind::Presentations => self
                .inserts
                .iter()
                .filter_map(|insert| Some((insert.score(&query)?, Match::Insert(insert.clone()))))
                .collect(),
        };
        matches.sort_by_key(|(score, _)| *score);
        // Cells that no list can have.
        let typed = self
            .places
            .as_ref()
            .and_then(|(_, places)| places.written(&written));
        typed
            .map(|item| Match::Place(item.into()))
            .into_iter()
            .chain(matches.into_iter().map(|(_, item)| item))
            .take(100)
            .chain(match self.kind {
                PickerKind::Fields => Some(Match::NewField(query.trim().replace(' ', "_"))),
                PickerKind::Symbols => typed_symbol(&query).map(Match::Insert),
                PickerKind::Sheets => {
                    let typed = written.trim();
                    let known = |insert: &Insert| insert.text == typed;
                    (typed.contains(['!', '[']) && !self.inserts.iter().any(known))
                        .then(|| Match::Insert(Insert::source(typed, None)))
                }
                _ => None,
            })
            .collect()
    }
}

impl Workspace {
    /// One value to write, with what it can be below it.
    fn value_dialog(
        title: SharedString,
        field: Input,
        message: impl IntoElement,
        action: SharedString,
        confirm: fn(&mut Self, &mut Window, &mut Context<Self>),
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(metrics::DIALOG_GAP)
            .p(metrics::DIALOG_PAD)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
            .child(field.aria_label(title))
            .child(div().text_color(p.muted).child(message))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(metrics::S4)
                    .child(
                        button("cancel-value", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.dismiss_overlay(window, cx)
                            })),
                    )
                    .child(button("save-value", p, cx).label_text(action, cx).on_click(
                        cx.listener(move |workspace, _, window, cx| confirm(workspace, window, cx)),
                    )),
            )
            .into_any_element()
    }

    pub(crate) fn confirm_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay::Picker(picker)) = &self.overlay
            && let Some(item) = picker.matches(cx).into_iter().nth(picker.selected)
        {
            self.choose(item, window, cx);
        }
    }

    fn choose(&mut self, item: Match, window: &mut Window, cx: &mut Context<Self>) {
        let is = |kind: fn(&PickerKind) -> bool| matches!(&self.overlay, Some(Overlay::Picker(picker)) if kind(&picker.kind));
        let is_source = is(|kind| matches!(kind, PickerKind::Sheets));
        let is_table = is(|kind| matches!(kind, PickerKind::Records));
        let is_presentation = is(|kind| matches!(kind, PickerKind::Presentations));
        let reference = match (&item, &self.overlay) {
            (Match::Reference(index), Some(Overlay::Picker(picker))) => {
                picker.targets.get(*index).cloned()
            }
            _ => None,
        };
        self.dismiss_overlay(window, cx);
        match item {
            Match::Command(command) => window.dispatch_action(command.action(), cx),
            Match::Sheet(command) => window.dispatch_action(command.action(), cx),
            Match::Place(Place {
                place: (id, cells), ..
            }) => {
                if let Some(view) = self.active_view().cloned() {
                    view.update(cx, |view, cx| view.go_to(id, cells, window, cx));
                }
            }
            Match::Document(path) => self.open_path(path, window, cx),
            Match::Reference(_) => {
                if let Some(target) = reference {
                    self.insert_cross_reference(&target, window, cx);
                }
            }
            Match::Insert(insert) if is_source => {
                self.insert_from_sheet(&insert.text, window, cx);
            }
            Match::Insert(insert) if is_table => self.insert_repeat(&insert.text, window, cx),
            Match::Insert(insert) if is_presentation => {
                if let Some((root, part)) = self.for_slide.take() {
                    self.show_in(&root, &insert.text, &part, window, cx);
                }
            }
            Match::Insert(insert) => self.insert_text(&insert.text, window, cx),
            Match::NewField(name) => self.new_field_to_insert(&name, window, cx),
        }
    }

    fn move_picker(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(Overlay::Picker(picker)) = &mut self.overlay {
            let count = picker.matches(cx).len();
            if count > 0 {
                picker.selected = if down {
                    (picker.selected + 1) % count
                } else {
                    (picker.selected + count - 1) % count
                };
                picker.scroll.scroll_to_item(picker.selected);
                cx.notify();
            }
        }
    }

    pub(crate) fn render_overlay(
        &self,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let overlay = self.overlay.as_ref()?;
        let is_picker = matches!(overlay, Overlay::Picker(_));
        let title = match overlay {
            Overlay::Fields(dialog) => dialog.labels().0,
            Overlay::Picker(picker) => picker.title(),
            Overlay::Compare => tr("ribbon-compare"),
            Overlay::Send(_) => tr("send-title"),
            Overlay::Letters(_) => tr("letters-title"),
            Overlay::Settings(_) => tr("settings"),
            Overlay::History(message) => tr(message.title()),
            Overlay::Templates(_) => Command::NewFromTemplate.label(),
            Overlay::Link { is_new, .. } => tr(link_title(*is_new)),
            Overlay::NumberStart { .. } => Command::StartNumberingAt.label(),
            Overlay::Custom { custom, .. } => custom.title(),
            Overlay::Recovery(_) => tr("recovery-title"),
        };
        let content = match overlay {
            Overlay::Fields(dialog) => dialog.render(self, p, cx).into_any_element(),
            Overlay::Picker(picker) => self.picker(picker, p, window, cx).into_any_element(),
            Overlay::Compare => self.compare_menu(p, cx).into_any_element(),
            Overlay::Send(send) => {
                let paper = crate::whole_folio::Purpose::Paper;
                let parts = self
                    .could_print_more(cx)
                    .then(|| self.include_choices(paper, cx.weak_entity(), p, cx));
                send.render(parts.flatten(), p, cx).into_any_element()
            }
            Overlay::Letters(letters) => letters.render(p, cx).into_any_element(),
            Overlay::History(message) => message.render(p, cx).into_any_element(),
            Overlay::Templates(templates) => templates.render(
                title.clone(),
                |template| {
                    cx.listener(move |workspace, _, window, cx| {
                        workspace.start_from(&template.value, window, cx)
                    })
                },
                cx.listener(|workspace, _, window, cx| workspace.dismiss_overlay(window, cx)),
                p,
                cx,
            ),
            Overlay::Link {
                input,
                invalid,
                is_new,
                ..
            } => div()
                .flex()
                .flex_col()
                .gap(metrics::DIALOG_GAP)
                .p(metrics::DIALOG_PAD)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr(link_title(*is_new))),
                )
                .child(
                    input_control(input, cx)
                        .id("link-target")
                        .aria_label(tr("link-destination")),
                )
                .when(!*is_new, |content| {
                    content.child(div().text_color(p.muted).child(tr("link-empty-removes")))
                })
                .when(*invalid, |content| {
                    content.child(
                        div()
                            .text_color(p.muted)
                            .child(tr("invalid-link-destination")),
                    )
                })
                .child(
                    div().flex().justify_end().child(
                        button("confirm-link", p, cx)
                            .label_text(tr(if *is_new { "insert-link" } else { "save" }), cx)
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.confirm_link(window, cx)
                            })),
                    ),
                )
                .into_any_element(),
            Overlay::NumberStart {
                input,
                typed,
                invalid,
                ..
            } => {
                let message = if *invalid {
                    tr("invalid-start-number")
                } else if *typed {
                    tr("start-numbering-typed")
                } else {
                    tr("start-numbering-hint")
                };
                let field = input_control(input, cx).id("number-start");
                let title = tr("start-numbering-label");
                Self::value_dialog(
                    title,
                    field,
                    message,
                    tr("save"),
                    Self::confirm_number_start,
                    p,
                    cx,
                )
            }
            Overlay::Custom {
                custom,
                input,
                invalid,
                ..
            } => {
                let field = input_control(input, cx).id("custom-value");
                let hint = div()
                    .when(*invalid, |hint| hint.text_color(cx.theme().danger))
                    .child(custom.hint());
                let action = if *custom == crate::custom::Custom::Room {
                    tr("explorer-open-row")
                } else {
                    tr("save")
                };
                Self::value_dialog(
                    custom.title(),
                    field,
                    hint,
                    action,
                    Self::confirm_custom,
                    p,
                    cx,
                )
            }
            Overlay::Settings(view) => {
                return Some(self.render_settings(view, p, window, cx));
            }
            Overlay::Recovery(drafts) => {
                return Some(crate::recovery::prompt(drafts, self, p, cx).into_any_element());
            }
        };
        Some(
            shell::picker::overlay(
                shell::picker::OverlayFrame {
                    title,
                    anchored: is_picker,
                    width: if is_picker
                        || matches!(
                            overlay,
                            Overlay::Fields(_) | Overlay::Send(_) | Overlay::Letters(_)
                        ) {
                        metrics::DIALOG_M
                    } else if matches!(overlay, Overlay::Templates(_)) {
                        metrics::DIALOG_L
                    } else {
                        metrics::DIALOG_S
                    },
                    focus: &self.overlay_focus,
                    content,
                },
                p,
                cx.listener(|workspace, _, window, cx| workspace.dismiss_overlay(window, cx)),
                cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
                    if workspace.overlay_focus.is_focused(window)
                        && workspace.template_key(&event.keystroke.key, window, cx)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    match event.keystroke.key.as_str() {
                        "escape" => workspace.dismiss_overlay(window, cx),
                        "down" | "up" if matches!(workspace.overlay, Some(Overlay::Picker(_))) => {
                            workspace.move_picker(event.keystroke.key == "down", cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                }),
            )
            .into_any_element(),
        )
    }

    fn picker(
        &self,
        picker: &Picker,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let matches = picker.matches(cx);
        let title = picker.title();
        let empty = (picker.loading || matches.is_empty()).then(|| {
            if picker.loading {
                tr("searching")
            } else if matches!(picker.kind, PickerKind::References) && picker.targets.is_empty() {
                tr("no-reference-targets")
            } else {
                tr("no-matches")
            }
        });
        let focus = match self.active_view() {
            Some(view) => view.focus_handle(cx),
            None => self.focus.clone(),
        };
        let keys = |action: Box<dyn Action>| {
            let binding = window.highest_precedence_binding_for_action_in(&*action, &focus)?;
            let keys = binding.keystrokes().iter();
            let keys = keys.map(|key| key.unparse(cx.platform_info().os));
            Some(SharedString::from(keys.collect::<Vec<_>>().join(" ")))
        };
        let rows: Vec<_> = matches
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let (label, hint) = match &item {
                    Match::Command(command) => (command.label(), keys(command.action())),
                    Match::Sheet(command) => (command.label(), keys(command.action())),
                    Match::Place(place) => (place.label.clone(), place.hint.clone()),
                    Match::Document(path) => {
                        let hint = path.parent().map(|parent| {
                            let relative = self
                                .tree
                                .as_ref()
                                .and_then(|tree| parent.strip_prefix(&tree.root).ok())
                                .filter(|relative| !relative.as_os_str().is_empty())
                                .unwrap_or(parent);
                            SharedString::from(relative.to_string_lossy().into_owned())
                        });
                        (path_name(path), hint)
                    }
                    Match::Reference(target) => {
                        let target = &picker.targets[*target];
                        let hint = match (&target.member, &target.label) {
                            (Some(member), Some(label)) => {
                                let mut args = fluent_bundle::FluentArgs::new();
                                args.set("member", member.as_ref());
                                args.set("label", label.as_ref());
                                Some(tr_args("reference-member-label", &args))
                            }
                            (member, label) => member.clone().or_else(|| label.clone()),
                        };
                        (target.text.clone(), hint)
                    }
                    Match::Insert(insert) => (insert.label.clone(), insert.hint.clone()),
                    Match::NewField(name) if name.is_empty() => (tr("new-field-to-insert"), None),
                    Match::NewField(name) => {
                        let mut args = fluent_bundle::FluentArgs::new();
                        args.set("name", name.as_str());
                        (tr_args("new-named-field-to-insert", &args), None)
                    }
                };
                let symbol = match &item {
                    Match::Insert(insert) if matches!(picker.kind, PickerKind::Symbols) => {
                        Some(insert.text.clone())
                    }
                    _ => None,
                };
                let id = match &item {
                    Match::Command(command) => command.name().into(),
                    Match::Sheet(command) => command.name().into(),
                    Match::Place(place) => place.id.clone(),
                    Match::Document(path) => {
                        std::sync::Arc::<std::path::Path>::from(path.as_path()).into()
                    }
                    Match::Reference(index) => ("reference", *index).into(),
                    Match::Insert(insert) => insert.text.clone().into(),
                    Match::NewField(_) => "new-field".into(),
                };
                let input_id = picker.input.entity_id();
                let choose = cx.listener(move |workspace, _: &(), window, cx| {
                    if let Some(Overlay::Picker(picker)) = &workspace.overlay
                        && picker.input.entity_id() == input_id
                        && picker.matches(cx).contains(&item)
                    {
                        workspace.choose(item.clone(), window, cx);
                    }
                });
                PickerRow {
                    id,
                    symbol,
                    label,
                    hint,
                    selected: index == picker.selected,
                    choose: Box::new(move |window, cx| choose(&(), window, cx)),
                }
            })
            .collect();
        shell::picker::PickerView {
            title,
            input: &picker.input,
            scroll: &picker.scroll,
            empty,
        }
        .render(rows, p, cx)
    }
}

fn link_title(is_new: bool) -> &'static str {
    match is_new {
        true => key("insert-link"),
        false => key("edit-link"),
    }
}
