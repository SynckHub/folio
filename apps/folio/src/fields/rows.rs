//! The list of fields as a table that somebody works in: its last line, where one adds a field by
//! typing, the names that are changed in place, what is copied and pasted, and the menu of a row.
use folio_editor::command::{Copy, Cut, Paste};
use folio_format::{Currency, field_name};
use gpui_kit::component::menu::PopupMenu;
use unicode_normalization::UnicodeNormalization as _;

use super::*;
use crate::{commands::Command, palette::CommandFamily};
use shell::widgets::CommandIcon;

/// The name in a file of what somebody calls "Price per share".
fn segment(text: &str) -> String {
    let letters = text.nfd().filter(char::is_ascii);
    let mut name = String::new();
    for letter in letters {
        match letter.is_ascii_alphanumeric() {
            true => name.push(letter.to_ascii_lowercase()),
            false if !name.is_empty() && !name.ends_with('_') => name.push('_'),
            false => {}
        }
    }
    name.trim_end_matches('_').to_owned()
}

/// The whole name of a field: as it is written, if that starts with a file of the folio, or else
/// in the file or the group that is given.
pub(super) fn full_name(within: &str, text: &str, fields: &Fields) -> String {
    let name = text.split('.').map(segment).collect::<Vec<_>>().join(".");
    let is_whole = name
        .split_once('.')
        .is_some_and(|(file, _)| fields.files().any(|there| there == file));
    match is_whole || within.is_empty() {
        true => name,
        false => format!("{within}.{name}"),
    }
}

/// What a name is within, as `price` for `price.total`.
fn within(key: &str) -> &str {
    key.rsplit_once('.').map_or("", |(within, _)| within)
}

/// What is wrong with the name that a draft gives.
fn name_error(
    draft: &Draft,
    list: &model::List,
    fields: &Fields,
    cx: &App,
) -> Option<SharedString> {
    let text = draft.input.read(cx).value();
    if text.trim().is_empty() || draft.initial.as_ref() == Some(&text) {
        return None;
    }
    let name = full_name(within(&draft.key), &text, fields);
    let target = Target {
        key: draft.key.clone(),
        group: draft.group,
    };
    let is_taken = match target.is_adding() {
        true => list.keys().any(|key| model::overlaps(key, &name)),
        false => name != target.key && !list.rename_valid(&target, &name),
    };
    if !field_name(&name) {
        Some(tr("fields-name-letter"))
    } else if !target.is_file() && !name.contains('.') {
        Some(tr("fields-needs-file"))
    } else {
        is_taken.then(|| tr("fields-name-conflict"))
    }
}

/// The currencies to choose from: those that the folio has, and the usual ones.
fn currencies(fields: &Fields) -> Vec<Currency> {
    let of_field = fields.iter().filter_map(|(_, field)| match field.kind() {
        FieldType::Money(currency) => Some(*currency),
        _ => None,
    });
    let usual = ["EUR", "GBP", "USD"].into_iter().filter_map(Currency::new);
    let mut found = Vec::new();
    for currency in of_field.chain(usual) {
        if !found.contains(&currency) {
            found.push(currency);
        }
    }
    found
}

impl Draft {
    /// What is wrong with what is written, for the line under it.
    pub(super) fn problem(
        &self,
        list: &model::List,
        fields: &Fields,
        cx: &App,
    ) -> Option<SharedString> {
        match self.column {
            Column::Field => name_error(self, list, fields, cx),
            _ => self.error(fields, cx),
        }
    }
}

impl Workspace {
    /// The line at the end of each file, where a field is added.
    pub(super) fn with_adding_rows(table: &FieldsTable, rows: Vec<Row>) -> Vec<Row> {
        let adding = |file: &str, depth| Row {
            target: Target::adding(file),
            depth,
            closed: false,
        };
        let mut with = Vec::with_capacity(rows.len() + 1);
        if let Some(file) = &table.file {
            with.extend(rows);
            with.push(adding(file, 0));
            return with;
        }
        let mut open: Option<String> = None;
        for row in rows {
            if row.depth == 0 {
                with.extend(open.take().map(|file| adding(&file, 1)));
                open = (row.target.group && !row.closed).then(|| row.target.key.clone());
            }
            with.push(row);
        }
        with.extend(open.map(|file| adding(&file, 1)));
        with
    }

    /// The fields that are selected, from the first to the last.
    pub(super) fn chosen_fields(&self, id: EntityId, rows: &[Row]) -> Vec<Target> {
        let table = self.tabs.fields(id).unwrap();
        let chosen = rows.get(table.chosen_rows(rows)).unwrap_or_default();
        let fields = chosen.iter().map(|row| &row.target);
        match chosen {
            [row] if row.target.group => vec![row.target.clone()],
            _ => fields.filter(|target| target.is_field()).cloned().collect(),
        }
    }

