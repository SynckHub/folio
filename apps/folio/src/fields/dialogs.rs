use std::collections::HashMap;

use fluent_bundle::FluentArgs;
use folio_format::{
    Currency, Evaluation, FieldType, FieldValue, Fields, FormulaResult, field_name, read_inputs,
};
use gpui_kit::{
    component::{
        button::ButtonVariants,
        input::{InputEvent, InputState},
    },
    prelude::*,
    *,
};

use super::{
    model::{Target, Use, UseSource, field_value, overlaps},
    rows::full_name,
    type_label,
};
use crate::{
    chrome::{ButtonLabel, button, input},
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    workspace::{Overlay, Workspace},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Number,
    Money,
    Percent,
    Date,
    Time,
    YesNo,
    Choice,
}

impl Kind {
    const ALL: [Self; 8] = [
        Self::Text,
        Self::Number,
        Self::Money,
        Self::Percent,
        Self::Date,
        Self::Time,
        Self::YesNo,
        Self::Choice,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Text => "fields-type-text",
            Self::Number => "fields-type-number",
            Self::Money => key("fields-type-money"),
            Self::Percent => "fields-type-percent",
            Self::Date => "fields-type-date",
            Self::Time => "fields-type-time",
            Self::YesNo => "fields-type-yes-no",
            Self::Choice => "fields-type-choice",
        }
    }

    /// Whether a formula can give its value.
    fn is_calculable(self) -> bool {
        matches!(
            self,
            Self::Number | Self::Money | Self::Percent | Self::Date
        )
    }

    fn from_type(kind: &FieldType) -> Self {
        match kind {
            FieldType::Text => Self::Text,
            FieldType::Number => Self::Number,
            FieldType::Money(_) => Self::Money,
            FieldType::Percent => Self::Percent,
            FieldType::Date => Self::Date,
            FieldType::Time => Self::Time,
            FieldType::YesNo => Self::YesNo,
            FieldType::Choice(_) => Self::Choice,
        }
    }
}

struct Form {
    kind: Kind,
    currency: Entity<InputState>,
    /// What can be chosen, with a comma between.
    choices: Entity<InputState>,
    expression: Entity<InputState>,
    /// What a calculation is given, as `days: number, amount: money`.
    inputs: Entity<InputState>,
    /// It has a formula already, which is not changed here.
    has_formula: bool,
    calculated: bool,
}

impl Form {
    fn new(
        field: &FieldValue,
        kind: &FieldType,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        Self {
            kind: Kind::from_type(kind),
            inputs: edit_input(&field.written_inputs(), window, cx),
            has_formula: field.formula().is_some(),
            expression: edit_input("", window, cx),
            calculated: false,
            choices: edit_input(
                &match kind {
                    FieldType::Choice(choices) => choices.join(", "),
                    _ => String::new(),
                },
                window,
                cx,
            ),
            currency: edit_input(
                match kind {
                    FieldType::Money(currency) => currency.code(),
                    _ => "",
                },
                window,
                cx,
            ),
        }
    }

    fn field_type(&self, cx: &App) -> Result<FieldType, SharedString> {
        Ok(match self.kind {
            Kind::Text => FieldType::Text,
            Kind::Number => FieldType::Number,
            Kind::Money => {
                let code = self.currency.read(cx).value().trim().to_ascii_uppercase();
                let currency = Currency::new(&code);
                FieldType::Money(currency.ok_or_else(|| tr("fields-invalid-currency"))?)
            }
            Kind::Percent => FieldType::Percent,
            Kind::Date => FieldType::Date,
            Kind::Time => FieldType::Time,
            Kind::YesNo => FieldType::YesNo,
            Kind::Choice => {
                let choices = self.choices.read(cx).value();
                let choices = choices.split(',').map(str::trim);
                let choices = choices.filter(|choice| !choice.is_empty());
                let choices: Vec<_> = choices.map(str::to_owned).collect();
                FieldType::choice(&choices).ok_or_else(|| tr("fields-invalid-choices"))?
            }
        })
    }

