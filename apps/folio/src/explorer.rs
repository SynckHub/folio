pub(crate) mod asset_copies;
pub(crate) mod document_rows;
mod image_tab;
mod package;
pub(crate) mod properties;
mod tab_contents;

pub(crate) use image_tab::ImageTab;
pub(crate) use properties::PropertiesTab;

use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
};

use fluent_bundle::FluentArgs;
use gpui_kit::{
    base::{ElementExt, TestTextExt},
    component::menu::{ContextMenuExt, DropdownMenu as _, PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};

use shell::{
    explorer_panel::{header_menu, recent_items},
    widgets::{MenuTrigger as _, path_hint, picture_item, row_button},
};

use folio_format::SETTINGS;
use folio_package::Place;

use document_rows::{DocumentDrag, Rename, document_drag_label, drag_label};
use package::{Contents, FieldsFile, Stamp, fields_files};

use crate::{
    chrome::{CommandIcon, PathAction, icon, reveal_on_disk, tooltip},
    commands::Command,
    documents::{FileEntry, FileTree, Location, is_package, path_name, path_stem},
    l10n::{tr, tr_args},
    metrics,
    palette::{CommandFamily, Palette},
    preferences::{Recent, Settings},
    scrollbar::PanelList,
    tabs::TabId,
    ui_assets::{
        COLOR_DOCUMENT, COLOR_DOCUMENT_TEXT, COLOR_FIELDS, COLOR_FILES, COLOR_FOLDER,
        COLOR_FOLDER_OPEN, COLOR_FOLIO, COLOR_IMAGE, COLOR_SLIDES, COLOR_TABLE, COLOR_TEMPLATE,
        regular,
    },
    workspace::{Panel, Workspace},
};

pub(crate) fn files<'a>(
    tree: Option<&FileTree>,
    open: impl IntoIterator<Item = &'a Location>,
) -> Vec<(FileEntry, usize)> {
    shell::explorer::rows(
        tree,
        open.into_iter()
            .map(|location| location.package_path().unwrap_or_else(|| location.path())),
    )
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum RowKey {
    Folder(PathBuf),
    File(PathBuf),
    /// A folio that was never saved.
    Untitled(PathBuf),
    /// A document or a sheet.
    Document(PathBuf, String),
    /// A file of fields.
    Fields(PathBuf, String),
    Assets(PathBuf),
    Asset(PathBuf, String),
    Properties(PathBuf),
    /// What is out of the way, after everything else.
    Support(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowAction {
    Open,
    Reveal,
    CopyPath,
    Properties,
    NewDocument,
    NewSheet,
    NewPresentation,
    NewFields,
    AllFields,
    AddDocumentFromFile,
    AddAssets,
    RenameDocument,
    DuplicateSheet,
    MoveToSupport,
    MoveOutOfSupport,
    RemoveDocument,
    CloseFolio,
    CloseFolder,
    CloseFile,
}

impl RowAction {
    /// What a folio gets: something new, or from a file.
    const NEW: [Self; 4] = [
        Self::NewDocument,
        Self::NewSheet,
        Self::NewPresentation,
        Self::NewFields,
    ];
    const FROM_FILE: [Self; 2] = [Self::AddDocumentFromFile, Self::AddAssets];

    /// The icon in the Explorer of what this adds.
    fn picture(self) -> Option<&'static str> {
        Some(match self {
            Self::NewDocument => COLOR_DOCUMENT_TEXT,
            Self::NewSheet => COLOR_TABLE,
            Self::NewPresentation => COLOR_SLIDES,
            Self::NewFields => COLOR_FIELDS,
            Self::AddDocumentFromFile => COLOR_FILES,
            Self::AddAssets => COLOR_FOLDER,
            _ => return None,
        })
    }

    fn label(self) -> SharedString {
        match self {
            Self::Open => tr("explorer-open-row"),
            Self::Reveal => PathAction::Reveal.label(),
            Self::CopyPath => PathAction::Copy.label(),
            Self::Properties => tr("properties"),
            Self::NewDocument => tr("explorer-add-document"),
            Self::NewSheet => tr("explorer-add-sheet"),
            Self::NewPresentation => tr("explorer-add-presentation"),
            Self::NewFields => tr("fields-new-group"),
            Self::AllFields => tr("explorer-all-fields"),
            Self::AddDocumentFromFile => tr("explorer-add-document-from-file"),
            Self::AddAssets => tr("explorer-add-assets"),
            Self::RenameDocument => tr("explorer-rename-document"),
            Self::DuplicateSheet => tr("explorer-duplicate-sheet"),
            Self::MoveToSupport => tr("explorer-move-to-support"),
            Self::MoveOutOfSupport => tr("explorer-move-out-of-support"),
            Self::RemoveDocument => tr("explorer-remove-document"),
            Self::CloseFolio => tr("explorer-close-folio"),
            Self::CloseFolder => tr("explorer-close-folder"),
            Self::CloseFile => tr("explorer-close-file"),
        }
    }

    fn icon(self, p: Palette) -> CommandIcon {
        if let Some(glyph) = self.picture() {
            return CommandIcon { glyph, ink: p.ink };
        }
        let (glyph, family) = match self {
            Self::Open => (regular::OPEN, CommandFamily::Neutral),
            Self::Reveal => return PathAction::Reveal.icon(p),
            Self::CopyPath => return PathAction::Copy.icon(p),
            Self::Properties => return Command::Properties.icon(p).unwrap(),
            Self::AllFields => return Command::ShowFields.icon(p).unwrap(),
            Self::DuplicateSheet => (regular::COPY, CommandFamily::Neutral),
            Self::RenameDocument => (regular::EDIT, CommandFamily::Neutral),
            Self::MoveToSupport => (regular::ARROW_DOWN, CommandFamily::Neutral),
            Self::MoveOutOfSupport => (regular::ARROW_UP, CommandFamily::Neutral),
            Self::RemoveDocument => (regular::DELETE, CommandFamily::Red),
            Self::CloseFolio | Self::CloseFolder | Self::CloseFile => {
                (regular::DISMISS, CommandFamily::Neutral)
            }
            _ => unreachable!("it has a picture"),
        };
        CommandIcon::new(glyph, family, p)
    }

    fn item(self, p: Palette) -> PopupMenuItem {
        match self.picture() {
            Some(glyph) => picture_item(glyph, self.label()),
            None => PopupMenuItem::new(self.label()).icon(self.icon(p).menu()),
        }
    }
}

impl RowKey {
    fn is_folio(&self) -> bool {
        match self {
            Self::Untitled(_) => true,
            Self::File(path) => is_package(path),
            _ => false,
        }
    }

    fn close_action(&self, depth: usize) -> Option<RowAction> {
        if depth != 0 {
            return None;
        }
        match self {
            Self::Folder(_) => Some(RowAction::CloseFolder),
            Self::Untitled(_) => Some(RowAction::CloseFolio),
            Self::File(path) if is_package(path) => Some(RowAction::CloseFolio),
            Self::File(_) => Some(RowAction::CloseFile),
            _ => None,
        }
    }

    /// The folio it is in and what its list calls it, where it can go to another place.
    fn place(&self) -> Option<(&Path, String)> {
        match self {
            Self::Document(root, file) => Some((root, file.clone())),
            Self::Fields(root, name) => Some((root, format!("fields/{name}.json"))),
            Self::Assets(root) => Some((root, Place::ASSETS.to_owned())),
            Self::Properties(root) => Some((root, SETTINGS.to_owned())),
            _ => None,
        }
    }

    fn actions(&self) -> impl Iterator<Item = RowAction> {
        let path = !matches!(self, Self::Untitled(_) | Self::Support(_));
        let properties = match self {
            Self::File(path) => is_package(path) || Location::from_path(path.clone()).is_some(),
            Self::Untitled(_) => true,
            _ => false,
        };
        let folio = self.is_folio();
        let document = matches!(self, Self::Document(_, _));
        let sheet = matches!(self, Self::Document(_, file) if is_sheet(file));
        let fields = matches!(self, Self::Fields(..));
        let named = document || fields;
        [
            Some(RowAction::Open),
            path.then_some(RowAction::Reveal),
            path.then_some(RowAction::CopyPath),
            properties.then_some(RowAction::Properties),
            (folio || fields).then_some(RowAction::AllFields),
            (folio || document).then_some(RowAction::NewDocument),
            (folio || document).then_some(RowAction::NewSheet),
            (folio || document).then_some(RowAction::NewPresentation),
            (folio || document || fields).then_some(RowAction::NewFields),
            folio.then_some(RowAction::AddDocumentFromFile),
            folio.then_some(RowAction::AddAssets),
            (named || folio).then_some(RowAction::RenameDocument),
            sheet.then_some(RowAction::DuplicateSheet),
            named.then_some(RowAction::RemoveDocument),
        ]
        .into_iter()
        .flatten()
    }

    fn element_id(&self) -> ElementId {
        let path = |prefix, path: &Path| SharedString::from(format!("{prefix}:{}", path.display()));
        match self {
            Self::Folder(file) | Self::File(file) => path("explorer-file", file).into(),
            Self::Untitled(root) => path("explorer-untitled", root).into(),
            Self::Document(root, name) => path("explorer-part", &root.join(name)).into(),
            Self::Fields(root, name) => {
                SharedString::from(format!("explorer-fields:{}:{name}", root.display())).into()
            }
            Self::Assets(root) => path("explorer-assets", root).into(),
            Self::Properties(root) => path("explorer-properties", root).into(),
            Self::Support(root) => path("explorer-support", root).into(),
            Self::Asset(root, name) => {
                SharedString::from(format!("explorer-asset:{}:{name}", root.display())).into()
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn untitled_id(root: &Path) -> ElementId {
    RowKey::Untitled(root.to_owned()).element_id()
}

#[cfg(test)]
pub(crate) fn asset_id(root: &Path, name: &str) -> ElementId {
    RowKey::Asset(root.to_owned(), name.into()).element_id()
}

#[cfg(test)]
pub(crate) fn assets_id(root: &Path) -> ElementId {
    RowKey::Assets(root.to_owned()).element_id()
}

#[cfg(test)]
pub(crate) fn support_id(root: &Path) -> ElementId {
    RowKey::Support(root.to_owned()).element_id()
}

#[cfg(test)]
pub(crate) fn file_id(path: &Path) -> ElementId {
    RowKey::File(path.to_owned()).element_id()
}

#[cfg(test)]
pub(crate) fn properties_id(root: &Path) -> ElementId {
    RowKey::Properties(root.to_owned()).element_id()
}

#[cfg(test)]
pub(crate) fn fields_id(root: &Path, name: &str) -> ElementId {
    RowKey::Fields(root.to_owned(), name.into()).element_id()
}

#[cfg(test)]
pub(crate) fn document_id(path: &Path, name: &str) -> ElementId {
    RowKey::Document(path.to_owned(), name.into()).element_id()
}

/// What each open folio has now, which can be more than its file does.
struct OpenParts {
    /// The files and the names of its sheets.
    sheets: HashMap<PathBuf, Vec<(String, String)>>,
    /// Its files of fields.
    fields: HashMap<PathBuf, Vec<FieldsFile>>,
}

struct Row {
    key: RowKey,
    depth: usize,
    label: SharedString,
    glyph: &'static str,
    expanded: Option<bool>,
    tooltip: Option<PathBuf>,
    active: bool,
    unfilled: usize,
}

impl Row {
    fn new(key: RowKey, depth: usize, label: SharedString, glyph: &'static str) -> Self {
        Self {
            key,
            depth,
            label,
            glyph,
            expanded: None,
            tooltip: None,
            active: false,
            unfilled: 0,
        }
    }

    fn branch(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    /// Whether an arrow key opens or closes it.
    fn folds_with(&self, key: &str) -> bool {
        matches!(
            (key, self.expanded),
            ("right", Some(false)) | ("left", Some(true))
        )
    }
}

fn is_row_key(key: &str) -> bool {
    matches!(
        key,
        "home" | "end" | "up" | "down" | "left" | "right" | "enter"
    )
}

/// The row that a key goes to from another one.
fn row_from<'a>(rows: &'a [Row], from: Option<usize>, key: &str) -> Option<&'a Row> {
    match (key, from) {
        ("home", _) => rows.first(),
        ("end", _) => rows.last(),
        ("up", Some(index)) => rows.get(index.saturating_sub(1)),
        ("down", Some(index)) => rows.get(index + 1),
        ("right", Some(index)) if rows[index].expanded == Some(true) => rows
            .get(index + 1)
            .filter(|child| child.depth > rows[index].depth),
        ("left", Some(index)) if rows[index].expanded != Some(true) => rows[..index]
            .iter()
            .rfind(|parent| parent.depth < rows[index].depth),
        _ => None,
    }
}

#[derive(Default)]
struct PackageState {
    stamp: Option<Stamp>,
    result: Option<io::Result<Contents>>,
    task: Option<Task<()>>,
}

pub(crate) struct Explorer {
    focus: FocusHandle,
    scroll: ScrollHandle,
    selection: Option<RowKey>,
    scroll_to: Option<RowKey>,
    expanded: HashSet<PathBuf>,
    packages: HashMap<PathBuf, PackageState>,
    rename: Option<Rename>,
    keyboard_menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    selected_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    #[cfg(debug_assertions)]
    capture_drop: Option<(RowKey, SharedString)>,
    hovered: Option<RowKey>,
    /// The folio whose menu of what to add is open.
    adding: Option<RowKey>,
    #[cfg(debug_assertions)]
    capture_menu: Option<Entity<PopupMenu>>,
    expanded_assets: HashSet<PathBuf>,
    expanded_support: HashSet<PathBuf>,
}

impl Explorer {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            selection: None,
            scroll_to: None,
            expanded: HashSet::new(),
            packages: HashMap::new(),
            rename: None,
            keyboard_menu: None,
            selected_bounds: Default::default(),
            #[cfg(debug_assertions)]
            capture_drop: None,
            hovered: None,
            adding: None,
            #[cfg(debug_assertions)]
            capture_menu: None,
            expanded_assets: HashSet::new(),
            expanded_support: HashSet::new(),
        }
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// The folios that are open in the list, and those whose assets and whose Support are.
    pub(crate) fn expanded_packages(&self) -> [&HashSet<PathBuf>; 3] {
        [
            &self.expanded,
            &self.expanded_assets,
            &self.expanded_support,
        ]
    }

    pub(crate) fn restore_expanded_packages(&mut self, sets: [HashSet<PathBuf>; 3]) {
        [self.expanded, self.expanded_assets, self.expanded_support] = sets;
    }

    /// Whether it is in the Support of its folio.
    fn is_support(&self, key: &RowKey) -> bool {
        if let RowKey::Asset(root, _) = key {
            return self.is_support(&RowKey::Assets(root.clone()));
        }
        let Some((root, file)) = key.place() else {
            return false;
        };
        let Some(contents) = self.contents(root) else {
            return false;
        };
        let part = contents.parts.iter().find(|part| part.file() == file);
        let place = contents.places.iter().find(|place| place.file == file);
        part.is_some_and(|part| part.is_support()) || place.is_some_and(|place| place.support)
    }

    /// Chooses a row, which can then be seen.
    fn select(&mut self, key: RowKey) {
        if self.is_support(&key)
            && let Some((root, _)) = key.place()
        {
            self.expanded_support.insert(root.to_owned());
        }
        self.scroll_to = Some(key.clone());
        self.selection = Some(key);
    }

    fn append_package(
        &self,
        rows: &mut Vec<Row>,
        root: &Path,
        depth: usize,
        active: Option<(&Path, &str)>,
        open_parts: &OpenParts,
    ) {
        if let Some(contents) = self.contents(root) {
            self.append_contents(rows, contents, root, depth, active, open_parts);
        }
    }

    fn append_contents(
        &self,
        rows: &mut Vec<Row>,
        contents: &Contents,
        root: &Path,
        depth: usize,
        active: Option<(&Path, &str)>,
        open_parts: &OpenParts,
    ) {
        // The rows outside Support, and those in it.
        let mut own: [Vec<Row>; 2] = Default::default();
        let entries = &contents.parts;
        let saved = entries
            .iter()
            .map(|entry| (entry.file(), entry.name(), entry.is_support()));
        let open = open_parts.sheets.get(root).into_iter().flatten();
        // A sheet that was added since the folio was saved comes last.
        let new = open.filter(|(file, _)| !entries.iter().any(|entry| entry.file() == file));
        let new = new.map(|(file, name)| (&**file, &**name, false));
        for (file, name, is_support) in saved.chain(new) {
            let mut row = Row::new(
                RowKey::Document(root.to_owned(), file.to_owned()),
                depth + usize::from(is_support),
                name.to_owned().into(),
                file_glyph(file),
            );
            row.active = active == Some((root, file));
            own[usize::from(is_support)].push(row);
        }
        let files = open_parts.fields.get(root).unwrap_or(&contents.fields);
        let mut files: Vec<_> = files
            .iter()
            .map(|file| (RowKey::Fields(root.to_owned(), file.name.clone()), file))
            .collect();
        let row_of = |(key, file): (RowKey, &FieldsFile), depth| {
            let mut row = Row::new(key, depth, file.name.clone().into(), COLOR_FIELDS);
            row.unfilled = file.unfilled;
            row
        };
        for place in &contents.places {
            let depth = depth + usize::from(place.support);
            let own = &mut own[usize::from(place.support)];
            let is_here = |key: &RowKey| key.place().is_some_and(|(_, file)| file == place.file);
            if let Some(at) = files.iter().position(|(key, _)| is_here(key)) {
                own.push(row_of(files.remove(at), depth));
            } else if place.file == SETTINGS {
                let key = RowKey::Properties(root.to_owned());
                let glyph = regular::DOCUMENT_SETTINGS;
                own.push(Row::new(key, depth, tr("properties"), glyph));
            } else if place.file == Place::ASSETS {
                self.append_assets(own, contents, root, depth);
            }
        }
        // The files that were added since then.
        own[0].extend(files.into_iter().map(|file| row_of(file, depth)));
        let [main, support] = own;
        rows.extend(main);
        if !support.is_empty() {
            let is_open = self.expanded_support.contains(root);
            let glyph = match is_open {
                true => regular::CHEVRON_DOWN,
                false => regular::CHEVRON_RIGHT,
            };
            let key = RowKey::Support(root.to_owned());
            rows.push(Row::new(key, depth, tr("explorer-support"), glyph).branch(is_open));
            // They are taken out when it is known what is in front.
            rows.extend(support);
        }
    }

    fn append_assets(&self, rows: &mut Vec<Row>, contents: &Contents, root: &Path, depth: usize) {
        let is_open = self.expanded_assets.contains(root);
        let glyph = match is_open {
            true => COLOR_FOLDER_OPEN,
            false => COLOR_FOLDER,
        };
        let key = RowKey::Assets(root.to_owned());
        rows.push(Row::new(key, depth, tr("contents-assets"), glyph).branch(is_open));
        if is_open {
            rows.extend(contents.assets.keys().map(|name| {
                let label = name.strip_prefix("assets/").unwrap_or(name);
                Row::new(
                    RowKey::Asset(root.to_owned(), name.clone()),
                    depth + 1,
                    label.to_owned().into(),
                    file_glyph(label),
                )
            }));
        }
    }

    fn disk_path(&self, key: &RowKey) -> Option<PathBuf> {
        match key {
            RowKey::Folder(path)
            | RowKey::File(path)
            | RowKey::Document(path, _)
            | RowKey::Fields(path, _)
            | RowKey::Assets(path)
            | RowKey::Asset(path, _)
            | RowKey::Properties(path) => Some(path.clone()),
            RowKey::Untitled(_) | RowKey::Support(_) => None,
        }
    }

    /// How many documents and sheets a folio has, if it was read.
    pub(crate) fn part_count(&self, root: &Path) -> Option<usize> {
        Some(self.entries(root)?.len())
    }

    fn contents(&self, root: &Path) -> Option<&Contents> {
        self.packages.get(root)?.result.as_ref()?.as_ref().ok()
    }

    /// The documents and the sheets of a folio.
    fn entries(&self, root: &Path) -> Option<&[folio_package::FolioDocument]> {
        self.contents(root)
            .map(|contents| contents.parts.as_slice())
    }

    fn append_file(
        &self,
        rows: &mut Vec<Row>,
        entry: FileEntry,
        depth: usize,
        tree: Option<&FileTree>,
        active: Option<&Location>,
        open_parts: &OpenParts,
    ) {
        let path = entry.path;
        let document = active.and_then(Location::document_file);
        let active_document = active
            .and_then(Location::package_path)
            .zip(document.as_deref());
        let key = if entry.folder {
            RowKey::Folder(path.clone())
        } else {
            RowKey::File(path.clone())
        };
        let package = !entry.folder && is_package(&path);
        // Its icon says that it is a folio.
        let name = match package {
            true => path_stem(&path),
            false => path_name(&path),
        };
        let mut row = if entry.folder {
            let expanded = tree.is_some_and(|tree| tree.children(&path).is_some());
            Row::new(
                key,
                depth,
                name,
                if expanded {
                    COLOR_FOLDER_OPEN
                } else {
                    COLOR_FOLDER
                },
            )
            .branch(expanded)
        } else if package {
            Row::new(key, depth, name, COLOR_FOLIO).branch(self.expanded.contains(&path))
        } else {
            let glyph = file_glyph(&name);
            Row::new(key, depth, name, glyph)
        };
        let main_visible = package && row.expanded == Some(true) && self.entries(&path).is_some();
        row.active = !entry.folder
            && !main_visible
            && active.is_some_and(|location| {
                location.package_path().unwrap_or_else(|| location.path()) == path
            });
        row.tooltip = Some(path.clone());
        rows.push(row);
        if package && self.expanded.contains(&path) {
            self.append_package(rows, &path, depth + 1, active_document, open_parts);
        }
    }
}

impl Workspace {
    pub(crate) fn commit_root_rename(
        &mut self,
        root: &Path,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .explorer
            .rename
            .as_ref()
            .is_some_and(|rename| rename.root == root || (folder && rename.root.starts_with(root)))
        {
            self.commit_document_rename(window, cx);
        }
    }

    pub(crate) fn forget_explorer_folio(&mut self, root: &Path) {
        self.explorer.expanded.remove(root);
        self.explorer.expanded_assets.remove(root);
        self.explorer.expanded_support.remove(root);
        self.explorer.packages.remove(root);
    }

    /// The folio of what is in front.
    pub(crate) fn active_root(&self, cx: &App) -> Option<PathBuf> {
        match self.active_book() {
            Some(book) => Some(book.root().to_owned()),
            None => self.tabs.active()?.read(cx).folio_path(),
        }
    }

    pub(crate) fn explorer_actions(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let new = {
            let focus = self.focus.clone();
            let build = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                [
                    (COLOR_FOLIO, tr("new-folio"), Command::NewFolio),
                    (
                        COLOR_TEMPLATE,
                        Command::NewFromTemplate.label(),
                        Command::NewFromTemplate,
                    ),
                ]
                .into_iter()
                .fold(
                    menu.action_context(focus.clone()),
                    |menu, (glyph, label, command)| {
                        menu.item(picture_item(glyph, label).action(command.action()))
                    },
                )
            };
            let label = tr("explorer-new");
            header_menu("explorer-new", label, regular::ADD, p, cx, build)
        };
        let (focus, workspace) = (self.focus.clone(), cx.weak_entity());
        let build = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            let menu = menu
                .action_context(focus.clone())
                .item(Command::OpenFile.popup_item(Command::OpenFile.label(), p))
                .item(Command::OpenFolder.popup_item(Command::OpenFolder.label(), p));
            let paths = cx.global::<Recent>().explorer_paths().cloned();
            recent_items(menu, paths, &workspace)
        };
        let label = tr("explorer-open");
        let open = header_menu("explorer-open", label, regular::FOLDER_OPEN, p, cx, build);
        div()
            .flex()
            .flex_shrink_0()
            .gap(metrics::S4)
            .children([new, open])
    }

    pub(crate) fn refresh_explorer(&mut self, force: bool, cx: &mut Context<Self>) {
        if !cx.global::<Settings>().panels.visible(Panel::Explorer) {
            return;
        }
        for root in &self.explorer.expanded {
            let state = self.explorer.packages.entry(root.clone()).or_default();
            if state.task.is_some() && !force {
                continue;
            }
            let previous = if force { None } else { state.stamp };
            let root = root.clone();
            state.task = Some(cx.spawn(async move |entity, cx| {
                let read = root.clone();
                let (stamp, result) = cx
                    .background_executor()
                    .spawn(async move {
                        match Stamp::read(&read) {
                            Ok(stamp) if Some(&stamp) != previous.as_ref() => {
                                let contents = Contents::load(&read);
                                (Some(stamp), Some(contents))
                            }
                            Ok(_) => (previous, None),
                            Err(error) => (None, Some(Err(error))),
                        }
                    })
                    .await;
                let _ = entity.update(cx, |workspace, cx| {
                    let Some(state) = workspace.explorer.packages.get_mut(&root) else {
                        return;
                    };
                    state.task = None;
                    state.stamp = stamp;
                    if result.is_some() {
                        state.result = result;
                        cx.notify();
                    }
                });
            }));
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn finish_explorer_capture(&mut self) {
        // The accessory capture window may paint before the background task's
        // notification. Stage the same package snapshot before taking the shot.
        for root in &self.explorer.expanded {
            let state = self.explorer.packages.entry(root.clone()).or_default();
            state.task = None;
            state.result = Some(Contents::load(root));
        }
    }

    pub(crate) fn reveal_explorer_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_panel(Panel::Explorer, window, cx);
        let key = if path.is_dir() {
            RowKey::Folder(path)
        } else {
            RowKey::File(path)
        };
        self.explorer.select(key);
        self.refresh_explorer(false, cx);
        cx.notify();
    }

    pub(crate) fn show_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_panel(Panel::Explorer, window, cx);
        self.explorer.focus.focus(window, cx);
        self.refresh_explorer(false, cx);
    }

    pub(crate) fn show_contents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_explorer(window, cx);
        if let Some(root) = self.active_root(cx) {
            let key = if self.staging_for(&root, cx).is_some() {
                RowKey::Untitled(root.clone())
            } else {
                RowKey::File(root.clone())
            };
            self.expand_package(&root, cx);
            self.explorer.select(key);
        }
    }

    pub(crate) fn expand_package(&mut self, root: &Path, cx: &mut Context<Self>) {
        if let Some(tree) = self.tree.as_mut()
            && root.starts_with(&tree.root)
            && let Err(error) = tree.reveal(root)
        {
            self.file_error(root, error, cx);
        }
        self.explorer.expanded.insert(root.to_owned());
        self.refresh_explorer(false, cx);
    }

    pub(crate) fn focus_document(&self, window: &mut Window, cx: &mut App) {
        let focus = match self.tabs.active_tab() {
            Some(TabId::Fields(id)) => self.tabs.fields(id).unwrap().focus.clone(),
            Some(TabId::Properties(id)) => self.tabs.properties(id).unwrap().focus.clone(),
            Some(TabId::Image(..)) => self.auxiliary_focus.clone(),
            Some(TabId::Sheet(id, _)) if self.output_fills(cx) => {
                let output = &self.book(id).expect("an open book").output;
                output.read(cx).focus_handle(cx)
            }
            Some(TabId::Sheet(..)) => {
                let view = self.active_view().expect("an open book").clone();
                view.update(cx, |view, cx| view.focus_view(window, cx));
                return;
            }
            Some(TabId::Document(id)) => {
                let view = self.tabs.get(id).unwrap().read(cx);
                if self.tabs.is_unavailable(id) {
                    self.auxiliary_focus.clone()
                } else if view.mode == crate::documents::Mode::Output {
                    view.output_focus.clone()
                } else if let Some(focus) = view.slides_focus(cx) {
                    focus
                } else {
                    view.editor.focus_handle(cx)
                }
            }
            None if self.tree.is_some()
                && cx.global::<Settings>().panels.visible(Panel::Explorer) =>
            {
                self.explorer.focus.clone()
            }
            None => self.auxiliary_focus.clone(),
        };
        focus.focus(window, cx);
    }

    /// Where the document or the sheet in front is.
    fn location_in_front(&self, cx: &App) -> Option<Location> {
        let sheet = self.tabs.active_sheet().and_then(|(id, sheet)| {
            let book = self.book(id)?;
            let (_, file) = book.sheet(sheet, cx)?;
            Some(Location::folio_document(book.root().to_owned(), &file))
        });
        self.tabs
            .active()
            .filter(|_| !self.tabs.showing_auxiliary())
            .and_then(|tab| tab.read(cx).recovery_location())
            .or(sheet)
    }

    fn parts_now(&self, cx: &App) -> OpenParts {
        let sheets = self
            .books
            .iter()
            .map(|book| {
                let tabs = &book.view.read(cx).book.doc().tabs;
                let names = tabs.iter().map(|tab| (tab.file.clone(), tab.name.clone()));
                (book.root().to_owned(), names.collect())
            })
            .collect();
        let fields = self.tabs.entries().iter().filter_map(|tab| {
            let view = tab.read(cx);
            Some((view.folio_path()?, fields_files(&view.field_values(cx))))
        });
        OpenParts {
            sheets,
            fields: fields.collect(),
        }
    }

    fn explorer_rows(&self, cx: &App) -> Vec<Row> {
        let active = self.location_in_front(cx);
        let active = active.as_ref();
        let open_parts = self.parts_now(cx);
        let books = self.books.iter().filter(|book| book.staged.is_none());
        let books: Vec<_> = books
            .map(|book| Location::Folio(book.root().to_owned()))
            .collect();
        let open = self.tabs.entries().iter();
        let mut rows = Vec::new();
        for (entry, depth) in files(
            self.tree.as_ref(),
            open.clone()
                .filter_map(|tab| {
                    let view = tab.read(cx);
                    view.staged_folio
                        .is_none()
                        .then_some(view.location.as_ref())
                        .flatten()
                })
                .chain(&books),
        ) {
            self.explorer.append_file(
                &mut rows,
                entry,
                depth,
                self.tree.as_ref(),
                active,
                &open_parts,
            );
        }
        let mut untitled_roots = HashSet::new();
        let active_root = active.and_then(Location::package_path);
        let active_file = active.and_then(Location::document_file);
        let active_document = active_root.zip(active_file.as_deref());
        for staging in self.stages(cx) {
            let root = staging.path();
            if !untitled_roots.insert(root.clone()) {
                continue;
            }
            let expanded = self.explorer.expanded.contains(&root);
            let mut row = Row::new(
                RowKey::Untitled(root.clone()),
                0,
                staging.name(),
                COLOR_FOLIO,
            )
            .branch(expanded);
            row.active =
                active_root == Some(&root) && !(expanded && self.explorer.entries(&root).is_some());
            rows.push(row);
            if expanded {
                self.explorer
                    .append_package(&mut rows, &root, 1, active_document, &open_parts);
            }
        }
        self.rows_shown(rows, cx)
    }

    /// The rows with what is in front marked, without those in a Support that is closed.
    fn rows_shown(&self, mut rows: Vec<Row>, cx: &App) -> Vec<Row> {
        let active_tab = self.tabs.active_tab();
        let package = self
            .tabs
            .active()
            .and_then(|tab| tab.read(cx).location.as_ref())
            .and_then(Location::package_path);
        let has_properties: HashSet<_> = rows
            .iter()
            .filter_map(|row| match &row.key {
                RowKey::Properties(root) => Some(root.clone()),
                _ => None,
            })
            .collect();
        for row in &mut rows {
            match &row.key {
                RowKey::Fields(root, file) => {
                    if let Some(TabId::Fields(id)) = active_tab {
                        row.active =
                            package == Some(root) && self.file_of_fields(id) == Some(file.as_str());
                    }
                }
                RowKey::Asset(root, name) if package == Some(root) => {
                    if let Some(TabId::Image(_, key)) = active_tab {
                        row.active = self
                            .tabs
                            .image(key)
                            .is_some_and(|image| image.path == *name);
                    }
                }
                RowKey::Properties(root) => {
                    row.active =
                        package == Some(root) && matches!(active_tab, Some(TabId::Properties(_)));
                }
                RowKey::File(path)
                    if matches!(active_tab, Some(TabId::Properties(_)))
                        && !has_properties.contains(path) =>
                {
                    row.active = self
                        .tabs
                        .active()
                        .is_some_and(|tab| tab.read(cx).path() == Some(path));
                }
                _ => {}
            }
        }
        // What is to fill in a Support that is closed is seen on its row.
        let mut closed: Option<usize> = None;
        let mut shown: Vec<Row> = Vec::new();
        for row in rows {
            if let Some(at) = closed.filter(|at| row.depth > shown[*at].depth) {
                shown[at].unfilled += row.unfilled;
                continue;
            }
            let is_closed = matches!(row.key, RowKey::Support(_)) && row.expanded == Some(false);
            closed = is_closed.then_some(shown.len());
            shown.push(row);
        }
        shown
    }

    fn toggle_explorer_row(&mut self, row: &Row, cx: &mut Context<Self>) {
        let Some(expanded) = row.expanded else { return };
        match &row.key {
            RowKey::File(path) | RowKey::Untitled(path) => {
                if expanded {
                    self.explorer.expanded.remove(path);
                } else {
                    self.expand_package(path, cx);
                }
            }
            RowKey::Folder(path) => self.toggle_folder(path, cx),
            RowKey::Assets(path) => {
                if expanded {
                    self.explorer.expanded_assets.remove(path);
                } else {
                    self.explorer.expanded_assets.insert(path.clone());
                }
            }
            RowKey::Support(path) => {
                if expanded {
                    self.explorer.expanded_support.remove(path);
                } else {
                    self.explorer.expanded_support.insert(path.clone());
                }
            }
            _ => {}
        }
    }

    fn activate_explorer_row(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.browse(window, cx, |workspace, window, cx| {
            workspace.open_explorer_row(row, window, cx);
        });
    }

    fn open_explorer_row(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        match &row.key {
            RowKey::File(path) => self.open_path(path.clone(), window, cx),
            RowKey::Untitled(root) => {
                self.show_folio(root, window, cx);
            }
            RowKey::Document(root, file) => {
                self.show_part(root, file, window, cx);
            }
            RowKey::Fields(root, file) => {
                self.open_fields_of(root, Some(file), window, cx);
            }
            RowKey::Asset(root, name) => self.open_package_asset(root, name, window, cx),
            RowKey::Properties(root) => {
                self.show_properties_of(root, window, cx);
            }
            _ => self.toggle_explorer_row(row, cx),
        }
    }

    /// The document in front, if it is of this folio, or one that is now. A folio with only
    /// sheets has none to show.
    fn show_a_part_of(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let front = self.tabs.active();
        if let Some(front) = front.filter(|tab| tab.read(cx).folio_path().as_deref() == Some(root))
        {
            return Some(front.entity_id());
        }
        let id = self.open_folio_primary(root, window, cx)?;
        if !self.is_contents(id, cx) {
            self.activate(id, window, cx);
        }
        Some(id)
    }

    fn show_properties_of(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_a_part_of(root, window, cx).is_some()
            && let Some(id) = self.open_folio_primary(root, window, cx)
        {
            self.show_properties_in(id, window, cx);
        }
    }

    /// Whether a view is of a folio with only sheets. Its fields and properties have tabs, and
    /// it has none.
    pub(crate) fn is_contents(&self, id: EntityId, cx: &App) -> bool {
        self.tabs
            .get(id)
            .is_some_and(|tab| tab.read(cx).is_contents())
    }

    /// Shows the fields of a folio, or of one of its files, and gives the tab they are in.
    pub(crate) fn open_fields_of(
        &mut self,
        root: &Path,
        file: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let part = self.show_a_part_of(root, window, cx)?;
        self.show_fields_in(part, None, window, cx);
        let Some(TabId::Fields(id)) = self.tabs.active_tab() else {
            return None;
        };
        self.show_file_of_fields(id, file, cx);
        Some(id)
    }

    fn explorer_action(
        &mut self,
        key: &RowKey,
        action: RowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            RowAction::Open => self.explorer_click(key, false, window, cx),
            RowAction::Properties => match key {
                RowKey::File(path) if !is_package(path) => {
                    self.open_path(path.clone(), window, cx);
                    self.show_properties(window, cx);
                }
                RowKey::File(root) | RowKey::Untitled(root) => {
                    self.show_properties_of(root, window, cx);
                }
                _ => {}
            },
            RowAction::NewFields | RowAction::AllFields => {
                let (RowKey::File(root)
                | RowKey::Untitled(root)
                | RowKey::Document(root, _)
                | RowKey::Fields(root, _)) = key
                else {
                    return;
                };
                if self.open_fields_of(root, None, window, cx).is_some()
                    && action == RowAction::NewFields
                {
                    self.new_field_dialog(true, window, cx);
                }
            }
            RowAction::NewDocument
            | RowAction::NewSheet
            | RowAction::NewPresentation
            | RowAction::AddDocumentFromFile
            | RowAction::AddAssets => {
                let root = match key {
                    RowKey::File(root) | RowKey::Document(root, _) | RowKey::Untitled(root) => {
                        Some(root.clone())
                    }
                    _ => None,
                };
                if let Some(root) = root {
                    if matches!(key, RowKey::Document(..)) {
                        self.explorer.select(key.clone());
                    }
                    match action {
                        RowAction::NewDocument => self.new_explorer_document(&root, window, cx),
                        RowAction::NewSheet => {
                            self.new_explorer_sheet(&root, window, cx);
                        }
                        RowAction::NewPresentation => {
                            self.new_explorer_slides(&root, window, cx);
                        }
                        RowAction::AddAssets => self.choose_assets(&root, window, cx),
                        _ => self.choose_explorer_document(&root, window, cx),
                    }
                }
            }
            RowAction::RenameDocument | RowAction::RemoveDocument => {
                if let RowKey::Fields(root, file) = key {
                    let Some(id) = self.open_fields_of(root, Some(file), window, cx) else {
                        return;
                    };
                    if action == RowAction::RenameDocument {
                        self.rename_file_of_fields(id, file, window, cx);
                    } else {
                        self.delete_file_of_fields(id, file, window, cx);
                    }
                } else if let RowKey::File(root) | RowKey::Untitled(root) = key {
                    if key.is_folio() {
                        self.explorer.focus.focus(window, cx);
                        self.rename_explorer_folio(root, window, cx);
                    }
                } else if let RowKey::Document(root, file) = key {
                    if action == RowAction::RenameDocument {
                        self.explorer.focus.focus(window, cx);
                        self.rename_explorer_document(root, file, window, cx);
                    } else {
                        self.confirm_remove_explorer_document(
                            root,
                            file,
                            document_rows::trash_document,
                            window,
                            cx,
                        );
                    }
                }
            }
            RowAction::DuplicateSheet => {
                if let RowKey::Document(root, file) = key
                    && let Some(copy) = self.duplicate_sheet(root, file, window, cx)
                {
                    self.explorer.select(RowKey::Document(root.clone(), copy));
                }
            }
            RowAction::MoveToSupport | RowAction::MoveOutOfSupport => {
                let is_support = action == RowAction::MoveToSupport;
                if let Some((root, file)) = key.place() {
                    self.set_support(root, &file, is_support, window, cx);
                }
            }
            RowAction::CloseFolio | RowAction::CloseFolder => {
                let root = match key {
                    RowKey::Folder(path) | RowKey::File(path) | RowKey::Untitled(path) => {
                        Some(path.clone())
                    }
                    _ => None,
                };
                if let Some(root) = root {
                    self.close_explorer_root(root, action == RowAction::CloseFolder, window, cx);
                }
            }
            RowAction::CloseFile => {
                if let RowKey::File(path) = key
                    && let Some(id) = self.open_tab_at(path, cx)
                {
                    self.close_tab(id, window, cx);
                }
            }
            RowAction::Reveal | RowAction::CopyPath => {
                let Some(path) = self.explorer.disk_path(key) else {
                    return;
                };
                if action == RowAction::CopyPath {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        path.to_string_lossy().into_owned(),
                    ));
                } else if let Err(error) = reveal_on_disk(&path) {
                    self.file_error(&path, error, cx);
                }
            }
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn stage_explorer_capture(
        &mut self,
        scene: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_contents(window, cx);
        self.finish_explorer_capture();
        let root = self
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .path()
            .unwrap()
            .to_owned();
        self.explorer.expanded_assets.insert(root.clone());
        self.explorer.clear_selection();
        self.focus_document(window, cx);
        match scene {
            "explorer-hover" => self.explorer.hovered = Some(RowKey::File(root)),
            "explorer-image" => {
                let name = self
                    .explorer
                    .contents(&root)
                    .unwrap()
                    .assets
                    .keys()
                    .next()
                    .unwrap()
                    .clone();
                self.open_package_asset(&root, &name, window, cx);
            }
            "explorer-properties" => self.show_properties(window, cx),
            "explorer-menu" => {
                let workspace = cx.weak_entity();
                let p = Palette::interface(cx);
                self.explorer.capture_menu =
                    Some(PopupMenu::build(window, cx, move |menu, _, _| {
                        let key = RowKey::File(root);
                        row_menu(menu, &key, false, false, key.close_action(0), &workspace, p)
                    }));
            }
            _ => {}
        }
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn stage_new_folio_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run(crate::commands::Command::NewDocument, window, cx);
        let root = self.tabs.active().unwrap().read(cx).folio_path().unwrap();
        self.explorer.expanded_assets.insert(root);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn stage_template_capture(
        &mut self,
        filename: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let template = crate::file_commands::templates()
            .into_iter()
            .find(|template| template.value.ends_with(filename))
            .expect("capture template");
        let stage = crate::documents::StagedFolio::from_template(
            &template.value,
            &self.recovery_directory(),
        )
        .expect("stage capture template");
        self.explorer.expanded_assets.insert(stage.path());
        self.open_staged_folio(stage, None, window, cx)
            .expect("open capture template");
    }

    #[cfg(debug_assertions)]
    pub(crate) fn stage_document_rows_capture(
        &mut self,
        scene: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(scene, "folio-untitled" | "folio-untitled-2") {
            self.run(crate::commands::Command::NewDocument, window, cx);
        }
        self.show_contents(window, cx);
        self.finish_explorer_capture();
        let root = self.tabs.active().unwrap().read(cx).folio_path().unwrap();
        self.explorer.clear_selection();
        match scene {
            "folio-dragging" => {
                let entries = self.document_entries(&root).unwrap();
                self.explorer.capture_drop = Some((
                    RowKey::Document(root, entries[1].file().to_owned()),
                    entries[0].name().to_owned().into(),
                ));
            }
            "folio-renaming" => {
                let file = self.document_entries(&root).unwrap()[1].file().to_owned();
                self.explorer
                    .select(RowKey::Document(root.clone(), file.clone()));
                self.rename_explorer_document(&root, &file, window, cx);
            }
            "folio-untitled" | "folio-untitled-2" => {
                let primary = self.tabs.active_id().unwrap();
                if scene == "folio-untitled" {
                    folio_package::Folio::open(&root)
                        .unwrap()
                        .add_asset("assets/notes.csv", b"Notes\n")
                        .unwrap();
                }
                self.new_explorer_document(&root, window, cx);
                self.explorer.rename = None;
                self.activate(primary, window, cx);
            }
            "folio-two-documents-tabs" => {
                let file = self.document_entries(&root).unwrap()[1].file().to_owned();
                let id = self.open_folio_document(&root, &file, window, cx).unwrap();
                self.activate(id, window, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn stage_folio_icon_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.tabs.active_id().unwrap();
        let roots: Vec<_> = self
            .tabs
            .entries()
            .iter()
            .filter_map(|tab| tab.read(cx).folio_path())
            .collect();
        self.show_explorer(window, cx);
        for root in roots {
            self.expand_package(&root, cx);
        }
        self.run(crate::commands::Command::NewDocument, window, cx);
        self.show_contents(window, cx);
        self.finish_explorer_capture();
        self.activate(active, window, cx);
    }

    pub(crate) fn explorer_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.explorer.rename.is_some() || self.explorer.keyboard_menu.is_some() {
            return;
        }
        self.show_explorer(window, cx);
        let rows = self.explorer_rows(cx);
        let Some(row) = rows
            .iter()
            .find(|row| self.explorer.selection.as_ref() == Some(&row.key))
            .or_else(|| rows.iter().find(|row| row.active))
            .or_else(|| rows.first())
        else {
            return;
        };
        let key = row.key.clone();
        let close = key.close_action(row.depth);
        if command == Command::RenameExplorerDocument {
            self.explorer_action(&key, RowAction::RenameDocument, window, cx);
            return;
        }
        let can_remove = match &key {
            RowKey::Document(root, _) => self
                .explorer
                .entries(root)
                .is_some_and(|entries| entries.len() > 1),
            RowKey::Fields(..) => true,
            _ => false,
        };
        self.explorer.select(key.clone());
        let workspace = cx.weak_entity();
        let palette = Palette::interface(cx);
        let focus = self.explorer.focus.clone();
        let is_support = self.explorer.is_support(&key);
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            row_menu(
                menu.action_context(focus),
                &key,
                is_support,
                can_remove,
                close,
                &workspace,
                palette,
            )
        });
        if menu.read(cx).is_empty() {
            return;
        }
        let viewport = self.explorer.scroll.bounds();
        let bounds = self.explorer.selected_bounds.get();
        let position = point(
            viewport.left() + metrics::S16,
            bounds.bottom().clamp(viewport.top(), viewport.bottom()),
        );
        let subscription = cx.subscribe(&menu, |workspace, _, _: &DismissEvent, cx| {
            workspace.explorer.keyboard_menu = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.explorer.keyboard_menu = Some((menu, position, subscription));
    }

    fn explorer_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.explorer.focus.is_focused(window) {
            return false;
        }
        let rows = self.explorer_rows(cx);
        let selected = rows
            .iter()
            .position(|row| Some(&row.key) == self.explorer.selection.as_ref())
            .or_else(|| rows.iter().position(|row| row.active))
            .or_else(|| (!rows.is_empty()).then_some(0));
        if key == "escape" {
            self.focus_document(window, cx);
            return true;
        }
        if !is_row_key(key) {
            return false;
        }
        if let Some(row) = row_from(&rows, selected, key) {
            self.explorer.select(row.key.clone());
        } else if let Some(row) = selected.map(|index| &rows[index]) {
            if key == "enter" {
                self.activate_explorer_row(row, window, cx);
            } else if row.folds_with(key) {
                self.toggle_explorer_row(row, cx);
            }
            self.explorer.select(row.key.clone());
        }
        cx.notify();
        true
    }

    /// The tree, and how many rows it has.
    pub(crate) fn render_explorer(
        &mut self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, usize) {
        let rows = self.explorer_rows(cx);
        let count = rows.len();
        let mut list = shell::explorer::explorer_list();
        let scroll_to = self.explorer.scroll_to.take();
        let mut index = 0;
        if rows.is_empty() {
            list = list.child(explorer_note(tr("no-folio"), metrics::ROW_INSET, p, cx));
        }
        let focused = self.explorer.focus.contains_focused(window, cx);
        let focused_row = focused
            .then(|| {
                rows.iter()
                    .find(|row| self.explorer.selection.as_ref() == Some(&row.key))
                    .or_else(|| rows.iter().find(|row| row.active))
                    .or_else(|| rows.first())
                    .map(|row| row.key.clone())
            })
            .flatten();
        let positions = shell::explorer::sibling_positions(rows.iter().map(|row| row.depth));
        for (row, position) in rows.into_iter().zip(positions) {
            let key = row.key.clone();
            let depth = row.depth;
            let inset =
                shell::explorer::indent(depth - usize::from(self.explorer.is_support(&key)));
            if scroll_to.as_ref() == Some(&key) {
                self.explorer.scroll.scroll_to_item(index);
            }
            list = list.child(self.render_explorer_row(
                row,
                position,
                focused_row.as_ref() == Some(&key),
                window.last_input_was_keyboard(),
                p,
                cx,
            ));
            index += 1;
            if let RowKey::Assets(path) = &key
                && self.explorer.expanded_assets.contains(path)
                && self
                    .explorer
                    .contents(path)
                    .is_some_and(|contents| contents.assets.is_empty())
            {
                let label = tr("contents-no-assets");
                list = list.child(
                    explorer_note(label.clone(), inset + metrics::S32, p, cx)
                        .id((key.element_id(), "empty"))
                        .test_support()
                        .aria_label(label),
                );
                index += 1;
            }
            if let RowKey::File(path) = &key
                && self.explorer.expanded.contains(path)
            {
                let status = match self
                    .explorer
                    .packages
                    .get(path)
                    .and_then(|state| state.result.as_ref())
                {
                    None => Some(tr("loading-contents")),
                    Some(Err(error)) => Some(crate::diagnostics::file_error(
                        path,
                        crate::diagnostics::file_diagnostic(error).render(),
                    )),
                    Some(Ok(_)) => None,
                };
                if let Some(status) = status {
                    list = list.child(explorer_note(status, inset + metrics::ICON, p, cx));
                    index += 1;
                }
            }
        }
        #[cfg(debug_assertions)]
        let menu = self.explorer.capture_menu.as_ref().map(|menu| {
            deferred(
                anchored()
                    .position(metrics::EXPLORER_CAPTURE_MENU)
                    .child(menu.clone()),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
        });
        let tree = shell::explorer::explorer_navigation(
            &self.explorer.focus,
            focused && focused_row.is_none(),
            p,
            window,
        )
        .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::none()
                && workspace.explorer_key(&event.keystroke.key, window, cx)
            {
                cx.stop_propagation();
                window.prevent_default();
            }
        }))
        .child(PanelList::new("explorer-scroll", list).tracked(&self.explorer.scroll))
        .children(
            self.explorer
                .keyboard_menu
                .as_ref()
                .map(|(menu, position, _)| {
                    deferred(
                        anchored()
                            .position(*position)
                            .snap_to_window_with_margin(metrics::S8)
                            .child(menu.clone()),
                    )
                    .with_priority(gpui_kit::base::POPUP_PRIORITY)
                }),
        )
        .children({
            #[cfg(debug_assertions)]
            {
                menu
            }
            #[cfg(not(debug_assertions))]
            {
                None::<Div>
            }
        });
        (tree.into_any_element(), count)
    }

    fn render_explorer_row(
        &self,
        row: Row,
        (position, siblings): (usize, usize),
        explorer_focused: bool,
        show_focus: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let selected = self.explorer.selection.as_ref() == Some(&row.key);
        // What is in Support stands in line with the rest.
        let is_support = self.explorer.is_support(&row.key);
        let inset = shell::explorer::indent(row.depth - usize::from(is_support));
        let badge_hint = (row.unfilled != 0).then(|| {
            let mut args = FluentArgs::new();
            args.set("count", row.unfilled);
            tr_args("fields-to-fill", &args)
        });
        let key = row.key.clone();
        let hover_key = key.clone();
        let id = key.element_id();
        // They stay as they are while the pointer is in the menu of one of them.
        let is_section = matches!(key, RowKey::Support(_));
        let show_controls = (selected && explorer_focused)
            || self.explorer.hovered.as_ref() == Some(&key)
            || self.explorer.adding.as_ref() == Some(&key);
        let selected_bounds = self.explorer.selected_bounds.clone();
        let close = key.close_action(row.depth);
        let glyph = row.expanded.map(|expanded| {
            if expanded {
                regular::CHEVRON_DOWN
            } else {
                regular::CHEVRON_RIGHT
            }
        });
        let ink = match &key {
            _ if row.active => p.accent_ink,
            RowKey::Properties(_) => CommandFamily::Blue.color(p),
            _ => p.muted,
        };
        let row_icon = shell::explorer::tree_icon(row.glyph, ink);
        let disclosure = if let Some(glyph) = glyph.filter(|_| !is_section) {
            let key = key.clone();
            let group = "disclosure";
            div()
                .id((key.element_id(), group))
                .group(group)
                .size(metrics::ICON)
                .relative()
                .flex_shrink_0()
                .child(
                    div()
                        .group_hover(group, |icon| icon.opacity(0.))
                        .child(row_icon),
                )
                .child(
                    div()
                        .absolute()
                        .inset(Pixels::ZERO)
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(0.)
                        .group_hover(group, |chevron| chevron.opacity(1.))
                        .child(icon(glyph, metrics::SMALL_ICON, ink)),
                )
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    cx.stop_propagation();
                    workspace.explorer_click(&key, true, window, cx);
                }))
                .into_any_element()
        } else {
            row_icon.into_any_element()
        };
        // Its chevron is after its name.
        let (before, after) = match is_section {
            true => (None, Some(disclosure)),
            false => (Some(disclosure), None),
        };
        let open_key = key.clone();
        let workspace = cx.weak_entity();
        let document = match &key {
            RowKey::Document(root, file) => Some((root.clone(), file.clone())),
            _ => None,
        };
        let rename = match &key {
            RowKey::Document(root, file) => self.explorer_rename_control(root, Some(file), cx),
            RowKey::File(root) | RowKey::Untitled(root) => {
                self.explorer_rename_control(root, None, cx)
            }
            _ => None,
        };
        let editing = rename.is_some();
        let place = key.place();
        let place = place.map(|(root, file)| (root.to_owned(), file));
        let label = row.label;
        let can_remove = document.as_ref().is_some_and(|(root, _)| {
            self.explorer
                .entries(root)
                .is_some_and(|entries| entries.len() > 1)
        }) || matches!(key, RowKey::Fields(..));
        #[cfg(debug_assertions)]
        let capture_drop = self
            .explorer
            .capture_drop
            .as_ref()
            .and_then(|(target, name)| (target == &key).then(|| name.clone()));
        #[cfg(not(debug_assertions))]
        let capture_drop = None::<SharedString>;
        shell::explorer::TreeRow {
            id,
            label: label.clone(),
            inset,
            depth: row.depth,
            position,
            siblings,
            expanded: row.expanded,
            active: row.active,
            selected,
            focused: explorer_focused,
            show_focus,
        }
        .render(p, cx)
        .when(explorer_focused, |row| {
            row.on_prepaint(move |bounds, _, _| selected_bounds.set(bounds))
        })
        .on_a11y_action(AccessibleAction::Focus, {
            let key = key.clone();
            shell::accessibility::listen(cx, move |workspace, window, cx| {
                workspace.select_explorer_row(&key, window, cx);
            })
        })
        .when(row.expanded.is_some(), |row| {
            [AccessibleAction::Expand, AccessibleAction::Collapse]
                .into_iter()
                .fold(row, |row, action| {
                    let key = key.clone();
                    row.on_a11y_action(
                        action,
                        shell::accessibility::listen(cx, move |workspace, window, cx| {
                            if let Some(row) = workspace.select_explorer_row(&key, window, cx)
                                && row.expanded == Some(action == AccessibleAction::Collapse)
                            {
                                workspace.toggle_explorer_row(&row, cx);
                            }
                        }),
                    )
                })
        })
        .when(is_section && !selected, |row| {
            let line = div().absolute().top(Pixels::ZERO).h(metrics::SEPARATOR);
            let line = line.left(inset).right(metrics::S8).bg(p.border);
            row.child(line)
        })
        .when(is_section, |row| row.text_color(p.muted))
        .children(before)
        .when(glyph.is_some() || close.is_some(), |element| {
            element.on_hover(cx.listener(move |workspace, hovered: &bool, _, cx| {
                let active = &mut workspace.explorer.hovered;
                if *hovered {
                    *active = Some(hover_key.clone());
                } else if active.as_ref() == Some(&hover_key) {
                    *active = None;
                }
                cx.notify();
            }))
        })
        .child(rename.unwrap_or_else(|| {
            div()
                .flex()
                .flex_1()
                .items_center()
                .min_w(Pixels::ZERO)
                .child(
                    div()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .child(label.clone().test_text(label.clone())),
                )
                .children(after)
                .into_any_element()
        }))
        .when_some(place.filter(|_| !editing), |element, (root, file)| {
            let zones = key.element_id();
            let drag = DocumentDrag {
                root: root.clone(),
                file: file.clone(),
                name: label,
            };
            element
                .on_drag(drag, move |drag, _, _, cx| drag_label(drag, p, cx))
                .children([false, true].map(|after| {
                    let drop_root = root.clone();
                    let target = file.clone();
                    let hover_root = root.clone();
                    let hover_file = file.clone();
                    let zone = (zones.clone(), if after { "after" } else { "before" });
                    let drop_line = div()
                        .id(zone)
                        .test_support()
                        .absolute()
                        .left(Pixels::ZERO)
                        .right(Pixels::ZERO)
                        .h(metrics::row(cx) / 2.0)
                        .map(|zone| {
                            if after {
                                zone.bottom(Pixels::ZERO)
                            } else {
                                zone.top(Pixels::ZERO)
                            }
                        })
                        .drag_over(move |style, drag: &DocumentDrag, _, _| {
                            if drag.root == hover_root && drag.file != hover_file {
                                let style = style.border_color(p.accent_ink);
                                if after {
                                    style.border_b(metrics::S2)
                                } else {
                                    style.border_t(metrics::S2)
                                }
                            } else {
                                style
                            }
                        });
                    drop_line.on_drop(cx.listener(
                        move |workspace, drag: &DocumentDrag, window, cx| {
                            workspace.reorder_folio_document(
                                drag, &drop_root, &target, after, window, cx,
                            );
                        },
                    ))
                }))
        })
        .when(is_section, |element| {
            let RowKey::Support(root) = &key else {
                return element;
            };
            let (over, dropped) = (root.clone(), root.clone());
            element
                .drag_over(
                    move |style, drag: &DocumentDrag, _, _| match drag.root == over {
                        true => style.bg(p.selection),
                        false => style,
                    },
                )
                .on_drop(
                    cx.listener(move |workspace, drag: &DocumentDrag, window, cx| {
                        if drag.root == dropped {
                            workspace.set_support(&dropped, &drag.file, true, window, cx);
                        }
                    }),
                )
        })
        .when_some(capture_drop, |element, name| {
            element
                .child(
                    div()
                        .absolute()
                        .left(Pixels::ZERO)
                        .right(Pixels::ZERO)
                        .top(Pixels::ZERO)
                        .h(metrics::S2)
                        .bg(p.accent_ink),
                )
                .child(
                    document_drag_label(name, p, cx)
                        .absolute()
                        .left(metrics::EXPLORER_CAPTURE_DRAG_LEFT)
                        .top(-metrics::S8),
                )
        })
        .when_some(badge_hint, |element, hint| {
            element.child(
                div()
                    .id("unfilled-count")
                    .text_size(metrics::text_small(cx))
                    .text_color(p.muted)
                    .child(row.unfilled.to_string())
                    .tooltip(move |window, cx| tooltip(hint.clone(), cx).build(window, cx)),
            )
        })
        .when(key.is_folio() && show_controls, |element| {
            element.child(add_button(&key, &cx.weak_entity(), p, cx))
        })
        .when_some(close.filter(|_| show_controls), |element, action| {
            let key = key.clone();
            let label = action.label();
            element.child(
                row_button((key.element_id(), "close"), p, cx)
                    .tab_stop(false)
                    .size(metrics::control_small(cx))
                    .flex_shrink_0()
                    .p(Pixels::ZERO)
                    .tooltip(label.clone())
                    .accessibility_label(label)
                    .child(action.icon(p).render(metrics::SMALL_ICON))
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        cx.stop_propagation();
                        workspace.explorer_action(&key, action, window, cx);
                    })),
            )
        })
        .when_some(row.tooltip, |row, path| path_hint(row, &path))
        .when(!editing, |row| {
            let key = open_key.clone();
            row.on_a11y_action(
                AccessibleAction::Click,
                shell::accessibility::listen(cx, move |workspace, window, cx| {
                    workspace.explorer_click(&key, false, window, cx);
                }),
            )
            .on_click(
                cx.listener(move |workspace, event: &ClickEvent, window, cx| {
                    workspace.explorer_click(&open_key, false, window, cx);
                    if event.click_count() == 2
                        && !matches!(
                            open_key,
                            RowKey::Folder(_) | RowKey::Assets(_) | RowKey::Support(_)
                        )
                        && let Some(tab) = workspace.tabs.active_tab()
                    {
                        workspace.keep_tab(tab, cx);
                        if matches!(open_key, RowKey::Document(..)) || open_key.is_folio() {
                            let rename = RowAction::RenameDocument;
                            workspace.explorer_action(&open_key, rename, window, cx);
                        }
                    }
                }),
            )
        })
        .context_menu(move |menu, _, _| {
            row_menu(menu, &key, is_support, can_remove, close, &workspace, p)
        })
    }

    fn select_explorer_row(
        &mut self,
        key: &RowKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Row> {
        let row = self
            .explorer_rows(cx)
            .into_iter()
            .find(|row| &row.key == key)?;
        self.explorer.focus.focus(window, cx);
        self.explorer.select(key.clone());
        cx.notify();
        Some(row)
    }

    fn explorer_click(
        &mut self,
        key: &RowKey,
        disclosure: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It only opens and closes, so it is not chosen.
        if matches!(key, RowKey::Support(_)) {
            if let Some(row) = self.explorer_rows(cx).iter().find(|row| row.key == *key) {
                self.toggle_explorer_row(row, cx);
                cx.notify();
            }
            return;
        }
        if let Some(row) = self.select_explorer_row(key, window, cx) {
            if disclosure {
                self.toggle_explorer_row(&row, cx);
            } else {
                self.activate_explorer_row(&row, window, cx);
            }
            cx.notify();
        }
    }
}

