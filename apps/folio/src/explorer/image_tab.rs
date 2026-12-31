use std::{io, path::Path, sync::Arc};

use fluent_bundle::FluentArgs;
use folio_editor::Selection;
use folio_format::{Document, Kind, Node, Resources, parse};
use folio_package::Folio;
use gpui_kit::{prelude::*, *};
use image::ImageEncoder as _;

use crate::{
    chrome::{ButtonLabel, button},
    commands::Command,
    documents::{Location, Mode, path_name},
    l10n::{tr, tr_args},
    metrics,
    palette::Palette,
    tabs::TabId,
    workspace::Workspace,
};

pub(crate) struct ImageTab {
    pub path: String,
    image: Arc<RenderImage>,
    size: u64,
    zoom: Option<f32>,
    scroll: ScrollHandle,
    uses: Vec<ImageUse>,
}

struct ImageUse {
    part: String,
    ordinal: usize,
    label: SharedString,
}

impl ImageTab {
    pub fn title(&self) -> SharedString {
        path_name(Path::new(&self.path))
    }

    /// How large it is now, in pixels of the screen for each of its own.
    fn size_now(&self, scale: f32) -> f32 {
        let available = self.scroll.bounds().size;
        let size = self.image.size(0);
        let fit = ((f32::from(available.width) - 48.) * scale / u32::from(size.width) as f32)
            .min((f32::from(available.height) - 48.) * scale / u32::from(size.height) as f32)
            .clamp(0.01, 1.);
        self.zoom.unwrap_or(fit)
    }

    pub fn zoom(&mut self, command: Command, scale: f32) {
        let zoom = self.size_now(scale);
        self.zoom = Some(match command {
            Command::ZoomIn => (zoom * 1.25).min(4.),
            Command::ZoomOut => (zoom / 1.25).max(0.01),
            _ => 1.,
        });
    }

    /// So many times larger, with what is at a place left there.
    fn pinch(&mut self, by: f32, at: Point<Pixels>, scale: f32) {
        let before = self.size_now(scale);
        let zoom = (before * by).clamp(0.01, 4.);
        self.zoom = Some(zoom);
        let at = at - self.scroll.bounds().origin - point(metrics::S24, metrics::S24);
        let offset = self.scroll.offset();
        self.scroll
            .set_offset(at - (at - offset).map(|side| side * (zoom / before)));
    }

    fn clipboard_item(&self) -> image::ImageResult<ClipboardItem> {
        let size = self.image.size(0);
        let mut pixels = self
            .image
            .as_bytes(0)
            .expect("image tab has a frame")
            .to_vec();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(
            &pixels,
            u32::from(size.width),
            u32::from(size.height),
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(ClipboardItem::from(Image::from_bytes(
            ImageFormat::Png,
            png,
        )))
    }
}

fn figures<'a>(document: &'a Document, path: &'a str) -> impl Iterator<Item = Node<'a>> {
    document
        .blocks()
        .flat_map(|node| std::iter::once(node).chain(node.descendants()))
        .filter(move |node| {
            node.kind() == Kind::Figure
                && node
                    .children()
                    .any(|child| child.kind() == Kind::Target && child.text() == path)
        })
}

fn image_uses(document: &Document, file: &str, name: &str, path: &str) -> Vec<ImageUse> {
    figures(document, path)
        .enumerate()
        .map(|(ordinal, figure)| {
            let line = document.source().as_bytes()[..figure.span().start]
                .iter()
                .filter(|&&byte| byte == b'\n')
                .count()
                + 1;
            let mut args = FluentArgs::new();
            args.set("part", name.to_owned());
            args.set("line", line);
            let location = tr_args("image-use-location", &args);
            let label = if let Some(alt) = figure
                .children()
                .find(|child| child.kind() == Kind::Alt && !child.text().is_empty())
            {
                args.set("alt", alt.text().to_owned());
                args.set("location", location.to_string());
                tr_args("image-use-caption", &args)
            } else {
                location
            };
            ImageUse {
                part: file.to_owned(),
                ordinal,
                label,
            }
        })
        .collect()
}

fn part_location(root: &Path, part: &str) -> Location {
    Location::folio_document(root.to_owned(), part)
}

fn decode(bytes: Vec<u8>, path: &str, cx: &App) -> io::Result<Option<Arc<RenderImage>>> {
    if Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        return Image::from_bytes(ImageFormat::Svg, bytes)
            .to_image_data(cx.svg_renderer())
            .map(Some)
            .map_err(io::Error::other);
    }
    let Ok(format) = image::guess_format(&bytes) else {
        return Ok(None);
    };
    use image::ImageDecoder as _;
    let mut decoder = image::ImageReader::with_format(io::Cursor::new(bytes), format)
        .into_decoder()
        .map_err(io::Error::other)?;
    let orientation = decoder.orientation().map_err(io::Error::other)?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    image.apply_orientation(orientation);
    let mut pixels = image.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Some(Arc::new(RenderImage::new([image::Frame::new(
        pixels,
    )]))))
}