    fn new_value(&self, fields: &Fields, name: &str, cx: &App) -> Result<FieldValue, SharedString> {
        let kind = self.field_type(cx)?;
        if !self.calculated {
            return Ok(FieldValue::unfilled(kind));
        }
        let formula = self.expression.read(cx).value();
        let value = FieldValue::calculated(kind, &formula).expect("a numeric or date result type");
        let value = self.with_inputs(value, cx)?;
        if let FormulaResult::Error(error) = Evaluation::new(fields).draft(name, &value) {
            return Err(error.to_string().into());
        }
        Ok(value)
    }

    fn with_inputs(&self, value: FieldValue, cx: &App) -> Result<FieldValue, SharedString> {
        read_inputs(&self.inputs.read(cx).value())
            .and_then(|inputs| value.with_inputs(inputs))
            .map_err(|_| tr("fields-invalid-inputs"))
    }
}

enum Content {
    Create {
        group: bool,
        /// Write the new field at the caret.
        insert: bool,
        name: Entity<InputState>,
        first: Entity<InputState>,
        form: Form,
    },
    Rename {
        target: Target,
        name: Entity<InputState>,
        uses: Vec<Use>,
    },
    Type {
        target: Target,
        form: Form,
    },
    Uses {
        target: Target,
        uses: Vec<Use>,
        deleting: bool,
    },
}

pub(crate) struct FieldDialog {
    id: EntityId,
    content: Content,
    error: Option<SharedString>,
    confirm_clear: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

fn edit_input(text: &str, window: &mut Window, cx: &mut Context<Workspace>) -> Entity<InputState> {
    cx.new(|cx| {
        let mut input = InputState::new(window, cx);
        input.set_value(text.to_owned(), window, cx);
        input
    })
}

fn watch_input(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Subscription {
    cx.subscribe_in(input, window, |workspace, _, event, window, cx| {
        if let Some(Overlay::Fields(dialog)) = &mut workspace.overlay {
            match event {
                InputEvent::Change => {
                    dialog.error = None;
                    dialog.confirm_clear = false;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => workspace.confirm_field_dialog(window, cx),
                _ => {}
            }
        }
    })
}

impl Workspace {
    fn open_field_dialog(
        &mut self,
        id: EntityId,
        content: Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        let inputs = match &content {
            Content::Create {
                name, first, form, ..
            } => vec![
                name,
                first,
                &form.currency,
                &form.choices,
                &form.expression,
                &form.inputs,
            ],
            Content::Rename { name, .. } => vec![name],
            Content::Type { form, .. } => vec![&form.currency, &form.choices, &form.inputs],
            Content::Uses { .. } => Vec::new(),
        };
        let subscriptions = inputs
            .iter()
            .map(|input| watch_input(input, window, cx))
            .collect();
        self.remember_overlay_focus(window, cx);
        match &content {
            Content::Create { name, .. } | Content::Rename { name, .. } => {
                name.focus_handle(cx).focus(window, cx)
            }
            _ => focus.focus(window, cx),
        }
        self.overlay = Some(Overlay::Fields(FieldDialog {
            id,
            content,
            error: None,
            confirm_clear: false,
            focus,
            _subscriptions: subscriptions,
        }));
        cx.notify();
    }

    fn fields_for_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let id = self.current_fields()?;
        self.commit_fields_draft(id, window, cx);
        self.tabs.fields(id)?.draft.is_none().then_some(id)
    }

    pub(crate) fn new_field_dialog(
        &mut self,
        group: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.fields_for_dialog(window, cx) else {
            return;
        };
        let prefix = self
            .selected_field(cx)
            .filter(|target| target.group && !group)
            .map(|target| target.key)
            .or_else(|| {
                let table = self.tabs.fields(id).filter(|_| !group)?;
                let selected = table.selected.as_ref().map(|target| &target.key);
                let of_selected = selected.and_then(|key| key.split('.').next());
                table.file.clone().or(of_selected.map(str::to_owned))
            })
            .map(|of| format!("{of}."))
            .unwrap_or_default();
        let name = edit_input(&prefix, window, cx);
        let first = edit_input("", window, cx);
        let form = Form::new(&FieldValue::default(), &FieldType::Text, window, cx);
        self.open_field_dialog(
            id,
            Content::Create {
                group,
                insert: false,
                name,
                first,
                form,
            },
            window,
            cx,
        );
    }

    /// Ask for a field that the folio does not have yet, and write it at the
    /// caret.
    pub(crate) fn new_field_to_insert(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        // The file that it probably goes in, for a name that says none.
        let name = if name.contains('.') {
            name.to_owned()
        } else {
            let values = self.tabs.get(id).unwrap().read(cx).field_values(cx);
            format!("{}.{name}", values.files().next().unwrap_or("deal"))
        };
        let content = Content::Create {
            group: false,
            insert: true,
            name: edit_input(&name, window, cx),
            first: edit_input("", window, cx),
            form: Form::new(&FieldValue::default(), &FieldType::Text, window, cx),
        };
        self.open_field_dialog(id, content, window, cx);
    }

    pub(crate) fn show_field_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.fields_for_dialog(window, cx) else {
            return;
        };
        if self.selected_field(cx).is_some() {
            self.begin_field_name(id, None, window, cx);
        }
    }

    pub(crate) fn rename_file_of_fields(
        &mut self,
        id: EntityId,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename_target(id, Target::file(file), window, cx);
    }

    fn rename_target(
        &mut self,
        id: EntityId,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let uses = self.field_model(id, cx).uses(&target);
        let name = edit_input(&target.key, window, cx);
        self.open_field_dialog(id, Content::Rename { target, name, uses }, window, cx);
    }

    pub(super) fn open_field_type(
        &mut self,
        id: EntityId,
        key: &str,
        kind: Option<FieldType>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fields_for_dialog(window, cx) != Some(id) {
            return;
        }
        let target = Target::field(key);
        let value = field_value(
            &self.tabs.get(id).unwrap().read(cx).field_values(cx),
            &target,
        );
        let kind = kind.unwrap_or_else(|| value.kind().clone());
        let form = Form::new(&value, &kind, window, cx);
        self.open_field_dialog(id, Content::Type { target, form }, window, cx);
    }

    pub(crate) fn show_field_uses(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.fields_for_dialog(window, cx) else {
            return;
        };
        let Some(target) = self.selected_field(cx) else {
            return;
        };
        let uses = self.field_model(id, cx).uses(&target);
        self.open_field_dialog(
            id,
            Content::Uses {
                target,
                uses,
                deleting: false,
            },
            window,
            cx,
        );
    }

    pub(crate) fn delete_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.fields_for_dialog(window, cx) else {
            return;
        };
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let chosen = self.chosen_fields(id, &rows);
        self.delete_targets(id, chosen, window, cx);
    }