    fn rows_of_fields(&self, id: EntityId, cx: &App) -> Vec<Row> {
        self.visible_fields(id, &self.field_model(id, cx), cx)
    }

    /// Starts a new field on the line for it, in the file of what is selected.
    pub(crate) fn add_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current_fields() else {
            return;
        };
        self.commit_fields_draft(id, window, cx);
        let table = self.tabs.fields(id).unwrap();
        if table.draft.is_some() {
            return;
        }
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let selected = self.selected_field(cx).map(|target| target.key);
        let selected = selected.or_else(|| Some(table.selected.as_ref()?.key.clone()));
        let of_selected = selected.and_then(|key| Some(key.split('.').next()?.to_owned()));
        let file = table.file.clone().or(of_selected);
        let Some(file) = file.or_else(|| fields.files().next().map(str::to_owned)) else {
            // There is no file yet.
            self.new_field_dialog(true, window, cx);
            return;
        };
        let (search, table) = (table.search.clone(), self.tabs.fields_mut(id).unwrap());
        table.unfilled = false;
        table.collapsed.remove(&file);
        if !search.read(cx).value().is_empty() {
            search.update(cx, |search, cx| search.set_value("", window, cx));
        }
        self.start_adding(id, &file, window, cx);
    }

    fn start_adding(
        &mut self,
        id: EntityId,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows_of_fields(id, cx);
        let adding = Target::adding(file);
        let Some(row) = rows.iter().position(|row| row.target == adding) else {
            return;
        };
        let cell = Cell {
            row,
            column: Column::Field,
        };
        self.tabs.fields_mut(id).unwrap().select(cell, &rows);
        self.begin_field_name(id, None, window, cx);
    }

    /// Writes the name of the selected row in its place, or that of a new field.
    pub(super) fn begin_field_name(
        &mut self,
        id: EntityId,
        replacement: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows_of_fields(id, cx);
        let table = self.tabs.fields(id).unwrap();
        let row = table.active_cell(&rows).row;
        let Some(target) = rows.get(row).map(|row| row.target.clone()) else {
            return;
        };
        let label = match target.is_adding() {
            true => SharedString::default(),
            false => folio_editor::field_label(&target.key),
        };
        let text = replacement.map_or_else(|| label.to_string(), str::to_owned);
        let draft = self.new_field_draft(id, &text, window, cx);
        let cell = Cell {
            row,
            column: Column::Field,
        };
        let table = self.tabs.fields_mut(id).unwrap();
        table.select(cell, &rows);
        table.draft = Some(Draft {
            column: Column::Field,
            adding: target.is_adding(),
            group: target.group,
            key: target.key,
            initial: Some(label),
            ..draft
        });
        cx.notify();
    }

    /// Renames a field, or makes the one that a name was written for.
    pub(super) fn commit_field_name(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let list = self.field_model(id, cx);
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let table = self.tabs.fields(id).unwrap();
        let draft = table.draft.as_ref().expect("a name is written");
        if name_error(draft, &list, &fields, cx).is_some() {
            return false;
        }
        let text = draft.input.read(cx).value();
        let name = full_name(within(&draft.key), &text, &fields);
        let target = Target {
            key: draft.key.clone(),
            group: draft.group,
        };
        let is_same = text.trim().is_empty() || draft.initial.as_ref() == Some(&text);
        self.end_field_draft(id, window, cx);
        if is_same || name == target.key {
            return false;
        }
        if target.is_adding() {
            if !self.set_field_value(id, &name, FieldValue::default(), cx) {
                return false;
            }
            self.select_target(id, Target::field(&name), cx);
            return true;
        }
        let renamed = self.rename_field_target(id, &target, &name, window, cx);
        if let Err(reason) = renamed {
            self.status = Some(reason);
            cx.notify();
            return false;
        }
        let now = Target {
            key: name.clone(),
            group: target.group,
        };
        self.select_target(id, now, cx);
        let table = self.tabs.fields_mut(id).unwrap();
        table.cell.column = Column::Field;
        table.rename_undo.push((target, name));
        true
    }

    /// After the name of a new field comes its value, and then the next field.
    pub(super) fn go_on_adding(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let table = self.tabs.fields(id).unwrap();
        let Some(draft) = table.draft.as_ref().filter(|draft| draft.adding) else {
            return false;
        };
        let (key, column) = (draft.key.clone(), draft.column);
        let is_empty = draft.input.read(cx).value().trim().is_empty();
        self.commit_fields_draft(id, window, cx);
        if self.tabs.fields(id).unwrap().draft.is_some() {
            return true;
        }
        if column == Column::Value {
            let file = key.split('.').next().unwrap_or_default();
            self.start_adding(id, file, window, cx);
        } else if !is_empty {
            self.begin_field_edit(None, window, cx);
            if let Some(draft) = &mut self.tabs.fields_mut(id).unwrap().draft {
                draft.adding = true;
            }
        }
        true
    }

    /// The selected fields without their values.
    pub(super) fn clear_fields(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let rows = self.rows_of_fields(id, cx);
        let view = self.tabs.get(id).unwrap().read(cx);
        let mut fields = view.field_values(cx).into_owned();
        let mut changed = false;
        for target in self.chosen_fields(id, &rows) {
            // A calculation is not a value, and goes with its field.
            if let Some(field) = fields
                .get(&target.key)
                .filter(|field| field.formula().is_none())
            {
                let empty = FieldValue::unfilled(field.kind().clone());
                changed |= fields.set_field(&target.key, empty) == Ok(true);
            }
        }
        if changed {
            self.update_fields(id, fields, cx);
        }
    }

    fn copy_fields(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let rows = self.rows_of_fields(id, cx);
        let chosen = self.chosen_fields(id, &rows);
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let mut evaluation = Evaluation::new(&fields);
        let value = &mut |target: &Target| {
            let shown = evaluation.field(&target.key).display().map(str::to_owned);
            shown.unwrap_or_default()
        };
        let label = |target: &Target| folio_editor::field_label(&target.key);
        let text = match &chosen[..] {
            [] => return,
            [one] if self.tabs.fields(id).unwrap().cell.column == Column::Value => value(one),
            [one] => label(one).to_string(),
            many => {
                let line = |target| format!("{}\t{}", label(target), value(target));
                many.iter().map(line).collect::<Vec<_>>().join("\n")
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Values go in the fields from the selected one down. Names, or names with values as two
    /// columns of a sheet, add fields.
    pub(super) fn paste_fields(&mut self, id: EntityId, text: &str, cx: &mut Context<Self>) {
        let list = self.field_model(id, cx);
        let rows = self.visible_fields(id, &list, cx);
        let table = self.tabs.fields(id).unwrap();
        let cell = table.active_cell(&rows);
        let lines: Vec<_> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let Some(target) = rows.get(cell.row).map(|row| &row.target) else {
            return;
        };
        let view = self.tabs.get(id).unwrap().read(cx);
        let mut fields = view.field_values(cx).into_owned();
        let numbers = fields.numbers();
        let (mut refused, mut changed, mut last) = (0, false, None);
        let mut set = |fields: &mut Fields, name: &str, value| {
            let set = fields.set_field(name, value);
            changed |= set == Ok(true);
            set.is_ok()
        };
        if target.is_field() && !lines.iter().any(|line| line.contains('\t')) {
            let below = rows[cell.row..].iter().filter(|row| row.target.is_field());
            let mut below = below.map(|row| &row.target);
            for line in lines {
                let of = below.next();
                let value = of.map(|of| field_value(&fields, of).kind().clone());
                let value = value.and_then(|kind| FieldValue::from_typed(kind, line, numbers).ok());
                let is_set = of
                    .zip(value)
                    .is_some_and(|(of, value)| set(&mut fields, &of.key, value));
                refused += usize::from(!is_set);
            }
        } else {
            let file = target.key.split('.').next().unwrap_or_default().to_owned();
            for line in lines {
                let (name, value) = line.split_once('\t').unwrap_or((line, ""));
                let value = value.split('\t').next().unwrap_or_default().trim();
                let name = full_name(&file, name, &fields);
                let there = list.keys().any(|key| key == name) || fields.get(&name).is_some();
                let is_free = |key: &str| key == name || !model::overlaps(key, &name);
                let is_free =
                    list.keys().all(is_free) && fields.iter().all(|(key, _)| is_free(key));
                let value = match there {
                    true => {
                        let kind = field_value(&fields, &Target::field(&name)).kind().clone();
                        FieldValue::from_typed(kind, value, numbers).ok()
                    }
                    false => Some(FieldValue::guessed(value, numbers)),
                };
                let is_name = field_name(&name) && name.contains('.') && is_free;
                let value = value.filter(|_| is_name);
                match value.is_some_and(|value| set(&mut fields, &name, value)) {
                    true => last = Some(name),
                    false => refused += 1,
                }
            }
        }
        if changed {
            self.update_fields(id, fields, cx);
        }
        if let Some(name) = last {
            self.select_target(id, Target::field(&name), cx);
        }
        if refused > 0 {
            let mut args = FluentArgs::new();
            args.set("count", refused);
            self.status = Some(tr_args("fields-paste-refused", &args));
        }
        cx.notify();
    }

    fn duplicate_field(
        &mut self,
        id: EntityId,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = self.field_model(id, cx);
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let value = field_value(&fields, &Target::field(key));
        let mut names = (2..).map(|number| format!("{key}_{number}"));
        let name = names.find(|name| !list.keys().any(|key| model::overlaps(key, name)));
        let name = name.expect("a free number");
        if self.set_field_value(id, &name, value, cx) {
            self.select_target(id, Target::field(&name), cx);
            self.begin_field_name(id, None, window, cx);
        }
    }

    /// Gives a field another type. One whose value cannot follow asks first.
    fn set_field_type(
        &mut self,
        id: EntityId,
        key: &str,
        kind: FieldType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_fields_draft(id, window, cx);
        let fields = self.tabs.get(id).unwrap().read(cx).field_values(cx);
        let field = field_value(&fields, &Target::field(key));
        let converted = field.convert(kind.clone(), fields.numbers()).ok();
        let converted = converted.filter(|field| {
            field.formula().is_none()
                || !matches!(
                    Evaluation::new(&fields).draft(key, field),
                    FormulaResult::Error(_)
                )
        });
        match converted {
            Some(value) => {
                self.set_field_value(id, key, value, cx);
            }
            None => {
                self.open_field_type(id, key, Some(kind), window, cx);
                // It says why the value does not fit, and asks.
                self.confirm_field_dialog(window, cx);
            }
        }
    }

    /// The types to choose from, for the button of a row and for its menu.
    pub(super) fn type_menu(
        menu: PopupMenu,
        id: EntityId,
        key: &str,
        value: &FieldValue,
        currencies: &[Currency],
        workspace: &WeakEntity<Self>,
    ) -> PopupMenu {
        let is_formula = value.formula().is_some();
        let set = |kind: FieldType, ask: bool| {
            let (workspace, key) = (workspace.clone(), key.to_owned());
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let change = |workspace: &mut Self, cx: &mut Context<Self>| match ask {
                    true => workspace.open_field_type(id, &key, Some(kind.clone()), window, cx),
                    false => workspace.set_field_type(id, &key, kind.clone(), window, cx),
                };
                workspace.update(cx, change).ok();
            }
        };
        let money = currencies.iter().copied().map(FieldType::Money);
        let kinds = [FieldType::Text, FieldType::Number]
            .into_iter()
            .chain(money)
            .chain([
                FieldType::Percent,
                FieldType::Date,
                FieldType::Time,
                FieldType::YesNo,
            ])
            .filter(|kind| !is_formula || kind.is_calculable());
        let menu = kinds.fold(menu, |menu, kind| {
            let item = PopupMenuItem::new(type_label(&kind)).checked(*value.kind() == kind);
            menu.item(item.on_click(set(kind, false)))
        });
        let choice = match value.kind() {
            kind @ FieldType::Choice(_) => kind.clone(),
            _ => FieldType::Choice(Vec::new()),
        };
        let is_choice = matches!(value.kind(), FieldType::Choice(_));
        let menu = menu.when(!is_formula, |menu| {
            let item = PopupMenuItem::new(tr("fields-type-choice-ask")).checked(is_choice);
            menu.item(item.on_click(set(choice, true)))
        });
        menu.separator().item(
            PopupMenuItem::new(tr("fields-more-types")).on_click(set(value.kind().clone(), true)),
        )
    }

    /// What a right click on the list offers, for what is selected.
    pub(super) fn fields_menu(
        id: EntityId,
        menu: PopupMenu,
        entity: &Entity<Self>,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let workspace = &entity.downgrade();
        let run = |act: fn(&mut Self, EntityId, &mut Window, &mut Context<Self>)| {
            let workspace = workspace.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let act =
                    |workspace: &mut Self, cx: &mut Context<Self>| act(workspace, id, window, cx);
                workspace.update(cx, act).ok();
            }
        };
        let item = |command: Command| command.popup_item(command.label(), p);
        let own = |label: &'static str, glyph: &'static str| {
            let sign = CommandIcon::new(glyph, CommandFamily::Neutral, p);
            PopupMenuItem::new(tr(label)).icon(sign.menu())
        };
        let paste = own("paste", regular::CLIPBOARD_PASTE).action(Box::new(Paste));
        let new = item(Command::NewField);
        let calculated = own("fields-new-calculated", regular::CALCULATOR).on_click(run(
            |workspace, _, window, cx| workspace.new_field_dialog(false, window, cx),
        ));
        let there = entity.read(cx);
        let chosen = there.chosen_fields(id, &there.rows_of_fields(id, cx));
        let clear = || {
            own("fields-clear", regular::TEXT_CLEAR_FORMATTING)
                .on_click(run(|workspace, id, _, cx| workspace.clear_fields(id, cx)))
        };
        let copies = |menu: PopupMenu| {
            menu.item(own("cut", regular::CUT).action(Box::new(Cut)))
                .item(own("copy", regular::COPY).action(Box::new(Copy)))
        };
        let menu = match &chosen[..] {
            [] => return menu.item(new).item(calculated).separator().item(paste),
            [group] if group.group => {
                return menu
                    .item(new)
                    .item(calculated)
                    .separator()
                    .item(paste)
                    .item(item(Command::RenameField))
                    .separator()
                    .item(item(Command::DeleteField));
            }
            [field] => {
                let fields = there.tabs.get(id).unwrap().read(cx).field_values(cx);
                let value = field_value(&fields, field);
                let currencies = currencies(&fields);
                let reference = text_for(&field.key, Some(&value));
                let (key, of) = (field.key.clone(), workspace.clone());
                copies(menu)
                    .item(
                        own("fields-copy-reference", regular::LINK).on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(reference.clone()));
                        }),
                    )
                    .item(paste)
                    .separator()
                    .item(item(Command::RenameField))
                    .submenu_with_icon(
                        Some(CommandIcon::new(regular::TAG, CommandFamily::Neutral, p).menu()),
                        tr("fields-type"),
                        window,
                        cx,
                        move |menu, _, _| Self::type_menu(menu, id, &key, &value, &currencies, &of),
                    )
                    .item(clear())
                    .item(item(Command::ShowFieldUses))
                    .separator()
                    .item(new)
                    .item(calculated)
                    .item(own("fields-duplicate", regular::COPY).on_click(run(
                        |workspace, id, window, cx| {
                            if let Some(field) = workspace.selected_field(cx) {
                                workspace.duplicate_field(id, &field.key, window, cx);
                            }
                        },
                    )))
            }
            _ => copies(menu).item(paste).separator().item(clear()),
        };
        menu.separator().item(item(Command::DeleteField))
    }

    /// The button with the type of a field, which has the others in a menu.
    pub(super) fn render_type(
        id: EntityId,
        row: usize,
        key: &str,
        value: &FieldValue,
        fields: &Fields,
        p: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let (workspace, key) = (cx.weak_entity(), key.to_owned());
        let (value, currencies) = (value.clone(), currencies(fields));
        button(("field-type", row), p, cx)
            .h(metrics::control_small(cx))
            .tab_stop(false)
            .label_text(type_label(value.kind()), cx)
            .tooltip(tr("fields-change-type"))
            .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted))
            .menu_trigger()
            .dropdown_menu(move |menu, _, _| {
                Self::type_menu(menu, id, &key, &value, &currencies, &workspace)
            })
    }

    /// The keys of the list that a sheet has too.
    pub(super) fn with_field_actions(
        &self,
        table: Stateful<Div>,
        id: EntityId,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        table
            .on_action(cx.listener(move |workspace, _: &Copy, _, cx| workspace.copy_fields(id, cx)))
            .on_action(cx.listener(move |workspace, _: &Cut, _, cx| {
                workspace.copy_fields(id, cx);
                workspace.clear_fields(id, cx);
            }))
            .on_action(cx.listener(move |workspace, _: &Paste, _, cx| {
                let text = cx.read_from_clipboard().and_then(|item| item.text());
                if let Some(text) = text {
                    workspace.paste_fields(id, &text, cx);
                }
            }))
            .on_action(cx.listener(
                move |workspace, _: &folio_editor::command::SelectAll, _, cx| {
                    let rows = workspace.rows_of_fields(id, cx);
                    let last = rows.iter().rposition(|row| row.target.is_field());
                    let first = rows.iter().find(|row| row.target.is_field());
                    if let Some((first, last)) = first.zip(last) {
                        let table = workspace.tabs.fields_mut(id).unwrap();
                        let column = table.cell.column;
                        table.select(Cell { row: last, column }, &rows);
                        table.anchor = Some(first.target.clone());
                        cx.notify();
                    }
                },
            ))
    }
}