fn open_asset_in_default_app(package: &Folio, path: &str, cx: &mut App) -> io::Result<()> {
    let copy = cx
        .global_mut::<super::asset_copies::AssetCopies>()
        .write(package, path)?;
    let url = url::Url::from_file_path(copy).map_err(|()| io::ErrorKind::InvalidInput)?;
    cx.open_url(url.as_str());
    Ok(())
}

impl Workspace {
    pub(crate) fn open_package_asset(
        &mut self,
        root: &Path,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result: io::Result<()> = (|| {
            let package = Folio::open(root)?;
            if !self.open_image_asset(root, &package, path, window, cx)? {
                open_asset_in_default_app(&package, path, cx)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.file_error(&root.join(path), error, cx);
        }
    }

    pub(crate) fn open_active_image_in_default_app(&mut self, cx: &mut Context<Self>) {
        let Some(TabId::Image(id, key)) = self.tabs.active_tab() else {
            return;
        };
        let Some(root) = self.tabs.get(id).unwrap().read(cx).folio_path() else {
            return;
        };
        let path = &self.tabs.image(key).unwrap().path;
        if let Err(error) =
            Folio::open(&root).and_then(|package| open_asset_in_default_app(&package, path, cx))
        {
            self.file_error(&root.join(path), error, cx);
        }
    }

    pub(crate) fn copy_active_image(&mut self, cx: &mut Context<Self>) {
        let Some(TabId::Image(_, key)) = self.tabs.active_tab() else {
            return;
        };
        let tab = self.tabs.image(key).unwrap();
        match tab.clipboard_item() {
            Ok(item) => cx.write_to_clipboard(item),
            Err(error) => {
                let path = Path::new(&tab.path).to_owned();
                self.file_error_detail(&path, error.to_string(), cx);
            }
        }
    }

    fn open_image_asset(
        &mut self,
        root: &Path,
        package: &Folio,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<bool> {
        if let Some(owner) = self.open_tab_at(root, cx)
            && let Some(tab) = self.tabs.image_tab(owner, path)
        {
            self.activate_tab(tab, window, cx);
            return Ok(true);
        }
        let bytes = package.asset(path)?;
        let size = bytes.len() as u64;
        let Some(image) = decode(bytes, path, cx)? else {
            return Ok(false);
        };
        let Some(owner) = self.open_folio_primary(root, window, cx) else {
            return Ok(true);
        };
        let uses = package
            .documents()
            .iter()
            .flat_map(|entry| {
                let part = entry.file();
                package
                    .document_text(part)
                    .ok()
                    .map_or_else(Vec::new, |source| {
                        image_uses(&parse(&source), part, entry.name(), path)
                    })
            })
            .collect();
        let tab = self.tabs.open_image(
            owner,
            ImageTab {
                path: path.into(),
                image,
                size,
                zoom: None,
                scroll: ScrollHandle::new(),
                uses,
            },
        );
        self.activate_tab(tab, window, cx);
        Ok(true)
    }

    fn jump_to_image_use(
        &mut self,
        root: &Path,
        part: &str,
        asset: &str,
        ordinal: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.load_document(part_location(root, part), window, cx) else {
            return;
        };
        let view = self.tabs.get(id).unwrap().read(cx);
        let span = figures(&view.syntax.document, asset)
            .nth(ordinal)
            .map(|figure| figure.span());
        if let Some(span) = span {
            self.jump_to_tab(
                id,
                Mode::RichText,
                Selection {
                    anchor: span.start,
                    head: span.end,
                },
                window,
                cx,
            );
            let editor = self.tabs.get(id).unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.select_figure_at(span.start, window, cx)
            });
        }
    }

    pub(crate) fn render_image(
        &self,
        id: EntityId,
        key: u64,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let tab = self.tabs.image(key).expect("image tab");
        let owner = self.tabs.get(id).unwrap().read(cx);
        let Some(root) = owner.location.as_ref().and_then(Location::package_path) else {
            return div().into_any_element();
        };
        let uses = tab
            .uses
            .iter()
            .filter(|usage| {
                self.open_location(&part_location(root, &usage.part), cx)
                    .is_none()
            })
            .map(|usage| (usage.part.clone(), usage.ordinal, usage.label.clone()))
            .chain(
                self.tabs
                    .entries()
                    .iter()
                    .filter_map(|entity| {
                        let view = entity.read(cx);
                        let location = view.location.as_ref()?;
                        if location.package_path() != Some(root) {
                            return None;
                        }
                        let part = location.document_file().unwrap_or_default();
                        Some(image_uses(
                            &view.syntax.document,
                            &part,
                            &view.title,
                            &tab.path,
                        ))
                    })
                    .flatten()
                    .map(|usage| (usage.part, usage.ordinal, usage.label)),
            )
            .collect::<Vec<_>>();
        let size = tab.image.size(0);
        let (width, height) = (u32::from(size.width), u32::from(size.height));
        let mut args = FluentArgs::new();
        args.set("width", width);
        args.set("height", height);
        let dimensions = tr_args("image-dimensions", &args);
        let mut picture = img(tab.image.clone()).object_fit(ObjectFit::Contain);
        if let Some(zoom) = tab.zoom {
            let zoom = zoom / window.scale_factor();
            picture = picture
                .w(px(width as f32 * zoom))
                .h(px(height as f32 * zoom));
        } else {
            picture = picture
                .size_full()
                .max_w(px(width as f32 / window.scale_factor()))
                .max_h(px(height as f32 / window.scale_factor()));
        }
        div()
            .id("image-view")
            .test_support()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(shell::interaction::zoom_gestures({
                let workspace = cx.weak_entity();
                move |by, at, window, cx| {
                    let scale = window.scale_factor();
                    let _ = workspace.update(cx, |workspace, cx| {
                        if let Some(image) = workspace.tabs.image_mut(key) {
                            image.pinch(by, at, scale);
                            cx.notify();
                        }
                    });
                }
            }))
            .child(
                div()
                    .id("image-desk")
                    .flex()
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .overflow_scroll()
                    .track_scroll(&tab.scroll)
                    .p(metrics::S24)
                    .cursor_pointer()
                    .on_click(cx.listener(move |workspace, _, _, cx| {
                        let image = workspace.tabs.image_mut(key).unwrap();
                        image.zoom = if image.zoom.is_none() { Some(1.) } else { None };
                        cx.notify();
                    }))
                    .child(picture.flex_shrink_0().mx_auto().my_auto()),
            )
            .child(
                div()
                    .id("image-footer")
                    .test_support()
                    .flex_shrink_0()
                    .max_h(metrics::IMAGE_DETAILS_MAX_HEIGHT)
                    .overflow_y_scroll()
                    .mx(metrics::S16)
                    .mb(metrics::S16)
                    .px(metrics::S16)
                    .py(metrics::S12)
                    .bg(p.paper)
                    .rounded(metrics::RADIUS_CARD)
                    .shadow_sm()
                    .border(metrics::SEPARATOR)
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .gap(metrics::S16)
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tab.title()),
                            )
                            .child(div().flex_shrink_0().text_color(p.muted).child(dimensions))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(p.muted)
                                    .child(super::byte_count(tab.size)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(metrics::S8)
                            .items_center()
                            .flex_wrap()
                            .mt(metrics::S8)
                            .child(div().text_color(p.muted).child(tr("image-used-in")))
                            .when(uses.is_empty(), |row| row.child(tr("image-unused")))
                            .children(uses.into_iter().enumerate().map(
                                |(index, (part, ordinal, label))| {
                                    let root = root.to_owned();
                                    let asset = tab.path.clone();
                                    button(("image-use", index), p, cx)
                                        .label_text(label, cx)
                                        .on_click(cx.listener(move |workspace, _, window, cx| {
                                            workspace.jump_to_image_use(
                                                &root, &part, &asset, ordinal, window, cx,
                                            );
                                        }))
                                },
                            )),
                    ),
            )
            .into_any_element()
    }
}