    pub(crate) fn delete_file_of_fields(
        &mut self,
        id: EntityId,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_targets(id, vec![Target::file(file)], window, cx);
    }

    fn delete_targets(
        &mut self,
        id: EntityId,
        targets: Vec<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let used = match self.current_field_usage(id, cx) {
            Ok(list) => {
                let uses = targets.iter().map(|target| (target, list.uses(target)));
                uses.into_iter().find(|(_, uses)| !uses.is_empty())
            }
            Err(error) => {
                self.status = Some(crate::diagnostics::file_diagnostic(&error).render());
                cx.notify();
                return;
            }
        };
        if let Some((target, uses)) = used {
            let target = target.clone();
            self.open_field_dialog(
                id,
                Content::Uses {
                    target,
                    uses,
                    deleting: true,
                },
                window,
                cx,
            );
            return;
        }
        let mut fields = self
            .tabs
            .get(id)
            .unwrap()
            .read(cx)
            .field_values(cx)
            .into_owned();
        let keys: Vec<_> = fields
            .iter()
            .filter(|(name, _)| targets.iter().any(|target| target.matches(name)))
            .map(|(name, _)| name.to_owned())
            .collect();
        for key in keys {
            fields.remove(&key);
        }
        for target in targets.iter().filter(|target| target.is_file()) {
            fields.remove_file(&target.key);
            if let Some(table) = self.tabs.fields_mut(id) {
                table.file.take_if(|file| *file == target.key);
            }
        }
        self.update_fields(id, fields, cx);
    }