fn row_menu(
    menu: PopupMenu,
    key: &RowKey,
    is_support: bool,
    can_remove: bool,
    close: Option<RowAction>,
    workspace: &WeakEntity<Workspace>,
    p: Palette,
) -> PopupMenu {
    let mut actions: Vec<_> = key.actions().collect();
    if key.place().is_some() {
        let remove = |action: &RowAction| *action == RowAction::RemoveDocument;
        let at = actions.iter().position(remove).unwrap_or(actions.len());
        let action = match is_support {
            true => RowAction::MoveOutOfSupport,
            false => RowAction::MoveToSupport,
        };
        actions.insert(at, action);
    }
    actions
        .into_iter()
        .filter(|action| *action != RowAction::RemoveDocument || can_remove)
        .chain(close)
        .fold(menu, |menu, action| {
            let item = action_item(action, key, workspace, p);
            // What a folio gets is a group of its own.
            let starts = key.is_folio() && action == RowAction::NEW[0] || Some(action) == close;
            let menu = if starts { menu.separator() } else { menu };
            menu.item(match action {
                RowAction::RenameDocument
                    if matches!(key, RowKey::Document(..)) || key.is_folio() =>
                {
                    item.action(Command::RenameExplorerDocument.action())
                }
                _ => item,
            })
        })
}

