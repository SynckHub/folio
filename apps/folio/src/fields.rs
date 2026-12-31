use std::{borrow::Cow, cell::RefCell, collections::HashSet, path::PathBuf, sync::Arc};

use fluent_bundle::FluentArgs;
use folio_format::{Evaluation, FieldType, FieldValue, Fields, FormulaResult, InputType};
use gpui_kit::{
    component::{
        Sizable,
        calendar::{Calendar, CalendarEvent, CalendarState, Date},
        input::{
            Enter, Escape, IndentInline, InputEvent, InputState, OutdentInline, Redo as InputRedo,
            RopeExt, Textarea, TextareaState, Undo as InputUndo,
        },
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
        popover::Popover,
        switch::Switch,
    },
    prelude::*,
    *,
};

use shell::widgets::MenuTrigger as _;

mod dialogs;
mod model;
mod operations;
mod rows;

use crate::{
    chrome::{ButtonLabel, button, icon},
    document_view::DiskStamp,
    documents::DocumentView,
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    scrollbar::PanelList,
    tabs::TabId,
    ui_assets::{COLOR_FIELDS, regular},
    workspace::Workspace,
};
pub(crate) use dialogs::{FieldDialog, text_for};
use model::{Row, Target, field_value};
use operations::Saved;

impl DocumentView {
    pub(crate) fn field_values<'a>(&'a self, cx: &'a App) -> Cow<'a, Fields> {
        self.editor.read(cx).package_fields().map_or_else(
            || Cow::Owned(Fields::default()),
            |fields| Cow::Borrowed(fields.as_ref()),
        )
    }

    pub(crate) fn commit_field(&mut self, key: &str, value: &str, cx: &mut Context<Self>) -> bool {
        self.commit_fields([(key.to_owned(), FieldValue::text(value))], cx)
    }