    pub(crate) fn toggle_unfilled_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.fields_for_dialog(window, cx) {
            let table = self.tabs.fields_mut(id).unwrap();
            table.unfilled = !table.unfilled;
            cx.notify();
        }
    }

    pub(super) fn confirm_field_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Fields(dialog)) = &self.overlay else {
            return;
        };
        let id = dialog.id;
        let result = match &dialog.content {
            Content::Create {
                group,
                insert,
                name,
                first,
                form,
            } => {
                let insert = *insert;
                let values = self.tabs.get(id).unwrap().read(cx).field_values(cx);
                let written =
                    |input: &Entity<InputState>| full_name("", &input.read(cx).value(), &values);
                let (name, first) = (&written(name), &written(first));
                let full_name = if *group {
                    format!("{name}.{first}")
                } else {
                    name.to_owned()
                };
                let list = if insert {
                    self.all_fields(id, cx)
                } else {
                    self.field_model(id, cx)
                };
                if !field_name(&full_name) || (*group && (!field_name(name) || !field_name(first)))
                {
                    Err(tr("fields-name-letter"))
                } else if !full_name.contains('.') {
                    Err(tr("fields-needs-file"))
                } else if list
                    .keys()
                    .any(|key| overlaps(key, if *group { name } else { &full_name }))
                {
                    Err(tr("fields-name-conflict"))
                } else {
                    let values = self.tabs.get(id).unwrap().read(cx).field_values(cx);
                    let value = form.new_value(&values, &full_name, cx);
                    value.map(|value| {
                        let text = text_for(&full_name, Some(&value));
                        self.set_field_value(id, &full_name, value, cx);
                        if insert {
                            self.dismiss_overlay(window, cx);
                            self.insert_text(&text, window, cx);
                        } else {
                            self.select_target(id, Target::field(&full_name), cx);
                        }
                    })
                }
            }
            Content::Rename { target, name, .. } => {
                let target = target.clone();
                let values = self.tabs.get(id).unwrap().read(cx).field_values(cx);
                let name = full_name("", &name.read(cx).value(), &values);
                if !field_name(&name) {
                    Err(tr("fields-name-letter"))
                } else if !target.is_file() && !name.contains('.') {
                    Err(tr("fields-needs-file"))
                } else if name == target.key {
                    Err(tr("fields-unchanged-name"))
                } else {
                    self.rename_field_target(id, &target, &name, window, cx)
                        .map(|()| {
                            self.select_target(
                                id,
                                Target {
                                    key: name.clone(),
                                    group: target.group,
                                },
                                cx,
                            );
                            self.tabs
                                .fields_mut(id)
                                .unwrap()
                                .rename_undo
                                .push((target, name));
                        })
                }
            }
            Content::Type { target, form } => {
                let target = target.clone();
                let kind = match form.field_type(cx) {
                    Ok(kind) => kind,
                    Err(reason) => {
                        self.field_dialog_error(reason, cx);
                        return;
                    }
                };
                let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
                let field = field_value(&fields, &target);
                let converted = field.convert(kind.clone(), fields.numbers());
                let converted = match converted {
                    Ok(converted) if form.has_formula => {
                        let converted = match form.with_inputs(converted, cx) {
                            Ok(converted) => converted,
                            Err(reason) => {
                                self.field_dialog_error(reason, cx);
                                return;
                            }
                        };
                        let result = Evaluation::new(&fields).draft(&target.key, &converted);
                        match result {
                            FormulaResult::Error(error) if field.inputs() != converted.inputs() => {
                                self.field_dialog_error(error.to_string().into(), cx);
                                return;
                            }
                            FormulaResult::Error(_) if field.kind() != &kind => {
                                Err(folio_format::InvalidFieldValue)
                            }
                            _ => Ok(converted),
                        }
                    }
                    converted => converted,
                };
                let value = match converted {
                    Ok(value) => value,
                    Err(_) if dialog.confirm_clear => FieldValue::unfilled(kind),
                    Err(_) => {
                        if let Some(Overlay::Fields(dialog)) = &mut self.overlay {
                            dialog.confirm_clear = true;
                        }
                        self.field_dialog_error(tr("fields-conversion-clears"), cx);
                        return;
                    }
                };
                self.set_field_value(id, &target.key, value, cx);
                Ok(())
            }
            Content::Uses { .. } => return,
        };
        match result {
            Ok(()) => self.dismiss_overlay(window, cx),
            Err(error) => self.field_dialog_error(error, cx),
        }
    }

    fn field_dialog_error(&mut self, error: SharedString, cx: &mut Context<Self>) {
        if let Some(Overlay::Fields(dialog)) = &mut self.overlay {
            dialog.error = Some(error);
            cx.notify();
        }
    }
}