fn action_item(
    action: RowAction,
    key: &RowKey,
    workspace: &WeakEntity<Workspace>,
    p: Palette,
) -> PopupMenuItem {
    let (key, workspace) = (key.clone(), workspace.clone());
    action.item(p).on_click(move |_, window, cx| {
        workspace
            .update(cx, |workspace, cx| {
                workspace.explorer_action(&key, action, window, cx)
            })
            .ok();
    })
}

/// What a folio gets is chosen on its own row.
fn add_button(
    key: &RowKey,
    workspace: &WeakEntity<Workspace>,
    p: Palette,
    cx: &App,
) -> impl IntoElement + use<> {
    let label = tr("explorer-add");
    let (id, workspace) = (key.element_id(), workspace.clone());
    let (of_menu, of_state) = (key.clone(), key.clone());
    let state = workspace.clone();
    let control = row_button((id.clone(), "add"), p, cx)
        .tab_stop(false)
        .size(metrics::control_small(cx))
        .p(Pixels::ZERO)
        .tooltip(label.clone())
        .accessibility_label(label)
        .child(icon(regular::ADD, metrics::SMALL_ICON, p.ink))
        .menu_trigger()
        .dropdown_menu(move |menu, _, _| {
            let item =
                |menu: PopupMenu, action| menu.item(action_item(action, &of_menu, &workspace, p));
            let menu = RowAction::NEW.into_iter().fold(menu, item);
            RowAction::FROM_FILE
                .into_iter()
                .fold(menu.separator(), item)
        })
        .on_open_change(move |open, _, cx| {
            let adding = open.then(|| of_state.clone());
            state
                .update(cx, |workspace, cx| {
                    workspace.explorer.adding = adding;
                    cx.notify();
                })
                .ok();
        });
    // The row under it is not chosen.
    div()
        .id((id, "add-place"))
        .flex_shrink_0()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(control)
}

