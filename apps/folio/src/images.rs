use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Cursor},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use folio_editor::{FolioPaste, Selection};
use folio_format::{Document, Kind, Resources as _};
use folio_package::Folio;
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardEntry, ClipboardItem, Context, Div, DragMoveEvent, EntityId,
    EventEmitter, ExternalPaths, Focusable, Image, Pixels, Point, SharedString, Stateful,
    TestSupportExt, Window, div, prelude::*,
};
use image::ImageFormat;
use shell::panels::tools::{self, PictureTool, TextField};

use crate::{
    document_view::DocumentView,
    documents::{DocumentResources, Location, Mode, StagedFolio},
    file_commands::is_import,
    l10n::{tr, tr_args},
    metrics,
    palette::Palette,
    workspace::Workspace,
};

pub(crate) mod clipboard;

#[cfg(debug_assertions)]
pub(crate) mod capture;

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

#[derive(Debug)]
enum ImportError {
    Unsupported,
    Invalid,
    Storage(io::Error),
}

impl From<io::Error> for ImportError {
    fn from(error: io::Error) -> Self {
        Self::Storage(error)
    }
}

/// Import the original bytes and return the alt text and path of a figure.
fn import_asset(
    package: &mut Folio,
    bytes: &[u8],
    name: Option<&Path>,
) -> Result<(String, String), ImportError> {
    let format = image::guess_format(bytes).map_err(|_| ImportError::Unsupported)?;
    let extensions: &[&str] = match format {
        ImageFormat::Png => &["png"],
        ImageFormat::Jpeg => &["jpg", "jpeg"],
        ImageFormat::Gif => &["gif"],
        ImageFormat::WebP => &["webp"],
        _ => return Err(ImportError::Unsupported),
    };
    image::load_from_memory_with_format(bytes, format).map_err(|_| ImportError::Invalid)?;
    let extension = name
        .and_then(Path::extension)
        .and_then(|extension| extension.to_str())
        .and_then(|extension| {
            extensions
                .iter()
                .find(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
        .unwrap_or(&extensions[0]);
    let humanised = words(name);
    let alt = if humanised.is_empty() {
        tr("image-alt").to_string()
    } else {
        let mut chars = humanised.chars();
        format!("{}{}", chars.next().unwrap().to_uppercase(), chars.as_str())
    };
    let path = store(package, &humanised, "image", Some(extension), bytes)?;
    Ok((alt, path))
}

/// Stores a file of any kind as it is.
fn store_file(package: &mut Folio, path: &Path) -> io::Result<String> {
    let extension = path.extension().map(|it| words(Some(Path::new(it))));
    let extension = extension.filter(|it| !it.is_empty() && !it.contains(' '));
    let bytes = fs::read(path)?;
    store(
        package,
        &words(Some(path)),
        "file",
        extension.as_deref(),
        &bytes,
    )
}

/// The words of the name of a file, in lower case.
fn words(name: Option<&Path>) -> String {
    name.and_then(Path::file_stem)
        .unwrap_or_default()
        .to_string_lossy()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Under the words of its name, or a number after them where that is taken.
fn store(
    package: &mut Folio,
    words: &str,
    unnamed: &str,
    extension: Option<&str>,
    bytes: &[u8],
) -> io::Result<String> {
    let stem = if words.is_empty() {
        unnamed.to_owned()
    } else {
        words.replace(' ', "-")
    };
    let stem = &stem[..stem.floor_char_boundary(220)];
    let stem = if reserved(stem) {
        format!("{unnamed}-{stem}")
    } else {
        stem.to_owned()
    };

    for suffix in 1_u64.. {
        let mut path = format!("assets/{stem}");
        if suffix != 1 {
            path.push_str(&format!("-{suffix}"));
        }
        if let Some(extension) = extension {
            path.push_str(&format!(".{extension}"));
        }
        if package.store_asset(&path, bytes)? {
            return Ok(path);
        }
    }
    unreachable!()
}

pub(crate) enum Picture<'a> {
    File(&'a Path),
    Clipboard(&'a Image),
    /// A picture within text from another app.
    Pasted(&'a [u8]),
}

fn is_picture_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
    })
}

pub(crate) struct DroppedFiles {
    pub paths: ExternalPaths,
    pub boundary: Option<usize>,
}

impl EventEmitter<DroppedFiles> for DocumentView {}

impl Picture<'_> {
    fn import(&self, package: &mut Folio) -> Result<(String, String), ImportError> {
        match self {
            Self::File(path) => import_asset(package, &fs::read(path)?, Some(path)),
            Self::Pasted(bytes) => match import_asset(package, bytes, None) {
                Err(ImportError::Unsupported) => {
                    let pixels =
                        image::load_from_memory(bytes).map_err(|_| ImportError::Unsupported)?;
                    import_asset(package, &png(&pixels)?, None)
                }
                imported => imported,
            },
            Self::Clipboard(image) => {
                // Native clipboard images may be TIFF (macOS) or BMP (Windows).
                // Pasted images are always stored as PNG, with no supplied name.
                use gpui_kit::ImageFormat as ClipboardFormat;
                let format = match image.format {
                    ClipboardFormat::Png => return import_asset(package, image.bytes(), None),
                    ClipboardFormat::Jpeg => ImageFormat::Jpeg,
                    ClipboardFormat::Webp => ImageFormat::WebP,
                    ClipboardFormat::Gif => ImageFormat::Gif,
                    ClipboardFormat::Tiff => ImageFormat::Tiff,
                    ClipboardFormat::Bmp => ImageFormat::Bmp,
                    _ => return Err(ImportError::Unsupported),
                };
                let pixels = image::load_from_memory_with_format(image.bytes(), format)
                    .map_err(|_| ImportError::Invalid)?;
                import_asset(package, &png(&pixels)?, None)
            }
        }
    }
}

fn png(pixels: &image::DynamicImage) -> Result<Vec<u8>, ImportError> {
    let mut png = Cursor::new(Vec::new());
    pixels
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|_| ImportError::Invalid)?;
    Ok(png.into_inner())
}

impl ImportError {
    fn message(self, picture: Option<&Picture<'_>>) -> SharedString {
        let message = match self {
            Self::Unsupported => tr("image-unsupported"),
            Self::Invalid => tr("image-invalid"),
            Self::Storage(error) => {
                let mut args = FluentArgs::new();
                args.set(
                    "error",
                    crate::diagnostics::file_diagnostic(&error)
                        .render()
                        .to_string(),
                );
                tr_args("image-import-error", &args)
            }
        };
        match picture {
            Some(Picture::File(path)) => {
                let mut args = FluentArgs::new();
                args.set("path", path.to_string_lossy().into_owned());
                args.set("error", message.to_string());
                tr_args("file-error", &args)
            }
            Some(Picture::Clipboard(_) | Picture::Pasted(_)) | None => message,
        }
    }
}

impl DocumentView {
    pub(crate) fn picture_drop_target(
        &self,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id("picture-drop-target")
            .relative()
            .on_drag_move(
                cx.listener(|view, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    let position = event.event.position;
                    let line = (event.bounds.contains(&position)
                        && event
                            .drag(cx)
                            .paths()
                            .iter()
                            .any(|path| is_picture_path(path)))
                    .then(|| {
                        view.editor
                            .read(cx)
                            .file_drop_boundary(&view.syntax.document, position)
                    })
                    .flatten()
                    .map(|(_, edge)| Bounds::new(edge.origin - event.bounds.origin, edge.size));
                    if view.file_drop_line != line {
                        view.file_drop_line = line;
                        cx.notify();
                    }
                }),
            )
            .on_file_drop_exit(cx.listener(|view, _, _, cx| {
                view.file_drop_line = None;
                cx.notify();
            }))
            .on_drop(cx.listener(|view, paths: &ExternalPaths, window, cx| {
                view.file_drop_line = None;
                let boundary = view
                    .editor
                    .read(cx)
                    .file_drop_boundary(&view.syntax.document, window.mouse_position())
                    .map(|(offset, _)| offset);
                cx.emit(DroppedFiles {
                    paths: paths.clone(),
                    boundary,
                });
                cx.notify();
            }))
            .child(self.editor.clone())
            .when_some(
                self.file_drop_line.filter(|_| cx.has_active_drag()),
                |target, edge| {
                    let inset = metrics::S16;
                    target.child(
                        div()
                            .id("picture-drop-indicator")
                            .absolute()
                            .top(edge.top())
                            .left(edge.left() + inset)
                            .w((edge.size.width - 2. * inset).max(Pixels::ZERO))
                            .h(edge.size.height)
                            .bg(palette.accent_ink)
                            .test_support(),
                    )
                },
            )
    }

    pub(crate) fn resource_loader(
        &self,
        cx: &App,
    ) -> impl FnOnce() -> io::Result<DocumentResources> + use<> {
        let location = self.location.clone();
        let staging = self.staged_folio.clone();
        let editor = self.editor.read(cx);
        let fields = editor.package_fields().cloned();
        let lists = editor.records().clone();
        let file = self.document_file();
        move || {
            let resources = match staging {
                Some(staging) => Folio::open(&staging.path()).map(DocumentResources::of),
                None => DocumentResources::open(location.as_ref()),
            };
            let resources = resources?.in_front(file.as_deref());
            Ok(resources.with_fields(fields).with_lists(lists))
        }
    }

    pub(crate) fn insert_pictures(
        &mut self,
        pictures: &[Picture<'_>],
        boundary: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        if pictures.is_empty() || self.mode == Mode::Output {
            return None;
        }
        let (mut package, staging) = match self.picture_package() {
            Ok(package) => package,
            Err(notice) => return Some(notice),
        };
        let mut figures = Vec::new();
        let mut sizes = Vec::new();
        let mut notice = None;
        for picture in pictures {
            match picture.import(&mut package) {
                Ok((alt, path)) => {
                    figures.push(format!("![{alt}]({path})"));
                    sizes.push(picture_size(&package, &path));
                }
                Err(error) => {
                    notice.get_or_insert_with(|| error.message(Some(picture)));
                }
            }
        }
        if !figures.is_empty() && self.is_slides() {
            self.show_pictures_of(package, staging, cx);
            self.add_pictures(figures, window, cx);
            return notice;
        }
        if !figures.is_empty() {
            let document = &self.syntax.document;
            let selection = self.editor.read(cx).selections()[0];
            let in_line = boundary
                .is_none()
                .then(|| line_picture_edit(document, selection.range(), &figures, &sizes));
            let edit = in_line.flatten();
            let Some((range, source)) =
                edit.or_else(|| figure_edit(document, selection, boundary, &figures))
            else {
                return Some(tr("image-block-needed"));
            };
            self.show_pictures_of(package, staging, cx);
            self.editor.update(cx, |editor, cx| {
                editor.replace_match(range, &source, window, cx);
            });
        }
        notice
    }

    /// The package that holds this document's pictures, which a new document
    /// gets here, or why there is none.
    fn picture_package(&self) -> Result<(Folio, Option<Arc<StagedFolio>>), SharedString> {
        let mut staging = self.staged_folio.clone();
        let package = if let Some(location) = &self.location {
            let Some(path) = location.package_path() else {
                return Err(tr("image-needs-package"));
            };
            Folio::open(path)
        } else if let Some(staging) = &staging {
            Folio::open(&staging.path())
        } else {
            StagedFolio::new(self.recovery_directory()).map(|(created, package)| {
                staging = Some(Arc::new(created));
                package
            })
        };
        match package {
            Ok(package) => Ok((package, staging)),
            Err(error) => Err(ImportError::Storage(error).message(None)),
        }
    }

    fn show_pictures_of(
        &mut self,
        package: Folio,
        staging: Option<Arc<StagedFolio>>,
        cx: &mut Context<Self>,
    ) {
        self.staged_folio = staging;
        self.editor.update(cx, |editor, cx| {
            let fields = editor.package_fields().cloned();
            editor.set_resources(
                Some(Rc::new(DocumentResources::of(package).with_fields(fields))),
                cx,
            );
        });
    }

    /// Paste text from another app with its pictures. Those that cannot be
    /// stored leave their description, and the notice tells why.
    pub(crate) fn paste_with_pictures(
        &mut self,
        paste: &FolioPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        if self.mode == Mode::Output || !paste.is_current(self.editor.read(cx)) {
            return None;
        }
        let mut assets = HashMap::new();
        let mut notice = None;
        match self.picture_package() {
            Ok((mut package, staging)) => {
                for (index, bytes) in clipboard::picture_bytes(paste.pictures())
                    .into_iter()
                    .enumerate()
                {
                    let stored = bytes
                        .ok_or(ImportError::Unsupported)
                        .and_then(|bytes| Picture::Pasted(&bytes).import(&mut package));
                    match stored {
                        Ok((_, path)) => {
                            assets.insert(folio_format::clipboard::picture_name(index), path);
                        }
                        Err(error) => {
                            notice.get_or_insert_with(|| error.message(None));
                        }
                    }
                }
                if !assets.is_empty() {
                    self.show_pictures_of(package, staging, cx);
                }
            }
            Err(reason) => notice = Some(reason),
        }
        self.editor.update(cx, |editor, cx| {
            editor.finish_folio_paste(paste, HashSet::new(), &assets, window, cx);
        });
        notice
    }
}

/// The picture that is selected in a document, in the Format panel.
impl DocumentView {
    fn picture_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &mut TextField {
        let new = || {
            let write = |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                view.run_picture_tool(PictureTool::Alt, window, cx);
            };
            TextField::new(window, cx, write)
        };
        self.picture_alt.get_or_insert_with(new)
    }

    pub(crate) fn picture_panel(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = self.editor.read(cx);
        let is_cropping = editor.is_cropping();
        let Some(alt) = editor.selected_picture_alt() else {
            self.picture_alt = None;
            return tools::nothing(tr("picture-none"), p, cx).into_any_element();
        };
        let field = self.picture_field(window, cx);
        field.show(alt, window, cx);
        let field = self.picture_alt.as_ref().expect("it is there now");
        let picture = tools::picture(field, is_cropping, p, cx, Self::run_picture_tool);
        tools::panel().child(picture).into_any_element()
    }

    pub(crate) fn run_picture_tool(
        &mut self,
        tool: PictureTool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let alt = match tool {
            PictureTool::Alt => match self.picture_alt.as_mut().and_then(|field| field.take(cx)) {
                Some(alt) => Some(alt),
                None => return,
            },
            _ => None,
        };
        self.editor.update(cx, |editor, cx| {
            match tool {
                PictureTool::Crop => editor.crop_picture(cx),
                PictureTool::ResetSize => editor.reset_picture(window, cx),
                PictureTool::Alt => {
                    return editor.set_picture_alt(&alt.unwrap_or_default(), window, cx);
                }
            }
            editor.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    /// Goes to the words that say what the selected picture shows.
    pub(crate) fn write_picture_alt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).has_selected_picture() {
            let field = self.picture_field(window, cx);
            let focus = field.input.focus_handle(cx);
            focus.focus(window, cx);
        }
    }
}

impl Workspace {
    pub(crate) fn paste_folio_text(
        &mut self,
        tab: EntityId,
        paste: &FolioPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !paste.pictures().is_empty() {
            return self.change_pictures(tab, window, cx, |view, window, cx| {
                view.paste_with_pictures(paste, window, cx)
            });
        }
        let Some(tab) = self.tabs.get(tab).cloned() else {
            return;
        };
        let view = tab.read(cx);
        let editor = view.editor.clone();
        let Some(root) = view.folio_path() else {
            return;
        };
        if !paste.is_current(editor.read(cx)) {
            return;
        }
        let current = view.document_file();
        let open = self.output_sources(view, cx);
        let result = (|| -> io::Result<_> {
            let mut destination = Folio::open(&root)?;
            let mut labels = HashSet::new();
            for entry in destination.documents() {
                let file = entry.file();
                if current.as_deref() == Some(file) {
                    continue;
                }
                let text = if let Some(text) = open.open.get(file) {
                    std::borrow::Cow::Borrowed(text.as_str())
                } else {
                    std::borrow::Cow::Owned(destination.document_text(file)?)
                };
                labels.extend(
                    folio_format::parse(&text)
                        .labels()
                        .map(|(label, _)| label.to_owned()),
                );
            }
            let mut assets = HashMap::new();
            let mut transferred = false;
            if let Some(origin) = paste.origin().filter(|origin| *origin != root) {
                let paths = paste.assets();
                if !paths.is_empty() {
                    let source = Folio::open(origin)?;
                    assets = destination.copy_assets_from(&source, &paths)?;
                    transferred = true;
                }
            }
            Ok((labels, assets, transferred))
        })();
        let (labels, assets, transferred) = match result {
            Ok(result) => result,
            Err(error) => return self.file_error(&root, error, cx),
        };
        editor.update(cx, |editor, cx| {
            editor.finish_folio_paste(paste, labels, &assets, window, cx)
        });
        if transferred {
            self.sync_folio(&root, window, cx);
            self.reload_tracking_folio(&root, cx);
            self.refresh_explorer(true, cx);
        }
    }

    pub(crate) fn paste_assets(
        &mut self,
        tab: EntityId,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(image) = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        }) {
            self.import_pictures(tab, &[Picture::Clipboard(image)], None, window, cx);
            return;
        }
        let paths = ExternalPaths(
            item.entries()
                .iter()
                .filter_map(|entry| match entry {
                    ClipboardEntry::ExternalPaths(paths) => Some(paths.paths()),
                    _ => None,
                })
                .flatten()
                .cloned()
                .collect(),
        );
        if !paths.paths().is_empty() {
            self.receive_paths(tab, &paths, None, window, cx);
        }
    }

    pub(crate) fn receive_paths(
        &mut self,
        tab: EntityId,
        paths: &ExternalPaths,
        boundary: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut pictures = Vec::new();
        let mut documents = Vec::new();
        let mut unsupported = None;
        for path in paths.paths() {
            if is_picture_path(path) && path.is_file() {
                pictures.push(Picture::File(path));
            } else if Location::from_path(path.clone()).is_some()
                || is_import(path) && path.is_file()
            {
                documents.push(path.clone());
            } else {
                unsupported.get_or_insert(path);
            }
        }
        self.status = None;
        if !pictures.is_empty() {
            self.import_pictures(tab, &pictures, boundary, window, cx);
        }
        let notice = self.status.take();
        for path in documents {
            self.open_path(path, window, cx);
        }
        self.status = self.status.take().or(notice).or_else(|| {
            let path = unsupported?;
            let mut args = FluentArgs::new();
            args.set("path", path.to_string_lossy().into_owned());
            Some(tr_args("unsupported-drop", &args))
        });
        cx.notify();
    }

    pub(crate) fn choose_pictures(
        &mut self,
        replaces: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active_id() else {
            return;
        };
        let import = move |workspace: &mut Self,
                           pictures: &[Picture<'_>],
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            if replaces && let Some(tab) = workspace.tabs.get(tab) {
                tab.update(cx, |view, _| view.replace_picture());
            }
            workspace.import_pictures(tab, pictures, None, window, cx);
        };
        #[cfg(debug_assertions)]
        if let Some(path) = capture::picture() {
            import(self, &[Picture::File(&path)], window, cx);
            return;
        }
        let picker = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_title(tr("insert-picture"))
            .add_filter(tr("pictures-group"), IMAGE_EXTENSIONS)
            .pick_files();
        cx.spawn_in(window, async move |entity, cx| {
            if let Some(files) = picker.await {
                let pictures = files
                    .iter()
                    .map(|file| Picture::File(file.path()))
                    .collect::<Vec<_>>();
                let _ = cx.update(|window, cx| {
                    entity.update(cx, |workspace, cx| {
                        import(workspace, &pictures, window, cx);
                    })
                });
            }
        })
        .detach();
    }

    /// Files of any kind that a folio keeps, to use them later.
    pub(crate) fn choose_assets(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_title(tr("explorer-add-assets"))
            .pick_files();
        let root = root.to_owned();
        cx.spawn_in(window, async move |entity, cx| {
            if let Some(files) = picker.await {
                let paths: Vec<_> = files.iter().map(|file| file.path().to_owned()).collect();
                let _ = cx.update(|window, cx| {
                    entity.update(cx, |workspace, cx| {
                        workspace.add_assets(&root, &paths, window, cx);
                    })
                });
            }
        })
        .detach();
    }

    pub(crate) fn add_assets(
        &mut self,
        root: &Path,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut folio = match Folio::open(root) {
            Ok(folio) => folio,
            Err(error) => return self.file_error(root, error, cx),
        };
        let mut failed = None;
        for path in paths {
            if let Err(error) = store_file(&mut folio, path) {
                failed.get_or_insert((path, error));
            }
        }
        self.show_assets(root, &folio, window, cx);
        self.reload_tracking_folio(root, cx);
        if let Some((path, error)) = failed {
            self.file_error(path, error, cx);
        }
    }

    /// Stores pictures in the folio of some sheets, and puts them on the cells.
    pub(crate) fn pictures_on_cells(
        &mut self,
        id: EntityId,
        pictures: &[Picture<'_>],
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book(id) else {
            return;
        };
        let (root, view) = (book.root().to_owned(), book.view.clone());
        let mut package = match Folio::open(&root) {
            Ok(package) => package,
            Err(error) => return self.file_error(&root, error, cx),
        };
        let mut stored = Vec::new();
        self.status = None;
        for picture in pictures {
            match picture.import(&mut package) {
                Ok((alt, path)) => {
                    let size = picture_size(&package, &path);
                    stored.push((format!("![{alt}]({path})"), size));
                }
                Err(error) => self.status = Some(error.message(Some(picture))),
            }
        }
        let resources = Rc::new(DocumentResources::of(package));
        view.update(cx, |view, cx| {
            view.set_resources(resources, cx);
            if !stored.is_empty() {
                view.put_pictures(stored, at, window, cx);
            }
        });
        cx.notify();
    }

    pub(crate) fn choose_pictures_for_cells(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_title(tr("insert-picture"))
            .add_filter(tr("pictures-group"), IMAGE_EXTENSIONS)
            .pick_files();
        cx.spawn_in(window, async move |entity, cx| {
            if let Some(files) = picker.await {
                let pictures = files.iter().map(|file| Picture::File(file.path()));
                let pictures: Vec<_> = pictures.collect();
                let _ = cx.update(|window, cx| {
                    entity.update(cx, |workspace, cx| {
                        workspace.pictures_on_cells(id, &pictures, None, window, cx);
                    })
                });
            }
        })
        .detach();
    }

    pub(crate) fn paste_picture_on_cells(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = cx.read_from_clipboard();
        let entries = item.iter().flat_map(|item| item.entries());
        let image = entries.into_iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        if let Some(image) = image {
            self.pictures_on_cells(id, &[Picture::Clipboard(&image)], None, window, cx);
        }
    }

    fn import_pictures(
        &mut self,
        tab: EntityId,
        pictures: &[Picture<'_>],
        boundary: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_pictures(tab, window, cx, |view, window, cx| {
            view.insert_pictures(pictures, boundary, window, cx)
        });
    }

    fn change_pictures(
        &mut self,
        tab: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(
            &mut DocumentView,
            &mut Window,
            &mut Context<DocumentView>,
        ) -> Option<SharedString>,
    ) {
        if let Some(tab) = self.tabs.get(tab) {
            self.status = tab.update(cx, |view, cx| change(view, window, cx));
            if let Some(root) = tab.read(cx).folio_path() {
                self.sync_folio(&root, window, cx);
                self.reload_tracking_folio(&root, cx);
                self.refresh_explorer(true, cx);
            }
            cx.notify();
        }
    }
}

fn reserved(stem: &str) -> bool {
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|number| {
                matches!(
                    number,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

fn picture_size(package: &Folio, path: &str) -> (u32, u32) {
    let size = package.asset(path).ok().and_then(|bytes| {
        let reader = image::ImageReader::new(Cursor::new(bytes));
        reader.with_guessed_format().ok()?.into_dimensions().ok()
    });
    size.unwrap_or((320, 240))
}

/// In a header, a footer or a text box, and in a cell, pictures stand among the words, and are
/// no larger than a logo or a picture in a table usually is. None anywhere else.
fn line_picture_edit(
    document: &Document,
    range: Range<usize>,
    pictures: &[String],
    sizes: &[(u32, u32)],
) -> Option<(Range<usize>, String)> {
    let source = document.source();
    let in_cell = document.block_at(range.start).is_some_and(|block| {
        let mut nodes = block.descendants();
        nodes.any(|node| {
            matches!(node.kind(), Kind::Cell | Kind::HeaderCell)
                && node.span().start <= range.start
                && range.end <= node.span().end
        })
    });
    let start = source[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let mut above = document
        .blocks()
        .take_while(|block| block.span().start <= start);
    let is_empty =
        |node: &folio_format::Node<'_>| node.kind() == Kind::Blank && node.text().starts_with("  ");
    let holder = above
        .by_ref()
        .filter(|block| !is_empty(block))
        .last()
        .filter(|block| block.is_apart());
    let is_head = holder.is_some_and(|holder| holder.span().start == start);
    let is_held = holder.is_some() && (is_head || source[start..].starts_with("  "));
    let most = match (in_cell, is_held) {
        (true, _) => (4., 3.),
        (_, true) => (6., 1.5),
        _ => return None,
    };
    let end = source[range.end..]
        .find('\n')
        .map_or(source.len(), |at| range.end + at);
    let is_alone = !in_cell
        && pictures.len() == 1
        && (is_head || blank(&source[start..range.start]) && blank(&source[range.end..end]));
    let written = pictures
        .iter()
        .zip(sizes)
        .map(|(picture, &(width, height))| {
            let (width, height) = (width.max(1) as f32, height.max(1) as f32);
            // As large as on a screen, if there is room.
            let part = (2.54 / 96_f32).min(most.0 / width).min(most.1 / height);
            let [width, height] =
                [width, height].map(|side| (side * part * 10.).round().max(1.) / 10.);
            let space = if is_alone { " " } else { "" };
            format!("{picture}{space}{{box={width}x{height}}}")
        });
    let written = written.collect::<Vec<_>>().join(" ");
    let (range, written) = match is_head {
        true => (end..end, format!("\n  {written}")),
        false => (range, written),
    };
    let mut candidate = source.to_owned();
    candidate.replace_range(range.clone(), &written);
    let candidate = folio_format::parse(&candidate);
    let count = |document: &Document| {
        let nodes = document.blocks().flat_map(|block| {
            let pictures = block.descendants();
            pictures.filter(|node| matches!(node.kind(), Kind::Picture | Kind::Figure))
        });
        nodes.count()
    };
    let removed = document
        .blocks()
        .flat_map(|block| block.descendants())
        .filter(|node| {
            matches!(node.kind(), Kind::Picture | Kind::Figure)
                && range.start <= node.span().start
                && node.span().end <= range.end
        });
    let is_there = count(&candidate) + removed.count() == count(document) + pictures.len();
    is_there.then_some((range, written))
}

/// The range is in the editor's LF-normalized source. The editor transaction
/// preserves the document's encoding and original selection for undo.
fn figure_edit(
    document: &Document,
    selection: Selection,
    boundary: Option<usize>,
    figures: &[String],
) -> Option<(Range<usize>, String)> {
    let source = document.source();
    let range = if let Some(at) = boundary {
        at..at
    } else if selection.anchor != selection.head {
        selection.range()
    } else {
        let at = selection.head;
        let end = document
            .block_at(at)
            .filter(|node| node.kind() != Kind::Blank)
            .map_or(at, |node| {
                let end = node.span().end;
                end - usize::from(source.as_bytes()[end - 1] == b'\n')
            });
        end..end
    };
    let left = &source[..range.start];
    let right = &source[range.end..];
    let prefix = if left.is_empty() {
        ""
    } else if let Some(before) = left.strip_suffix('\n') {
        if blank(before.rsplit('\n').next().unwrap()) {
            ""
        } else {
            "\n"
        }
    } else if blank(left.rsplit('\n').next().unwrap()) {
        "\n"
    } else {
        "\n\n"
    };
    let suffix = if right.is_empty() {
        ""
    } else if let Some((line, after)) = right.split_once('\n')
        && blank(line)
    {
        if blank(after.split('\n').next().unwrap()) {
            ""
        } else {
            "\n"
        }
    } else {
        "\n\n"
    };
    let replacement = format!("{prefix}{}{suffix}", figures.join("\n\n"));
    // At some source selections (for example inside a fence), the surrounding
    // syntax would absorb the pasted markup instead of creating a root figure.
    let mut candidate = source.to_owned();
    candidate.replace_range(range.clone(), &replacement);
    let candidate = folio_format::parse(&candidate);
    let mut at = range.start + prefix.len();
    for figure in figures {
        let block = candidate.block_at(at)?;
        if block.kind() != Kind::Figure || block.span().start != at {
            return None;
        }
        at += figure.len() + 2;
    }
    Some((range, replacement))
}

fn blank(line: &str) -> bool {
    line.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

#[cfg(test)]
pub(crate) mod tests;