/// What a document has where it shows a field, with the names of what a calculation is given
/// for somebody to write over.
pub(crate) fn text_for(name: &str, field: Option<&FieldValue>) -> String {
    let inputs = field.map_or(&[][..], FieldValue::inputs);
    if inputs.is_empty() {
        return format!("{{{{{name}}}}}");
    }
    let inputs: Vec<&str> = inputs.iter().map(|(name, _)| name.as_str()).collect();
    format!("{{{{={name}({})}}}}", inputs.join(", "))
}

fn form_row(label: SharedString, element: impl IntoElement) -> Div {
    div()
        .flex()
        .min_h(metrics::FORM_ROW)
        .items_center()
        .gap(metrics::S8)
        .child(div().w(metrics::FORM_LABEL).flex_shrink_0().child(label))
        .child(div().flex_1().min_w(Pixels::ZERO).child(element))
}

fn impact(target: &Target, name: &str, uses: &[Use]) -> (SharedString, Vec<SharedString>) {
    let mut args = FluentArgs::new();
    args.set("old", target.key.as_str());
    args.set("new", name);
    let mut totals: HashMap<&str, (&str, usize)> = HashMap::new();
    let mut order = Vec::new();
    let (mut formulas, mut cells) = (0, 0);
    for usage in uses {
        match &usage.source {
            UseSource::Document { file, document, .. } => {
                let (_, total) = totals.entry(file).or_insert_with(|| {
                    order.push(file.as_str());
                    (document, 0)
                });
                *total += 1;
            }
            UseSource::Formula { .. } => formulas += 1,
            UseSource::Sheet { .. } => cells += 1,
        }
    }
    args.set("uses", uses.len() - formulas - cells);
    let document_count = order.len();
    args.set("documents", document_count);
    let mut documents: Vec<_> = order
        .into_iter()
        .map(|file| {
            let (document, count) = totals[file];
            let mut args = FluentArgs::new();
            args.set("document", document);
            args.set("count", count);
            tr_args("fields-rename-document", &args)
        })
        .collect();
    if formulas > 0 {
        let mut args = FluentArgs::new();
        args.set("count", formulas);
        documents.push(tr_args("fields-rename-formulas", &args));
    }
    if cells > 0 {
        let mut args = FluentArgs::new();
        args.set("count", cells);
        documents.push(tr_args("fields-rename-sheets", &args));
    }
    let summary = if document_count == 0 && formulas + cells > 0 {
        tr_args("fields-rename-heading", &args)
    } else {
        tr_args("fields-rename-impact", &args)
    };
    (summary, documents)
}