fn byte_count(bytes: u64) -> SharedString {
    let mut args = FluentArgs::new();
    if bytes < 1024 {
        args.set("size", bytes);
        tr_args("asset-bytes", &args)
    } else if bytes < 1024 * 1024 {
        args.set("size", format!("{:.1}", bytes as f64 / 1024.));
        tr_args("asset-kib", &args)
    } else if bytes < 1024 * 1024 * 1024 {
        args.set("size", format!("{:.1}", bytes as f64 / (1024. * 1024.)));
        tr_args("asset-mib", &args)
    } else {
        args.set(
            "size",
            format!("{:.1}", bytes as f64 / (1024. * 1024. * 1024.)),
        );
        tr_args("asset-gib", &args)
    }
}

fn explorer_note(message: SharedString, inset: Pixels, p: Palette, cx: &App) -> Div {
    div()
        .pl(inset)
        .pr(metrics::S8)
        .py(metrics::S4)
        .flex_shrink_0()
        .text_size(metrics::text_small(cx))
        .text_color(p.muted)
        .child(message)
}
fn is_sheet(file: &str) -> bool {
    sheet_format::is_tab(Path::new(file))
}

/// The colour icon for a file, by its extension.
pub(crate) fn file_glyph(name: &str) -> &'static str {
    let extension = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "svg") => {
            COLOR_IMAGE
        }
        Some("fsheet" | "csv" | "tsv" | "xlsx" | "xls" | "numbers") => COLOR_TABLE,
        Some("fslides" | "pptx" | "pptm" | "potx" | "ppsx" | "ppt") => COLOR_SLIDES,
        Some("fdoc" | "md" | "txt" | "docx" | "doc" | "rtf") => COLOR_DOCUMENT_TEXT,
        _ => COLOR_DOCUMENT,
    }
}