    /// Give fields their values, as one step to undo.
    pub(crate) fn commit_fields(
        &mut self,
        values: impl IntoIterator<Item = (String, FieldValue)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(before) = self.editor.read(cx).package_fields().cloned() else {
            return false;
        };
        let mut fields = (*before).clone();
        let mut changed = false;
        for (name, value) in values {
            changed |= fields.get(&name).cloned().unwrap_or_default() != value
                && fields.set_field(&name, value).expect("valid field name");
        }
        if !changed {
            return false;
        }
        self.editor.update(cx, |editor, cx| {
            editor.set_package_fields(Some(Arc::new(fields)), cx);
            editor.record_field_edit(before)
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Column {
    Field,
    #[default]
    Value,
    Uses,
}

impl Column {
    const ALL: [Self; 3] = [Self::Field, Self::Value, Self::Uses];

    fn key(self) -> &'static str {
        match self {
            Self::Field => "fields-name",
            Self::Value => key("fields-value"),
            Self::Uses => key("fields-uses"),
        }
    }

    fn width(self, cell: Div) -> Div {
        match self {
            Self::Field => cell
                .w(relative(0.39))
                .min_w(metrics::FIELD_NAME_MIN_WIDTH)
                .flex_shrink_0(),
            Self::Value => cell.flex_1().min_w(Pixels::ZERO),
            Self::Uses => cell
                .w(metrics::FIELD_USES_WIDTH)
                .flex_shrink_0()
                .justify_center(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cell {
    row: usize,
    column: Column,
}

impl Cell {
    fn moved(self, movement: Movement, rows: usize) -> Self {
        let row = self.row.min(rows.saturating_sub(1));
        let column = self.column as usize;
        let columns = Column::ALL.len();
        let (row, column) = match movement {
            Movement::Up => (row.saturating_sub(1), column),
            Movement::Down => ((row + 1).min(rows.saturating_sub(1)), column),
            Movement::Left => (row, column.saturating_sub(1)),
            Movement::Right => (row, (column + 1).min(columns - 1)),
            Movement::Next | Movement::Previous => {
                let index = row * columns + column;
                let next = if movement == Movement::Next {
                    (index + 1).min((rows * columns).saturating_sub(1))
                } else {
                    index.saturating_sub(1)
                };
                (next / columns, next % columns)
            }
        };
        Self {
            row,
            column: Column::ALL[column],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Movement {
    Up,
    Down,
    Left,
    Right,
    Next,
    Previous,
}

struct Draft {
    input: Entity<TextareaState>,
    /// The value of a field, or its name.
    column: Column,
    /// A field that is made just now, and the next one comes after it.
    adding: bool,
    key: String,
    /// The name is that of a file or a group.
    group: bool,
    kind: FieldType,
    initial: Option<SharedString>,
    formula: bool,
    /// Of the calculation that is edited.
    inputs: Vec<(String, InputType)>,
    date: Option<(Entity<CalendarState>, Subscription)>,
    _subscription: Subscription,
}

impl Draft {
    /// What is typed: a value, `=price.total*2` from the fields, or `=Sale!Price` from a sheet.
    fn value(&self, fields: &Fields, cx: &App) -> Result<Option<FieldValue>, SharedString> {
        let value = self.input.read(cx).value();
        if self.initial.as_ref() == Some(&value) {
            return Ok(None);
        }
        let invalid = |_| invalid_value(&self.kind);
        if let Some(from) = value.trim().strip_prefix('=').map(str::trim) {
            let is_name = from.starts_with(char::is_alphabetic)
                && !from.contains(|letter: char| !letter.is_alphanumeric() && letter != ' ');
            return match from.contains('!') || is_name {
                // Who takes it fills it from the sheet.
                true => FieldValue::unfilled(self.kind.clone())
                    .with_source(Some(from))
                    .map_err(invalid),
                false => self.calculated(from, fields),
            }
            .map(Some);
        }
        if self.adding {
            return Ok(Some(FieldValue::guessed(&value, fields.numbers())));
        }
        match FieldValue::from_typed(self.kind.clone(), &value, fields.numbers()) {
            // What was a calculation can be written without its sign.
            Err(_) if self.formula => self.calculated(&value, fields),
            value => value.map_err(invalid),
        }
        .map(Some)
    }

    /// A calculation, with the type of the field, or for text the first that fits what it gives.
    fn calculated(&self, expression: &str, fields: &Fields) -> Result<FieldValue, SharedString> {
        let kinds = match self.kind.is_calculable() {
            true => vec![self.kind.clone()],
            false => {
                let used = fields.iter().map(|(_, field)| field.kind().clone());
                let money = used.filter(|kind| matches!(kind, FieldType::Money(_)));
                [FieldType::Number, FieldType::Percent, FieldType::Date]
                    .into_iter()
                    .chain(money)
                    .collect()
            }
        };
        let mut problem = None;
        for kind in kinds {
            let field = FieldValue::calculated(kind, expression)
                .and_then(|field| field.with_inputs(self.inputs.clone()))
                .map_err(|_| invalid_value(&self.kind))?;
            match Evaluation::new(fields).draft(&self.key, &field) {
                FormulaResult::Error(error) => {
                    problem.get_or_insert_with(|| error.to_string());
                }
                _ => return Ok(field),
            }
        }
        Err(problem.unwrap_or_default().into())
    }

    fn error(&self, fields: &Fields, cx: &App) -> Option<SharedString> {
        self.value(fields, cx).err()
    }
}

pub(crate) struct FieldsTable {
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    cell: Cell,
    selected: Option<Target>,
    /// Where a selection of several rows starts.
    anchor: Option<Target>,
    draft: Option<Draft>,
    collapsed: HashSet<String>,
    /// The file whose fields it shows, when it does not show those of all.
    pub(super) file: Option<String>,
    pub(super) search: Entity<InputState>,
    pub(super) unfilled: bool,
    archive: RefCell<Option<(PathBuf, DiskStamp, Saved)>>,
    rename_undo: Vec<(Target, String)>,
    _search_watch: Subscription,
}

impl FieldsTable {
    fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("fields-search")));
        let watch = cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            cell: Cell::default(),
            selected: None,
            anchor: None,
            draft: None,
            collapsed: HashSet::new(),
            file: None,
            search,
            unfilled: false,
            archive: RefCell::new(None),
            rename_undo: Vec::new(),
            _search_watch: watch,
        }
    }

    /// Selects from where the selection starts to a cell.
    fn extend(&mut self, cell: Cell, rows: &[Row]) {
        let active = self.active_cell(rows).row;
        let start = rows.get(active).map(|row| row.target.clone());
        let anchor = self.anchor.take().or(start);
        self.select(cell, rows);
        self.anchor = anchor;
    }

    fn select(&mut self, cell: Cell, rows: &[Row]) {
        self.cell = cell;
        self.anchor = None;
        self.selected = rows.get(cell.row).map(|row| row.target.clone());
        self.scroll.scroll_to_item(cell.row);
    }

    /// The rows from where the selection starts to the active one.
    fn chosen_rows(&self, rows: &[Row]) -> std::ops::Range<usize> {
        let row = self.active_cell(rows).row;
        let anchor = self.anchor.as_ref();
        let anchor = anchor.and_then(|target| rows.iter().position(|row| &row.target == target));
        let anchor = anchor.unwrap_or(row);
        anchor.min(row)..anchor.max(row) + 1
    }

    fn active_cell(&self, rows: &[Row]) -> Cell {
        let row = self
            .selected
            .as_ref()
            .and_then(|target| rows.iter().position(|row| &row.target == target))
            .unwrap_or_else(|| match self.selected {
                Some(_) => self.cell.row.min(rows.len().saturating_sub(1)),
                None => rows.iter().position(|row| !row.target.group).unwrap_or(0),
            });
        Cell {
            row,
            column: self.cell.column,
        }
    }
}

pub(crate) fn tab_title(folio: &str, file: Option<&str>) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("folio", folio.to_owned());
    let Some(file) = file else {
        return tr_args("fields-tab-title", &args);
    };
    args.set("file", file.to_owned());
    tr_args("fields-file-tab-title", &args)
}

pub(crate) fn bindings() -> [KeyBinding; 8] {
    use folio_editor::command::{Copy, Cut, Paste, SelectAll};
    let [all, copy, cut, paste] = if cfg!(target_os = "macos") {
        ["cmd-a", "cmd-c", "cmd-x", "cmd-v"]
    } else {
        ["ctrl-a", "ctrl-c", "ctrl-x", "ctrl-v"]
    };
    let context = Some("FolioFields");
    [
        KeyBinding::new(all, SelectAll, context),
        KeyBinding::new(copy, Copy, context),
        KeyBinding::new(cut, Cut, context),
        KeyBinding::new(paste, Paste, context),
        KeyBinding::new("tab", IndentInline, context),
        KeyBinding::new("shift-tab", OutdentInline, context),
        KeyBinding::new(
            "enter",
            Enter {
                secondary: false,
                shift: false,
            },
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-enter"
            } else {
                "ctrl-enter"
            },
            Enter {
                secondary: true,
                shift: false,
            },
            context,
        ),
    ]
}

fn type_label(kind: &FieldType) -> SharedString {
    match kind {
        FieldType::Text => tr("fields-type-text"),
        FieldType::Number => tr("fields-type-number"),
        FieldType::Money(currency) => {
            let mut args = FluentArgs::new();
            args.set("currency", currency.code());
            tr_args("fields-type-money-currency", &args)
        }
        FieldType::Percent => tr("fields-type-percent"),
        FieldType::Date => tr("fields-type-date"),
        FieldType::Time => tr("fields-type-time"),
        FieldType::YesNo => tr("fields-type-yes-no"),
        FieldType::Choice(_) => tr("fields-type-choice"),
    }
}

fn display(value: &FieldValue) -> SharedString {
    match (value.kind(), value.canonical()) {
        (FieldType::YesNo, Some("true")) => tr("fields-yes"),
        (FieldType::YesNo, Some("false")) => tr("fields-no"),
        _ => value
            .display()
            .map_or_else(|| tr("fields-empty"), |text| text.to_owned().into()),
    }
}

fn invalid_value(kind: &FieldType) -> SharedString {
    if let FieldType::Choice(choices) = kind {
        let mut args = FluentArgs::new();
        args.set("choices", choices.join(", "));
        return tr_args("fields-invalid-choice", &args);
    }
    tr(match kind {
        FieldType::Percent => key("fields-invalid-percent"),
        FieldType::Time => key("fields-invalid-time"),
        FieldType::Number => key("fields-invalid-number"),
        FieldType::Money(_) => key("fields-invalid-money"),
        FieldType::Date => key("fields-invalid-date"),
        _ => key("fields-invalid-value"),
    })
}

impl Workspace {
    fn visible_fields(&self, id: EntityId, list: &model::List, cx: &App) -> Vec<Row> {
        let table = self.tabs.fields(id).unwrap();
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let search = table.search.read(cx).value().trim().to_lowercase();
        let file = table.file.as_deref();
        let rows = list.rows(&fields, &table.collapsed, table.unfilled, &search, file);
        match table.unfilled || !search.is_empty() {
            true => rows,
            false => Self::with_adding_rows(table, rows),
        }
    }

    /// The file whose fields a tab shows, when it does not show those of all.
    pub(crate) fn file_of_fields(&self, id: EntityId) -> Option<&str> {
        self.tabs.fields(id)?.file.as_deref()
    }

    fn select_target(&mut self, id: EntityId, target: Target, cx: &App) {
        let table = self.tabs.fields_mut(id).unwrap();
        let shown = table.file.as_deref().map(Target::file);
        if shown.is_some_and(|file| !file.matches(&target.key)) {
            table.file = None;
        }
        for (index, _) in target.key.match_indices('.') {
            table.collapsed.remove(&target.key[..index]);
        }
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        if let Some(row) = rows.iter().position(|row| row.target == target) {
            self.tabs.fields_mut(id).unwrap().select(
                Cell {
                    row,
                    column: if target.group {
                        Column::Field
                    } else {
                        Column::Value
                    },
                },
                &rows,
            );
        }
    }

    pub(crate) fn show_fields(
        &mut self,
        offset: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tabs.active_id() {
            self.show_fields_in(id, offset, window, cx);
        } else if let Some(root) = self.active_root(cx) {
            // A sheet is in front.
            self.open_fields_of(&root, None, window, cx);
        }
    }

    pub(crate) fn show_fields_in(
        &mut self,
        id: EntityId,
        offset: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.tabs.get(id).cloned() else {
            return;
        };
        let view = document.read(cx);
        let key = offset.and_then(|offset| {
            view.syntax
                .document
                .fields()
                .find(|field| field.node.span().start == offset)
                .map(|field| Target::field(field.name))
        });
        let root = view.folio_path();
        let id = self
            .tabs
            .entries()
            .iter()
            .find(|tab| {
                root.is_some()
                    && self.tabs.fields(tab.entity_id()).is_some()
                    && tab.read(cx).folio_path() == root
            })
            .map_or(document.entity_id(), Entity::entity_id);
        if self.tabs.fields(id).is_none() {
            let mut table = FieldsTable::new(window, cx);
            if let Some(target) = &key {
                table.selected = Some(target.clone());
            }
            self.tabs.open_fields(id, || table);
        }
        self.show_file_of_fields(id, None, cx);
        if let Some(key) = key {
            self.select_target(id, key, cx);
        }
        self.activate_tab(TabId::Fields(id), window, cx);
    }

    /// Shows the fields of one file in the Fields tab that is open, or those of all.
    pub(crate) fn show_file_of_fields(
        &mut self,
        id: EntityId,
        file: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let table = self.tabs.fields_mut(id).unwrap();
        if table.file.as_deref() != file {
            table.file = file.map(str::to_owned);
            table.select(Cell::default(), &[]);
            cx.notify();
        }
    }

    pub(crate) fn commit_fields_draft(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = self.tabs.fields(id).and_then(|table| table.draft.as_ref()) else {
            return false;
        };
        if draft.column == Column::Field {
            return self.commit_field_name(id, window, cx);
        }
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let Ok(mut value) = draft.value(&fields, cx) else {
            return false;
        };
        if let Some(from) = value.as_ref().and_then(FieldValue::source) {
            let (from, kind) = (from.to_owned(), draft.kind.clone());
            let values = self.tabs.get(id).unwrap().read(cx).field_values(cx);
            let is_new = kind == FieldType::Text && values.value(&draft.key).is_none();
            let kind = (!is_new).then_some(&kind);
            match self.value_of_source(id, &from, kind, window, cx) {
                Ok(filled) => value = Some(filled),
                Err(reason) => {
                    self.status = Some(reason.into());
                    cx.notify();
                    return false;
                }
            }
        }
        let key = self.end_field_draft(id, window, cx);
        value.is_some_and(|value| self.set_field_value(id, &key, value, cx))
    }

    /// Stops writing, and gives the field that it was about.
    fn end_field_draft(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let table = self.tabs.fields_mut(id).unwrap();
        let draft = table.draft.take().expect("something is written");
        if draft.input.focus_handle(cx).is_focused(window) {
            table.focus.focus(window, cx);
        }
        cx.notify();
        draft.key
    }

    pub(crate) fn cancel_fields_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.current_fields()
            && let Some(table) = self.tabs.fields_mut(id)
            && table.draft.take().is_some()
        {
            table.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn begin_field_edit(
        &mut self,
        replacement: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.current_fields() else {
            return;
        };
        let table = self.tabs.fields(id).unwrap();
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let cell = table.active_cell(&rows);
        let Some(row) = rows.get(cell.row).filter(|_| table.draft.is_none()) else {
            return;
        };
        let is_name = !row.target.is_field() || cell.column == Column::Field;
        if is_name {
            // Only a new name starts with the letter that is typed.
            if replacement.is_none() || row.target.is_adding() {
                self.begin_field_name(id, replacement, window, cx);
            }
            return;
        }
        if cell.column != Column::Value {
            return;
        }
        let key = row.target.key.clone();
        let value = field_value(
            &self.tabs.get(id).unwrap().read(cx).field_values(cx),
            &row.target,
        );
        let kind = value.kind().clone();
        if kind == FieldType::YesNo {
            if replacement.is_none() {
                self.set_field_value(
                    id,
                    &key,
                    FieldValue::yes_no(Some(value.canonical() != Some("true"))),
                    cx,
                );
            }
            return;
        }

        let now = match value.source().or(value.formula()) {
            Some(from) => format!("={from}"),
            None => value.display().unwrap_or_default().to_owned(),
        };
        let draft = self.new_field_draft(id, replacement.unwrap_or(&now), window, cx);
        let initial = replacement.is_none().then(|| draft.input.read(cx).value());
        let formula = value.formula().is_some();
        let date = (kind == FieldType::Date && !formula).then(|| {
            let calendar = cx.new(|cx| {
                let mut state = CalendarState::new(window, cx);
                if let Some(date) = value.canonical().and_then(|text| text.parse().ok()) {
                    state.set_date(Date::Single(Some(date)), window, cx);
                }
                state
            });
            let subscription = cx.subscribe_in(
                &calendar,
                window,
                move |workspace, calendar, event, window, cx| {
                    let Some(draft) = workspace
                        .tabs
                        .fields(id)
                        .and_then(|table| table.draft.as_ref())
                    else {
                        return;
                    };
                    if draft.date.as_ref().is_none_or(|(date, _)| date != calendar) {
                        return;
                    }
                    let CalendarEvent::Selected(value) = event;
                    let date = value
                        .start()
                        .map(|date| date.to_string())
                        .unwrap_or_default();
                    let Ok(date) = FieldValue::from_input(FieldType::Date, &date) else {
                        return;
                    };
                    let display = date.display().unwrap_or_default().to_owned();
                    draft
                        .input
                        .update(cx, |input, cx| input.set_value(display, window, cx));
                    workspace.commit_fields_draft(id, window, cx);
                    if let Some(table) = workspace.tabs.fields(id)
                        && table.draft.is_none()
                    {
                        table.focus.focus(window, cx);
                    }
                },
            );
            (calendar, subscription)
        });
        let table = self.tabs.fields_mut(id).unwrap();
        table.select(cell, &rows);
        table.draft = Some(Draft {
            key,
            kind,
            initial,
            formula,
            inputs: value.inputs().to_vec(),
            date,
            ..draft
        });
        cx.notify();
    }

    /// An input with a text, that has the focus, for a value until somebody says otherwise.
    fn new_field_draft(
        &self,
        id: EntityId,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Draft {
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx).soft_wrap(false);
            input.set_value(text.to_owned(), window, cx);
            let end = input.text().offset_to_position(input.text().len());
            input.set_cursor_position(end, window, cx);
            input
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |workspace, input, event, window, cx| {
                let Some(draft) = workspace
                    .tabs
                    .fields(id)
                    .and_then(|table| table.draft.as_ref())
                else {
                    return;
                };
                if draft.input != *input {
                    return;
                }
                match event {
                    InputEvent::Blur if draft.date.is_none() => {
                        workspace.commit_fields_draft(id, window, cx);
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            },
        );
        input.focus_handle(cx).focus(window, cx);
        Draft {
            input,
            column: Column::Value,
            adding: false,
            key: String::new(),
            group: false,
            kind: FieldType::Text,
            initial: None,
            formula: false,
            inputs: Vec::new(),
            date: None,
            _subscription: subscription,
        }
    }

    fn move_field_cell(&mut self, movement: Movement, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current_fields() else {
            return;
        };
        if matches!(movement, Movement::Down | Movement::Next) && self.go_on_adding(id, window, cx)
        {
            return;
        }
        self.commit_fields_draft(id, window, cx);
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let table = self.tabs.fields_mut(id).unwrap();
        if table.draft.is_none() && !rows.is_empty() {
            table.select(table.active_cell(&rows).moved(movement, rows.len()), &rows);
            table.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn toggle_field_group(&mut self, id: EntityId, key: String, cx: &mut Context<Self>) {
        let collapsed = &mut self.tabs.fields_mut(id).unwrap().collapsed;
        if !collapsed.remove(&key) {
            collapsed.insert(key);
        }
        cx.notify();
    }

    fn field_enter(&mut self, enter: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current_fields() else {
            return;
        };
        let table = self.tabs.fields(id).unwrap();
        if enter.secondary {
            self.show_field_uses(window, cx);
        } else if table.draft.is_some() {
            self.move_field_cell(Movement::Down, window, cx);
        } else if let Some(target) = self.selected_field(cx).filter(|target| target.group) {
            self.toggle_field_group(id, target.key, cx);
        } else {
            self.begin_field_edit(None, window, cx);
        }
    }

    fn field_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if key.modifiers == Modifiers::none() {
            let movement = match key.key.as_str() {
                "up" => Some(Movement::Up),
                "down" => Some(Movement::Down),
                "left" => Some(Movement::Left),
                "right" => Some(Movement::Right),
                _ => None,
            };
            if let Some(movement) = movement {
                self.move_field_cell(movement, window, cx);
                return true;
            }
            match (key.key.as_str(), self.current_fields()) {
                ("f2", _) => {
                    self.begin_field_edit(None, window, cx);
                    return true;
                }
                ("backspace" | "delete", Some(id)) => {
                    self.clear_fields(id, cx);
                    return true;
                }
                _ => {}
            }
        }
        if key.modifiers == Modifiers::shift() && matches!(key.key.as_str(), "up" | "down") {
            self.extend_fields(key.key == "down", cx);
            return true;
        }
        if let Some(value) = &key.key_char
            && value.chars().any(|character| !character.is_control())
        {
            self.begin_field_edit(Some(value), window, cx);
            return true;
        }
        false
    }

    /// One more row in the selection, or one less.
    fn extend_fields(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(id) = self.current_fields() else {
            return;
        };
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let table = self.tabs.fields_mut(id).unwrap();
        let cell = table.active_cell(&rows);
        let movement = if down { Movement::Down } else { Movement::Up };
        table.extend(cell.moved(movement, rows.len()), &rows);
        cx.notify();
    }

    fn selected_field(&self, cx: &App) -> Option<Target> {
        let id = self.current_fields()?;
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let table = self.tabs.fields(id)?;
        rows.get(table.active_cell(&rows).row)
            .map(|row| row.target.clone())
            .filter(|target| !target.is_adding())
    }

    pub(super) fn fields_has_selection(&self, cx: &App) -> bool {
        self.selected_field(cx).is_some()
    }

    fn select_field_cell(
        &mut self,
        id: EntityId,
        cell: Cell,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.commit_fields_draft(id, window, cx);
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let table = self.tabs.fields_mut(id).unwrap();
        if table.draft.is_some() {
            return false;
        }
        match extend {
            true => table.extend(cell, &rows),
            false => table.select(cell, &rows),
        }
        table.focus.focus(window, cx);
        cx.notify();
        true
    }

    /// Selects the row under a right click, unless the selection has it.
    fn choose_for_menu(
        &mut self,
        id: EntityId,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let table = self.tabs.fields(id).unwrap();
        if table.anchor.is_some() && table.chosen_rows(&rows).contains(&row) {
            table.focus.focus(window, cx);
            return;
        }
        let column = Column::Value;
        self.select_field_cell(id, Cell { row, column }, false, window, cx);
    }

    fn render_field_draft(
        draft: &Draft,
        error: Option<SharedString>,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .w_full()
            .flex()
            .flex_col()
            .min_w(Pixels::ZERO)
            .py(metrics::S4)
            .child(
                div()
                    .flex()
                    .items_center()
                    .border(metrics::SEPARATOR)
                    .border_color(if error.is_some() {
                        p.markup
                    } else {
                        p.accent_ink
                    })
                    .rounded(metrics::RADIUS)
                    .child(
                        div().flex_1().min_w(Pixels::ZERO).child(
                            Textarea::new(&draft.input)
                                .small()
                                .h(metrics::control(cx))
                                .text_size(metrics::text(cx))
                                .line_height(metrics::text(cx) + metrics::S4)
                                .appearance(false)
                                .bordered(false)
                                .aria_label(folio_editor::field_label(&draft.key)),
                        ),
                    )
                    .when_some(draft.date.as_ref(), |line, (date, _)| {
                        let date = date.clone();
                        line.child(
                            Popover::new("fields-date-calendar")
                                .anchor(Anchor::TopRight)
                                .trigger(
                                    button("fields-choose-date", p, cx)
                                        .w(metrics::control(cx))
                                        .px(Pixels::ZERO)
                                        .accessibility_label(tr("fields-choose-date"))
                                        .child(icon(regular::CALENDAR, metrics::ICON, p.ink)),
                                )
                                .content(move |_, _, _| Calendar::new(&date)),
                        )
                    }),
            )
            .when_some(error, |cell, error| {
                cell.child(
                    div()
                        .px(metrics::S8)
                        .truncate()
                        .text_size(metrics::text_caption(cx))
                        .text_color(p.markup)
                        .child(error),
                )
            })
            .into_any_element()
    }

    fn render_field_value(
        id: EntityId,
        row: usize,
        target: &Target,
        value: &FieldValue,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        if let Some(from) = value.source() {
            let mut args = FluentArgs::new();
            args.set("source", from);
            return div()
                .flex()
                .flex_col()
                .w_full()
                .min_w(Pixels::ZERO)
                .child(div().truncate().child(display(value)))
                .child(
                    div()
                        .truncate()
                        .text_color(p.muted)
                        .text_size(metrics::text_caption(cx))
                        .child(tr_args("fields-from-sheet", &args)),
                )
                .into_any_element();
        }
        if value.kind() == &FieldType::YesNo {
            let key = target.key.clone();
            let clear_key = key.clone();
            let workspace = cx.entity().downgrade();
            return div()
                .flex()
                .items_center()
                .gap(metrics::S8)
                .child(
                    Switch::new(("field-switch", row))
                        .small()
                        .checked(value.canonical() == Some("true"))
                        .label(display(value))
                        .accessibility_label(folio_editor::field_label(&key))
                        .on_change(move |checked, _, cx| {
                            workspace
                                .update(cx, |workspace, cx| {
                                    workspace.set_field_value(
                                        id,
                                        &key,
                                        FieldValue::yes_no(Some(*checked)),
                                        cx,
                                    );
                                })
                                .ok();
                        }),
                )
                .when(value.canonical().is_some(), |cell| {
                    cell.child(
                        button(("clear-field", row), p, cx)
                            .size(metrics::control_small(cx))
                            .p(Pixels::ZERO)
                            .accessibility_label(tr("fields-clear"))
                            .tooltip(tr("fields-clear"))
                            .child(icon(regular::DISMISS, metrics::SMALL_ICON, p.muted))
                            .on_click(cx.listener(move |workspace, _, _, cx| {
                                workspace.set_field_value(
                                    id,
                                    &clear_key,
                                    FieldValue::yes_no(None),
                                    cx,
                                );
                            })),
                    )
                })
                .into_any_element();
        }
        if let FieldType::Choice(choices) = value.kind() {
            return Self::render_choice(id, row, &target.key, value, choices, p, cx);
        }
        div()
            .min_w(Pixels::ZERO)
            .w_full()
            .truncate()
            .when(value.display().is_none(), |label| label.text_color(p.muted))
            .child(display(value))
            .into_any_element()
    }

    /// A field with its choices in a list.
    fn render_choice(
        id: EntityId,
        row: usize,
        name: &str,
        value: &FieldValue,
        choices: &[String],
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let workspace = cx.entity().downgrade();
        let now = value.canonical().map(str::to_owned);
        let (name, kind) = (name.to_owned(), value.kind().clone());
        let choices = choices.to_vec();
        button(("field-choice", row), p, cx)
            .w_full()
            .px(Pixels::ZERO)
            .accessibility_label(folio_editor::field_label(&name))
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(metrics::ICON_GAP)
                    .text_size(metrics::text(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(Pixels::ZERO)
                            .truncate()
                            .when(now.is_none(), |label| label.text_color(p.muted))
                            .child(display(value)),
                    )
                    .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted)),
            )
            .menu_trigger()
            .dropdown_menu(move |menu, window, _| {
                let menu = shell::widgets::tall_menu(menu, window);
                let set = |choice: Option<&String>| {
                    let new = match choice {
                        Some(choice) => FieldValue::from_input(kind.clone(), choice),
                        None => Ok(FieldValue::unfilled(kind.clone())),
                    };
                    let new = new.expect("it is one of its choices");
                    let (workspace, name) = (workspace.clone(), name.clone());
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let change = |workspace: &mut Self, cx: &mut Context<Self>| {
                            workspace.set_field_value(id, &name, new.clone(), cx);
                        };
                        workspace.update(cx, change).ok();
                    }
                };
                let menu = choices.iter().fold(menu, |menu, choice| {
                    let item = PopupMenuItem::new(choice.clone());
                    let item = item.checked(now.as_ref() == Some(choice));
                    menu.item(item.on_click(set(Some(choice))))
                });
                menu.when(now.is_some(), |menu| {
                    menu.separator()
                        .item(PopupMenuItem::new(tr("fields-clear")).on_click(set(None)))
                })
            })
            .into_any_element()
    }

    fn render_calculated_value(
        expression: &str,
        result: &FormulaResult,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (label, error) = match result {
            FormulaResult::Filled(text) => (text.clone(), false),
            FormulaResult::Unfilled => (FormulaResult::unfilled_label(), false),
            FormulaResult::Error(error) => (error.to_string(), true),
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(Pixels::ZERO)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .child(
                        div()
                            .truncate()
                            .when(error, |label| label.text_color(p.markup))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(metrics::S4)
                            .rounded(metrics::RADIUS)
                            .bg(p.selection)
                            .text_color(p.accent_ink)
                            .text_size(metrics::text_caption(cx))
                            .child(tr("fields-formula-badge")),
                    ),
            )
            .child(
                div()
                    .truncate()
                    .text_color(p.muted)
                    .text_size(metrics::text_caption(cx))
                    .child(expression.to_owned()),
            )
            .into_any_element()
    }

    pub(crate) fn render_fields(&self, id: EntityId, p: Palette, cx: &Context<Self>) -> AnyElement {
        let table = self.tabs.fields(id).unwrap();
        let list = self.field_model(id, cx);
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let rows = self.visible_fields(id, &list, cx);
        let active = table.active_cell(&rows);
        let chosen = table.chosen_rows(&rows);
        let is_chosen = |row| chosen.len() > 1 && chosen.contains(&row);
        let choose = |row| {
            cx.listener(move |workspace, _: &MouseDownEvent, window, cx| {
                workspace.choose_for_menu(id, row, window, cx);
            })
        };
        let mut evaluation = Evaluation::new(&fields);
        let header = div()
            .flex()
            .h(metrics::row(cx))
            .flex_shrink_0()
            .bg(p.panel)
            .border_b(metrics::SEPARATOR)
            .border_color(p.border)
            .text_size(metrics::text(cx))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.muted)
            .children(Column::ALL.map(|column| {
                column.width(
                    div()
                        .flex()
                        .items_center()
                        .px(metrics::S12)
                        .child(tr(column.key())),
                )
            }));
        let depths = |depth| metrics::INDENT * depth;
        let body = div()
            .id("field-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(Pixels::ZERO)
            .when(rows.is_empty(), |body| {
                body.child(
                    div()
                        .px(metrics::S12)
                        .py(metrics::S8)
                        .text_color(p.muted)
                        .child(tr("no-fields")),
                )
            })
            .children(rows.iter().enumerate().map(|(index, row)| {
                let key = &row.target.key;
                let naming = table.draft.as_ref().filter(|draft| {
                    draft.column == Column::Field && draft.key == *key && !row.target.is_field()
                });
                if let Some(draft) = naming {
                    let error = draft.problem(&list, &fields, cx);
                    let name = Column::Field.width(div().flex().items_center());
                    return div()
                        .flex()
                        .min_h(metrics::row_double(cx))
                        .flex_shrink_0()
                        .border_b(metrics::SEPARATOR)
                        .border_color(p.border)
                        .child(
                            name.pl(metrics::S4 + depths(row.depth))
                                .pr(metrics::S4)
                                .border_r(metrics::SEPARATOR)
                                .border_color(p.border)
                                .child(Self::render_field_draft(draft, error, p, cx)),
                        )
                        .into_any_element();
                }
                if row.target.is_adding() {
                    return div()
                        .id(("fields-add", index))
                        .test_support()
                        .flex()
                        .items_center()
                        .h(metrics::row(cx))
                        .flex_shrink_0()
                        .pl(metrics::S12 + depths(row.depth))
                        .gap(metrics::ICON_GAP)
                        .text_size(metrics::text(cx))
                        .text_color(p.muted)
                        .border_b(metrics::SEPARATOR)
                        .border_color(p.border)
                        .cursor_pointer()
                        .when(active.row == index, |row| row.bg(p.selection))
                        .hover(|row| row.bg(p.hover))
                        .child(icon(regular::ADD, metrics::SMALL_ICON, p.muted))
                        .child(tr("fields-add"))
                        .on_mouse_down(MouseButton::Right, choose(index))
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            let cell = Cell {
                                row: index,
                                column: Column::Field,
                            };
                            if workspace.select_field_cell(id, cell, false, window, cx) {
                                workspace.begin_field_edit(None, window, cx);
                            }
                        }))
                        .into_any_element();
                }
                if row.target.group {
                    let group = key.clone();
                    return div()
                        .id(("fields-group", index))
                        .test_support()
                        .flex()
                        .items_center()
                        .h(metrics::row(cx))
                        .flex_shrink_0()
                        .pl(metrics::S12 + depths(row.depth))
                        .pr(metrics::S12)
                        .gap(metrics::ICON_GAP)
                        .bg(if active.row == index {
                            p.selection
                        } else {
                            p.panel
                        })
                        .border_b(metrics::SEPARATOR)
                        .border_color(p.border)
                        .cursor_pointer()
                        .hover(|row| row.bg(p.hover))
                        .child(icon(
                            if row.closed {
                                regular::CHEVRON_RIGHT
                            } else {
                                regular::CHEVRON_DOWN
                            },
                            metrics::SMALL_ICON,
                            p.muted,
                        ))
                        .child(if row.target.is_file() {
                            shell::explorer::tree_icon(COLOR_FIELDS, p.ink)
                        } else {
                            shell::explorer::tree_icon(regular::FOLDER, p.muted)
                        })
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(folio_editor::field_label(key)),
                        )
                        .on_mouse_down(MouseButton::Right, choose(index))
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            if workspace.select_field_cell(
                                id,
                                Cell {
                                    row: index,
                                    column: Column::Field,
                                },
                                false,
                                window,
                                cx,
                            ) {
                                workspace.toggle_field_group(id, group.clone(), cx);
                            }
                        }))
                        .into_any_element();
                }
                let value = field_value(&fields, &row.target);
                let result = match value.inputs().is_empty() {
                    true => value.formula().map(|_| evaluation.field(key)),
                    // It has no value before somebody gives it something.
                    false => Some(match evaluation.check(key) {
                        Ok(()) => FormulaResult::Filled(value.written_inputs()),
                        Err(error) => FormulaResult::Error(error),
                    }),
                };
                let unfilled = result.as_ref().map_or_else(
                    || value.display().is_none(),
                    |result| *result == FormulaResult::Unfilled,
                );
                let use_count = list.use_count(&row.target);
                let editing = table.draft.as_ref().filter(|draft| draft.key == *key);
                div()
                    .flex()
                    // What is wrong with what is typed stands under it.
                    .min_h(metrics::row_double(cx))
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Right, choose(index))
                    .children(Column::ALL.map(|column| {
                        let selected = active == (Cell { row: index, column });
                        let edit = editing.filter(|draft| draft.column == column);
                        let content = match column {
                            Column::Field if let Some(draft) = edit => {
                                let error = draft.problem(&list, &fields, cx);
                                Self::render_field_draft(draft, error, p, cx)
                            }
                            Column::Field => {
                                let key = key.clone();
                                let change_key = key.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .w_full()
                                    .min_w(Pixels::ZERO)
                                    .gap(metrics::S8)
                                    .pl(depths(row.depth))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w(Pixels::ZERO)
                                            .child(
                                                div()
                                                    .truncate()
                                                    .child(folio_editor::field_label(&key)),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(metrics::text_caption(cx))
                                                    .text_color(p.muted)
                                                    .child(key),
                                            ),
                                    )
                                    .child(Self::render_type(
                                        id,
                                        index,
                                        &change_key,
                                        &value,
                                        &fields,
                                        p,
                                        cx,
                                    ))
                                    .into_any_element()
                            }
                            Column::Value => {
                                if let Some(draft) = edit {
                                    Self::render_field_draft(draft, draft.error(&fields, cx), p, cx)
                                } else if let Some((expression, result)) =
                                    value.formula().zip(result.as_ref())
                                {
                                    Self::render_calculated_value(expression, result, p, cx)
                                } else {
                                    Self::render_field_value(id, index, &row.target, &value, p, cx)
                                }
                            }
                            Column::Uses => div()
                                .text_color(if use_count > 0 { p.accent_ink } else { p.muted })
                                .child(use_count.to_string())
                                .into_any_element(),
                        };
                        column
                            .width(div().flex().items_center().overflow_hidden())
                            .id((column.key(), index))
                            .test_support()
                            .px(metrics::S12)
                            .text_size(metrics::text(cx))
                            .border_b(metrics::SEPARATOR)
                            .when(column != Column::Uses, |cell| {
                                cell.border_r(metrics::SEPARATOR)
                            })
                            .border_color(p.border)
                            .when(column == Column::Uses && use_count > 0, |cell| {
                                cell.cursor_pointer().hover(|cell| cell.bg(p.hover))
                            })
                            .when(column == Column::Value && unfilled, |cell| {
                                cell.bg(folio_editor::unfilled_field_background(p.dark))
                            })
                            .when(selected && edit.is_none(), |cell| {
                                cell.border(metrics::SEPARATOR).border_color(p.accent_ink)
                            })
                            .when(
                                is_chosen(index)
                                    || editing.is_some()
                                        && edit.is_none()
                                        && column == Column::Field,
                                |cell| cell.bg(p.selection),
                            )
                            .when(edit.is_some(), |cell| cell.px(metrics::S4).bg(p.paper))
                            .child(content)
                            .when(edit.is_none(), |cell| {
                                cell.on_click(cx.listener(
                                    move |workspace, event: &ClickEvent, window, cx| {
                                        if !workspace.select_field_cell(
                                            id,
                                            Cell { row: index, column },
                                            event.modifiers().shift,
                                            window,
                                            cx,
                                        ) || event.modifiers().shift
                                        {
                                            return;
                                        }
                                        if column == Column::Uses && use_count > 0 {
                                            workspace.show_field_uses(window, cx);
                                        } else if column != Column::Uses && event.click_count() == 2
                                        {
                                            workspace.begin_field_edit(None, window, cx);
                                        }
                                    },
                                ))
                            })
                    }))
                    .into_any_element()
            }));
        let workspace = cx.weak_entity();
        self.with_field_actions(div().id("fields-table"), id, cx)
            .test_support()
            .track_focus(&table.focus)
            .relative()
            .key_context("FolioFields")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .px(metrics::S24)
            .py(metrics::S16)
            .bg(p.surround)
            .text_color(p.ink)
            .capture_action(cx.listener(|workspace, enter: &Enter, window, cx| {
                workspace.field_enter(enter, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|workspace, _: &IndentInline, window, cx| {
                workspace.move_field_cell(Movement::Next, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|workspace, _: &OutdentInline, window, cx| {
                workspace.move_field_cell(Movement::Previous, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|workspace, _: &Escape, window, cx| {
                workspace.cancel_fields_draft(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(move |workspace, _: &InputUndo, window, cx| {
                if workspace
                    .tabs
                    .fields(id)
                    .is_some_and(|table| table.draft.is_none())
                {
                    workspace.field_history(id, false, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(move |workspace, _: &InputRedo, window, cx| {
                if workspace
                    .tabs
                    .fields(id)
                    .is_some_and(|table| table.draft.is_none())
                {
                    workspace.field_history(id, true, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(
                cx.listener(move |workspace, event: &KeyDownEvent, window, cx| {
                    if workspace
                        .tabs
                        .fields(id)
                        .is_some_and(|table| table.focus.is_focused(window))
                        && workspace.field_key(&event.keystroke, window, cx)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            )
            .child(
                div()
                    .id("fields-card")
                    .context_menu(move |menu, window, cx| {
                        let Some(there) = workspace.upgrade() else {
                            return menu;
                        };
                        let menu = shell::widgets::tall_menu(menu, window);
                        Self::fields_menu(id, menu, &there, p, window, cx)
                    })
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(metrics::FIELDS_MAX_WIDTH)
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .bg(p.paper)
                    .rounded(metrics::RADIUS_CARD)
                    .shadow_sm()
                    .overflow_hidden()
                    .child(header)
                    .child(PanelList::new("fields-scroll", body).tracked(&table.scroll)),
            )
            .into_any_element()
    }

    #[cfg(test)]
    pub(crate) fn selected_field_cell(&self, cx: &App) -> Option<(usize, &'static str, bool)> {
        let id = self.current_fields()?;
        let table = self.tabs.fields(id)?;
        let rows = self.visible_fields(id, &self.field_model(id, cx), cx);
        let cell = table.active_cell(&rows);
        Some((cell.row, cell.column.key(), table.draft.is_some()))
    }
}

#[cfg(test)]
mod tests;

#[cfg(debug_assertions)]
impl Workspace {
    pub(crate) fn stage_field_types_capture(
        &mut self,
        scene: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.active().is_none() {
            self.stage_template_capture("Share Purchase Agreement.folio", window, cx);
        }
        let root = self.tabs.active().unwrap().read(cx).folio_path().unwrap();
        self.expand_package(&root, cx);
        self.show_contents(window, cx);
        self.show_fields(None, window, cx);
        let id = self.current_fields().expect("Fields capture");
        let target = Target::field(if scene == "field-types-editing" {
            "agreement.date"
        } else {
            "buyer.name"
        });
        self.select_target(id, target, cx);
        match scene {
            "field-types-editing" => {
                self.toggle_field_group(id, "company".into(), cx);
                self.toggle_field_group(id, "buyer".into(), cx);
                self.begin_field_edit(Some("15/04/2027"), window, cx);
            }
            "field-types-rename" => self.stage_field_rename_capture("purchaser.name", window, cx),
            "field-types-uses" => self.show_field_uses(window, cx),
            _ => unreachable!(),
        }
    }
}