fn type_form(form: &Form, p: Palette, cx: &Context<Workspace>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(metrics::S4)
        .child(form_row(
            tr("fields-type"),
            div().flex().flex_wrap().gap(metrics::S4).children(
                Kind::ALL
                    .into_iter()
                    .filter(|kind| !form.calculated || kind.is_calculable())
                    .map(|kind| {
                        button(kind.key(), p, cx)
                            .label_text(tr(kind.key()), cx)
                            .when(form.kind == kind, |button| button.bg(p.selection))
                            .on_click(cx.listener(move |workspace, _, _, cx| {
                                let Some(Overlay::Fields(dialog)) = &mut workspace.overlay else {
                                    return;
                                };
                                match &mut dialog.content {
                                    Content::Create { form, .. } | Content::Type { form, .. } => {
                                        form.kind = kind
                                    }
                                    _ => return,
                                }
                                dialog.error = None;
                                dialog.confirm_clear = false;
                                cx.notify();
                            }))
                    }),
            ),
        ))
        .when(form.kind == Kind::Money, |body| {
            body.child(form_row(
                tr("fields-currency"),
                input(&form.currency, cx).aria_label(tr("fields-currency")),
            ))
        })
        .when(form.kind == Kind::Choice, |body| {
            body.child(form_row(
                tr("fields-choices"),
                input(&form.choices, cx).aria_label(tr("fields-choices")),
            ))
        })
        .when(form.calculated || form.has_formula, |body| {
            body.child(form_row(
                tr("fields-inputs"),
                input(&form.inputs, cx)
                    .id("fields-inputs")
                    .aria_label(tr("fields-inputs")),
            ))
            .child(
                div()
                    .text_color(p.muted)
                    .text_size(metrics::text_caption(cx))
                    .child(tr("fields-inputs-hint")),
            )
        })
}

impl FieldDialog {
    pub(crate) fn labels(&self) -> (SharedString, Option<SharedString>) {
        match &self.content {
            Content::Create { group, .. } => (
                tr(if *group {
                    "fields-new-group"
                } else {
                    "fields-new"
                }),
                Some(tr("fields-create")),
            ),
            Content::Rename { target, .. } => (
                tr(if target.group {
                    key("fields-rename-group")
                } else {
                    key("fields-rename-field")
                }),
                Some(tr("fields-rename")),
            ),
            Content::Type { .. } => (
                tr("fields-change-type"),
                Some(tr(if self.confirm_clear {
                    key("fields-change-and-clear")
                } else {
                    "fields-change-type"
                })),
            ),
            Content::Uses { deleting, .. } => (
                tr(if *deleting {
                    key("fields-delete-blocked")
                } else {
                    "fields-go-to-uses"
                }),
                None,
            ),
        }
    }