#[cfg(test)]
mod tests {
    use super::{FileTree, Location, files};
    use std::{fs, path::PathBuf};

    #[gpui_kit::test]
    fn explorer_distinguishes_folios_from_their_documents_and_folders(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::RowKey;
        use crate::ui_assets::{COLOR_DOCUMENT_TEXT, COLOR_FOLDER_OPEN, COLOR_FOLIO};
        use crate::{
            commands::Command,
            tests::{open_workspace, update},
        };
        use folio_package::{Folio, FolioDocument};

        let directory = tempfile::tempdir().unwrap();
        let folder = dunce::canonicalize(directory.path()).unwrap();
        let root = folder.join("Agreement.folio");
        let mut folio = Folio::create(&root, "Agreement").unwrap();
        let list = [
            folio.documents()[0].clone(),
            FolioDocument::new("fees.fdoc".into()).unwrap(),
        ];
        folio
            .write_documents(&list, &[("fees.fdoc", b"Fees")], None)
            .unwrap();

        let (window, workspace) = open_workspace(cx, &folder.join("data"));
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.open_path(folder.clone(), window, cx);
            workspace.open_path(root.clone(), window, cx);
            workspace.show_contents(window, cx);
            workspace.run(Command::NewDocument, window, cx);
            workspace.show_contents(window, cx);
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let rows = workspace.read(cx).explorer_rows(cx);
            let glyph = |key| rows.iter().find(|row| row.key == key).unwrap().glyph;
            assert_eq!(glyph(RowKey::Folder(folder)), COLOR_FOLDER_OPEN);
            assert_eq!(glyph(RowKey::File(root.clone())), COLOR_FOLIO);
            assert_eq!(
                glyph(RowKey::Document(root, "fees.fdoc".into())),
                COLOR_DOCUMENT_TEXT
            );
            let untitled = rows
                .iter()
                .find(|row| matches!(row.key, RowKey::Untitled(_)))
                .unwrap();
            assert_eq!(untitled.glyph, COLOR_FOLIO);
        });
    }

    #[gpui_kit::test]
    fn a_new_folio_whose_text_shows_its_sheets_is_listed_once(cx: &mut gpui_kit::TestAppContext) {
        use super::RowKey;
        use crate::tests::{open_workspace, update};

        let directory = tempfile::tempdir().unwrap();
        let folder = dunce::canonicalize(directory.path()).unwrap();
        let (window, workspace) = open_workspace(cx, &folder.join("data"));
        update(cx, window, &workspace, |workspace, window, cx| {
            let template = PathBuf::from("Share Purchase Agreement.folio");
            workspace.create_from_template(template, window, cx);
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert!(workspace.books.iter().all(|book| book.staged.is_some()));
            let rows = workspace.explorer_rows(cx);
            let folio =
                |row: &&super::Row| matches!(row.key, RowKey::File(_) | RowKey::Untitled(_));
            assert_eq!(rows.iter().filter(folio).count(), 1);
        });
    }

    #[test]
    fn context_actions_apply_to_each_path_kind() {
        use super::{RowAction::*, RowKey};
        let root = PathBuf::from("Agreement.folio");
        for key in [
            RowKey::Folder("Workspace".into()),
            RowKey::File("Input.docx".into()),
            RowKey::Assets(root.clone()),
            RowKey::Properties(root.clone()),
            RowKey::Asset(root.clone(), "assets/example.png".into()),
        ] {
            assert_eq!(key.actions().collect::<Vec<_>>(), [Open, Reveal, CopyPath]);
        }
        assert_eq!(
            RowKey::File(root.clone()).actions().collect::<Vec<_>>(),
            [
                Open,
                Reveal,
                CopyPath,
                Properties,
                AllFields,
                NewDocument,
                NewSheet,
                NewPresentation,
                NewFields,
                AddDocumentFromFile,
                AddAssets,
                RenameDocument
            ]
        );
        assert_eq!(
            RowKey::Fields(root.clone(), "price".into())
                .actions()
                .collect::<Vec<_>>(),
            [
                Open,
                Reveal,
                CopyPath,
                AllFields,
                NewFields,
                RenameDocument,
                RemoveDocument
            ]
        );
        assert_eq!(
            RowKey::Document(root, "text.fdoc".into())
                .actions()
                .collect::<Vec<_>>(),
            [
                Open,
                Reveal,
                CopyPath,
                NewDocument,
                NewSheet,
                NewPresentation,
                NewFields,
                RenameDocument,
                RemoveDocument
            ]
        );
    }

    #[test]
    fn folder_tree_lists_documents_without_exposing_package_internals() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Annexes")).unwrap();
        folio_package::Folio::create(&root.join("Contract.folio"), "").unwrap();
        for path in [
            "Annexes/Appendix.md",
            "Draft.docx",
            "Note.txt",
            ".hidden.md",
            "Other.pdf",
        ] {
            fs::write(root.join(path), "").unwrap();
        }
        let mut tree = FileTree::new(root.to_owned()).unwrap();
        tree.toggle(&root.join("Annexes")).unwrap();
        let listed = files(Some(&tree), [&Location::File(root.join("Outside.md"))])
            .into_iter()
            .map(|(entry, depth)| {
                (
                    entry.path.strip_prefix(root).unwrap().to_owned(),
                    entry.folder,
                    depth,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            listed,
            [
                (PathBuf::new(), true, 0),
                ("Annexes".into(), true, 1),
                ("Annexes/Appendix.md".into(), false, 2),
                ("Contract.folio".into(), false, 1),
                ("Draft.docx".into(), false, 1),
                ("Note.txt".into(), false, 1),
            ]
        );
    }

    #[test]
    fn document_roots_deduplicate_packages_and_keep_tab_order() {
        let root = PathBuf::from("Contract.folio");
        let other = PathBuf::from("Other.folio");
        let plain = PathBuf::from("Letter.md");
        let files = files(
            None,
            &[
                Location::folio_document(root.clone(), "Annex.fdoc"),
                Location::Folio(root.clone()),
                Location::File(plain.clone()),
                Location::Folio(other.clone()),
            ],
        );
        assert_eq!(
            files
                .into_iter()
                .map(|(entry, depth)| (entry.path, entry.folder, depth))
                .collect::<Vec<_>>(),
            [(root, false, 0), (plain, false, 0), (other, false, 0)]
        );
    }
}