    pub(crate) fn render(&self, workspace: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
        let (title, confirm) = self.labels();
        let mut body = div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(metrics::DIALOG_GAP)
            .p(metrics::DIALOG_PAD)
            .text_size(metrics::text(cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title));
        body = match &self.content {
            Content::Create {
                group,
                name,
                first,
                form,
                ..
            } => body
                .child(form_row(
                    tr(if *group {
                        key("fields-group-name")
                    } else {
                        "fields-name"
                    }),
                    input(name, cx).aria_label(tr("fields-name")),
                ))
                .when(*group, |body| {
                    body.child(form_row(
                        tr("fields-first-field"),
                        input(first, cx)
                            .id("fields-first-field")
                            .aria_label(tr("fields-first-field")),
                    ))
                })
                .when(!*group, |body| {
                    body.child(
                        button("fields-calculated", p, cx)
                            .label_text(tr("fields-calculated"), cx)
                            .when(form.calculated, |button| button.bg(p.selection))
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                let Some(Overlay::Fields(FieldDialog {
                                    content: Content::Create { form, .. },
                                    error,
                                    ..
                                })) = &mut workspace.overlay
                                else {
                                    return;
                                };
                                form.calculated = !form.calculated;
                                if form.calculated && !form.kind.is_calculable() {
                                    form.kind = Kind::Number;
                                }
                                *error = None;
                                cx.notify();
                            })),
                    )
                })
                .child(type_form(form, p, cx))
                .when(form.calculated, |body| {
                    let fields = workspace
                        .tabs
                        .get(self.id)
                        .unwrap()
                        .read(cx)
                        .field_values(cx);
                    let name = name.read(cx).value();
                    let error = if form.expression.read(cx).value().is_empty() {
                        None
                    } else {
                        form.new_value(&fields, name.trim(), cx).err()
                    };
                    body.child(form_row(
                        tr("fields-expression"),
                        input(&form.expression, cx)
                            .id("fields-expression")
                            .aria_label(tr("fields-expression")),
                    ))
                    .when_some(error, |body, error| {
                        body.child(div().text_color(p.markup).child(error))
                    })
                }),
            Content::Rename { target, name, uses } => {
                let (summary, documents) = impact(target, name.read(cx).value().trim(), uses);
                body.child(form_row(
                    tr("fields-current-name"),
                    div().child(target.key.clone()),
                ))
                .child(form_row(
                    tr("fields-new-name"),
                    input(name, cx)
                        .id("fields-rename-input")
                        .aria_label(tr("fields-new-name")),
                ))
                .child(
                    div()
                        .id("fields-rename-impact")
                        .flex()
                        .flex_col()
                        .gap(metrics::S4)
                        .p(metrics::S12)
                        .bg(p.panel)
                        .rounded(metrics::RADIUS)
                        .max_h(metrics::PICKER_RESULTS_MAX_HEIGHT)
                        .overflow_y_scroll()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(summary))
                        .children(
                            documents
                                .into_iter()
                                .map(|document| div().text_color(p.muted).child(document)),
                        ),
                )
            }
            Content::Type { target, form } => {
                let old = field_value(
                    &workspace
                        .tabs
                        .get(self.id)
                        .unwrap()
                        .read(cx)
                        .field_values(cx),
                    target,
                );
                body.child(form_row(
                    folio_editor::field_label(&target.key),
                    div().child(type_label(old.kind())),
                ))
                .child(type_form(form, p, cx))
            }
            Content::Uses { target, uses, .. } => {
                let id = self.id;
                body.child(div().text_color(p.muted).child(target.key.clone()))
                    .child(
                        div()
                            .id("fields-use-list")
                            .flex()
                            .flex_col()
                            .max_h(metrics::PICKER_RESULTS_MAX_HEIGHT)
                            .overflow_y_scroll()
                            .when(uses.is_empty(), |list| list.child(tr("fields-no-uses")))
                            .children(uses.iter().enumerate().map(|(index, usage)| {
                                let mut args = FluentArgs::new();
                                let location = match &usage.source {
                                    UseSource::Formula { field } => {
                                        args.set("field", field.as_str());
                                        tr_args("fields-use-formula", &args)
                                    }
                                    UseSource::Sheet { place } => place.clone().into(),
                                    UseSource::Document { document, line, .. } => {
                                        args.set("document", document.as_str());
                                        args.set("line", *line);
                                        tr_args("fields-use-location", &args)
                                    }
                                };
                                let usage = usage.clone();
                                button(("field-use", index), p, cx)
                                    .h(metrics::row_double(cx))
                                    .flex_shrink_0()
                                    .justify_start()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w(Pixels::ZERO)
                                            .items_start()
                                            .w_full()
                                            .child(div().truncate().child(location))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(metrics::text_small(cx))
                                                    .text_color(p.muted)
                                                    .child(usage.excerpt.clone()),
                                            ),
                                    )
                                    .on_click(cx.listener(move |workspace, _, window, cx| {
                                        workspace.open_field_use(id, &usage, window, cx);
                                    }))
                            })),
                    )
            }
        };
        body.when_some(self.error.clone(), |body, error| {
            body.child(div().text_color(p.markup).child(error))
        })
        .child(
            div()
                .flex()
                .justify_end()
                .gap(metrics::S8)
                .child(
                    button("fields-dialog-close", p, cx)
                        .label_text(
                            tr(if confirm.is_some() {
                                "cancel"
                            } else {
                                key("fields-close")
                            }),
                            cx,
                        )
                        .on_click(cx.listener(|workspace, _, window, cx| {
                            workspace.dismiss_overlay(window, cx)
                        })),
                )
                .when_some(confirm, |row, label| {
                    row.child(
                        button("fields-dialog-confirm", p, cx)
                            .primary()
                            .label_text(label, cx)
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.confirm_field_dialog(window, cx)
                            })),
                    )
                }),
        )
    }
}

#[cfg(debug_assertions)]
impl Workspace {
    pub(super) fn stage_field_rename_capture(
        &mut self,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_field_rename(window, cx);
        if let Some(Overlay::Fields(FieldDialog {
            content: Content::Rename { name, .. },
            ..
        })) = &self.overlay
        {
            name.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx)
            });
        }
    }
}
