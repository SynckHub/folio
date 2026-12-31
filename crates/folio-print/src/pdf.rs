use std::{
    collections::{HashMap, hash_map::Entry},
    ops::Range,
    sync::Arc,
};

use hayro::{
    RenderCache, RenderSettings,
    hayro_interpret::{InterpreterSettings, TransformExt},
    hayro_syntax::{Pdf, page::Page},
    kurbo::Affine,
    vello_cpu::{
        Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit,
        color::{AlphaColor, Srgb, palette::css},
    },
};
use krilla::{
    Document,
    action::LinkAction,
    annotation::{LinkAnnotation, Target},
    color::rgb,
    destination::XyzDestination,
    geom::{PathBuilder, Point, Rect, Size, Transform},
    metadata::Metadata,
    num::NormalizedF32,
    page::PageSettings,
    paint::{
        Fill, FillRule, LineCap, LineJoin, LinearGradient, Paint, RadialGradient, SpreadMethod,
        Stop, Stroke, StrokeDash,
    },
    surface::Surface,
    text::{Font, GlyphId, KrillaGlyph, Tag},
};
use parley::PositionedLayoutItem;

use crate::{
    PrintError, PrintLayout,
    pagination::{Content, INK, Item, MUTED, PageKind, Pen},
    projection::Link,
    shape::Shaped,
};

pub(crate) const LINK: [u8; 3] = [29, 77, 146];
const FORMULA_ERROR: [u8; 3] = [255, 219, 217];
const HIGHLIGHT: [u8; 3] = [255, 239, 154];
const PALE: [u8; 3] = [135, 141, 150];
const WATERMARK: [u8; 3] = [226, 228, 232];
const MAX_RASTER_PIXELS: u32 = 64_000_000;

pub(crate) fn write(layout: &PrintLayout) -> Result<Vec<u8>, PrintError> {
    write_pages(layout, 0..layout.pages.len())
}

/// A PDF of some of the pages. Links lead nowhere when it lacks their page.
fn write_pages(layout: &PrintLayout, range: Range<usize>) -> Result<Vec<u8>, PrintError> {
    let mut pdf = titled(layout);
    add_pages(&mut pdf, 0, layout, range)?;
    finish(pdf)
}

/// One PDF of several layouts, one after the other.
pub(crate) fn write_all(layouts: &[PrintLayout]) -> Result<Vec<u8>, PrintError> {
    let mut pdf = layouts.first().map_or_else(Document::new, titled);
    let mut before = 0;
    for layout in layouts {
        add_pages(&mut pdf, before, layout, 0..layout.pages.len())?;
        before += layout.pages.len();
    }
    finish(pdf)
}

fn titled(layout: &PrintLayout) -> Document {
    let mut pdf = Document::new();
    let mut metadata = Metadata::new();
    if let Some(title) = &layout.title {
        metadata = metadata.title(title.clone());
    }
    if let Some(language) = &layout.language {
        metadata = metadata.language(language.clone());
    }
    pdf.set_metadata(metadata);
    pdf
}

fn finish(pdf: Document) -> Result<Vec<u8>, PrintError> {
    pdf.finish()
        .map_err(|error| PrintError::PdfExport(format!("{error:?}")))
}

/// Adds pages after the `before` that are there.
fn add_pages(
    pdf: &mut Document,
    before: usize,
    layout: &PrintLayout,
    range: Range<usize>,
) -> Result<(), PrintError> {
    let anchors = layout
        .pages
        .get(range.clone())
        .unwrap_or_default()
        .iter()
        .enumerate()
        .flat_map(|(page, content)| {
            content
                .anchors
                .iter()
                .map(move |&(block, x, y)| (block, (before + page, Point::from_xy(x, y))))
        })
        .collect();
    let mut painter = Painter {
        fonts: HashMap::new(),
        links: &layout.links,
        anchors,
        annotations: Vec::new(),
    };
    for index in range {
        let page = &layout.pages[index];
        let (width, height) = layout.page_size(index);
        let size = Size::from_wh(width, height).unwrap();
        let mut output = pdf.start_page_with(PageSettings::new(size));
        let mut surface = output.surface();
        if let Some((scale, text)) = &layout.watermark
            && !matches!(page.kind, PageKind::Empty | PageKind::Inserted)
        {
            // Centred, rising along the page's diagonal, behind the text.
            let angle = -height.atan2(width).to_degrees();
            surface.push_transform(&Transform::from_translate(width / 2., height / 2.));
            surface.push_transform(&Transform::from_rotate(angle));
            painter.line(
                &mut surface,
                text,
                0,
                Placement {
                    x: -text.layout.full_width() * scale / 2.,
                    y: -text.layout.height() * scale / 2.,
                    scale: *scale,
                    color: WATERMARK,
                },
            )?;
            surface.pop();
            surface.pop();
        }
        for item in &page.items {
            painter.item(&mut surface, item)?;
        }
        for number in layout.numbers.get(index).into_iter().flatten() {
            let placement = Placement {
                x: number.x,
                y: number.y,
                scale: 1.,
                color: if layout.black_numbers { INK } else { PALE },
            };
            painter.line(&mut surface, &number.text, 0, placement)?;
        }
        // Headers and footers stand in the middle of the margin.
        let setup = page.setup;
        let centres = [setup.top / 2., height - setup.bottom / 2.];
        for (parts, centre) in layout.running[index].iter().zip(centres) {
            for (x, text) in parts {
                let mut y = centre - text.layout.height() / 2.;
                for (line, geometry) in text.lines.iter().enumerate() {
                    let placement = Placement {
                        x: setup.left + x,
                        y,
                        scale: 1.,
                        color: MUTED,
                    };
                    painter.line(&mut surface, text, line, placement)?;
                    y += geometry.bounds.height;
                }
            }
        }
        surface.finish();
        for annotation in painter.annotations.drain(..) {
            output.add_annotation(annotation.into());
        }
        output.finish();
    }
    Ok(())
}

/// Draws one page without writing the rest, so a preview can follow typing.
pub(crate) fn rasterize(
    layout: &PrintLayout,
    index: usize,
    scale: f32,
) -> Result<image::RgbaImage, PrintError> {
    rasterize_on(layout, index, scale, css::WHITE)
}

/// A quarter turn is an exact one. Sides that are nearly upright are drawn with gaps.
fn turned(degrees: f32, (x, y): (f32, f32)) -> Transform {
    let exact = |part: f32| if part.abs() < 1e-6 { 0. } else { part };
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (sin, cos) = (exact(sin), exact(cos));
    let (left, top) = (x - cos * x + sin * y, y - sin * x - cos * y);
    Transform::from_row(cos, sin, -sin, cos, left, top)
}

/// Clear where nothing is painted.
pub(crate) fn rasterize_clear(
    layout: &PrintLayout,
    index: usize,
    scale: f32,
) -> Result<image::RgbaImage, PrintError> {
    let mut image = rasterize_on(layout, index, scale, css::TRANSPARENT)?;
    for pixel in image.pixels_mut() {
        // The colours have their opacity in them.
        let opacity = u16::from(pixel.0[3]);
        if opacity > 0 && opacity < 255 {
            for color in &mut pixel.0[..3] {
                *color = (u16::from(*color) * 255 / opacity).min(255) as u8;
            }
        }
    }
    Ok(image)
}

fn rasterize_on(
    layout: &PrintLayout,
    index: usize,
    scale: f32,
    ground: AlphaColor<Srgb>,
) -> Result<image::RgbaImage, PrintError> {
    if index >= layout.page_count() {
        return Err(PrintError::PageIndex(index));
    }
    let bytes = write_pages(layout, index..index + 1)?;
    let pdf =
        Pdf::new(Arc::new(bytes)).map_err(|error| PrintError::PdfOpen(format!("{error:?}")))?;
    rasterize_page(pdf_page(&pdf, 0)?, scale, ground)
}

fn rasterize_page(
    page: &Page<'_>,
    scale: f32,
    ground: AlphaColor<Srgb>,
) -> Result<image::RgbaImage, PrintError> {
    let (width, height) = page.render_dimensions();
    let (width, height) = (width * scale, height * scale);
    let sides = 1. ..f32::from(u16::MAX);
    if !sides.contains(&width)
        || !sides.contains(&height)
        || width as u32 * height as u32 > MAX_RASTER_PIXELS
    {
        return Err(PrintError::RasterScale(scale));
    }
    let (width, height) = (width as u16, height as u16);
    let mut context = RenderContext::new(width, height);
    hayro::render_into(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &mut context,
        Affine::scale(f64::from(scale)) * page.initial_transform(true).to_kurbo(),
    );
    context.flush();
    let mut pixmap = Pixmap::new(width, height);
    context.render_with(
        &mut pixmap,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(ground),
            ..Default::default()
        },
    );
    let pixels = pixmap
        .data()
        .iter()
        .flat_map(|pixel| pixel.to_u8_array())
        .collect();
    image::RgbaImage::from_raw(pixmap.width().into(), pixmap.height().into(), pixels)
        .ok_or(PrintError::RasterDimensions)
}

/// The first page of a PDF from elsewhere, on white, with this many pixels to a point.
pub fn pdf_page_picture(bytes: Vec<u8>, scale: f32) -> Result<image::RgbaImage, PrintError> {
    let pdf =
        Pdf::new(Arc::new(bytes)).map_err(|error| PrintError::PdfOpen(format!("{error:?}")))?;
    rasterize_page(pdf_page(&pdf, 0)?, scale, css::WHITE)
}

fn pdf_page(pdf: &Pdf, index: usize) -> Result<&Page<'_>, PrintError> {
    pdf.pages()
        .get(index)
        .ok_or(PrintError::MissingPage(index + 1))
}

type FontKey = (u64, u32, Vec<([u8; 4], u32)>);

struct Painter<'a> {
    fonts: HashMap<FontKey, Font>,
    links: &'a [Link],
    anchors: HashMap<usize, (usize, Point)>,
    annotations: Vec<LinkAnnotation>,
}

#[derive(Clone, Copy)]
struct Placement {
    x: f32,
    y: f32,
    scale: f32,
    color: [u8; 3],
}

impl Painter<'_> {
    fn item(&mut self, surface: &mut Surface<'_>, item: &Item) -> Result<(), PrintError> {
        match &item.content {
            Content::Text {
                paragraph,
                line,
                color,
            } => self.line(
                surface,
                paragraph,
                *line,
                Placement {
                    x: item.x,
                    y: item.y,
                    scale: item.scale,
                    color: *color,
                },
            ),
            Content::Image {
                image,
                width,
                height,
            } => {
                if let (Some(size), Some(image)) = (
                    Size::from_wh(width * item.scale, height * item.scale),
                    image.image(),
                ) {
                    surface.push_transform(&Transform::from_translate(item.x, item.y));
                    surface.draw_image(image, size);
                    surface.pop();
                }
                Ok(())
            }
            Content::Fill {
                color,
                width,
                height,
            } => {
                fill_rect(
                    surface,
                    *color,
                    item.x,
                    item.y,
                    width * item.scale,
                    height * item.scale,
                );
                Ok(())
            }
            Content::Shape {
                outline,
                fill,
                border,
            } => {
                let way = || outlined(outline, (item.x, item.y), item.scale);
                if let (Some(fill), Some(path)) = (fill, way().finish()) {
                    let bounds = room(outline, (item.x, item.y), item.scale);
                    surface.set_fill(Some(Fill {
                        paint: paint(fill, bounds),
                        ..Fill::default()
                    }));
                    let opacity = part(fill.opacity);
                    if opacity != NormalizedF32::ONE {
                        surface.push_opacity(opacity);
                    }
                    surface.draw_path(&path);
                    if opacity != NormalizedF32::ONE {
                        surface.pop();
                    }
                }
                if let Some(pen) = border {
                    stroke(surface, way(), pen.scaled(item.scale));
                }
                Ok(())
            }
            Content::Line { pen, to, heads } => {
                let to = (to.0 * item.scale, to.1 * item.scale);
                let pen = pen.scaled(item.scale);
                line(surface, pen, (item.x, item.y), to, *heads);
                Ok(())
            }
            Content::Turned(degrees) => {
                surface.push_transform(&turned(*degrees, (item.x, item.y)));
                Ok(())
            }
            Content::Mirrored(across, down) => {
                let part = |is_mirrored: bool| if is_mirrored { -1. } else { 1. };
                let (x, y) = (part(*across), part(*down));
                let (left, top) = (item.x * (1. - x), item.y * (1. - y));
                surface.push_transform(&Transform::from_row(x, 0., 0., y, left, top));
                Ok(())
            }
            Content::Cut(outline) => {
                match outlined(outline, (item.x, item.y), item.scale).finish() {
                    Some(path) => surface.push_clip_path(&path, &FillRule::NonZero),
                    // Every one of them has an end.
                    None => surface.push_transform(&Transform::identity()),
                }
                Ok(())
            }
            Content::Faded(opacity) => {
                surface.push_opacity(part(*opacity));
                Ok(())
            }
            Content::End => {
                surface.pop();
                Ok(())
            }
        }
    }

    fn destination(&self, index: usize) -> Option<Target> {
        Some(match &self.links[index] {
            Link::Block(block) => {
                let &(page, point) = self.anchors.get(block)?;
                Target::Destination(XyzDestination::new(page, point).into())
            }
            Link::Uri(uri) => Target::Action(LinkAction::new(uri.clone()).into()),
        })
    }

    fn line(
        &mut self,
        surface: &mut Surface<'_>,
        shape: &Shaped,
        index: usize,
        placement: Placement,
    ) -> Result<(), PrintError> {
        let line = shape.layout.get(index).unwrap();
        let metrics = line.metrics();
        let mut clusters = line
            .runs()
            .flat_map(|run| run.visual_clusters())
            .flat_map(|cluster| {
                let mut range = cluster.text_range();
                if cluster.is_ligature_start() {
                    let mut next = cluster.next_logical();
                    while let Some(part) = next.filter(|part| part.is_ligature_continuation()) {
                        range.end = part.text_range().end;
                        next = part.next_logical();
                    }
                }
                cluster.glyphs().map(move |_| range.clone())
            });
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let run = glyph_run.run();
            let source = run.font();
            let synthesis = run.synthesis();
            let settings = synthesis.variation_settings();
            let key = (
                source.data.id(),
                source.index,
                settings
                    .iter()
                    .map(|(tag, value)| (tag.to_be_bytes(), value.to_bits()))
                    .collect(),
            );
            let font = match self.fonts.entry(key) {
                Entry::Occupied(entry) => entry.get().clone(),
                Entry::Vacant(entry) => {
                    let (data, _) = source.data.clone().into_raw_parts();
                    let coords: Vec<_> = settings
                        .iter()
                        .map(|(tag, value)| (Tag::new(&tag.to_be_bytes()), *value))
                        .collect();
                    let font = Font::new_variable(data.into(), source.index, &coords)
                        .ok_or(PrintError::EmbedFont)?;
                    entry.insert(font).clone()
                }
            };
            let size = run.font_size();
            let mut glyphs = Vec::new();
            for glyph in glyph_run.glyphs() {
                let range = clusters.next().ok_or(PrintError::GlyphSource)?;
                glyphs.push(KrillaGlyph {
                    glyph_id: GlyphId::new(glyph.id),
                    text_range: range,
                    x_advance: glyph.advance / size,
                    x_offset: glyph.x / size,
                    y_offset: -glyph.y / size,
                    y_advance: 0.,
                    location: None,
                });
            }

            let Placement { x, y, scale, color } = placement;
            let brush = glyph_run.style().brush;
            let style = brush.style;
            let color = match style.look.color {
                Some(color) => color.rgb(),
                // On a dark slide the text is white, and a link too.
                None if style.link && color.iter().any(|part| *part < 200) => LINK,
                None => color,
            };
            let left = x + glyph_run.offset() * scale;
            let baseline = y + (glyph_run.baseline() - metrics.block_min_coord) * scale;
            let width = glyph_run.advance() * scale;
            let height = metrics.line_height * scale;
            if brush.error {
                fill_rect(surface, FORMULA_ERROR, left, y, width, height);
            } else if style.highlight {
                fill_rect(surface, HIGHLIGHT, left, y, width, height);
            } else if let Some(fill) = style.look.fill {
                fill_rect(surface, fill.rgb(), left, y, width, height);
            }
            fill(surface, color);
            surface.draw_glyphs(
                Point::from_xy(left, baseline),
                &glyphs,
                font,
                &shape.text,
                size * scale,
                false,
            );

            let font_metrics = run.font_metrics();
            if style.underline || style.link {
                fill_rect(
                    surface,
                    color,
                    left,
                    baseline - font_metrics.underline_offset * scale,
                    width,
                    font_metrics.underline_size * scale,
                );
            }
            if style.strike {
                fill_rect(
                    surface,
                    color,
                    left,
                    baseline - font_metrics.strikethrough_offset * scale,
                    width,
                    font_metrics.strikethrough_size * scale,
                );
            }
            if let Some(destination) = brush.link.and_then(|index| self.destination(index))
                && let Some(bounds) = Rect::from_xywh(left, y, width, height)
            {
                self.annotations
                    .push(LinkAnnotation::new(bounds, destination));
            }
        }
        if clusters.next().is_some() {
            return Err(PrintError::UnpaintedCluster);
        }
        Ok(())
    }
}

/// Where a form is: its left, top, right and bottom.
fn room(outline: &slide_format::Outline, (x, y): (f32, f32), scale: f32) -> [f32; 4] {
    use slide_format::Step;
    let steps = outline.steps.iter().flat_map(|step| match *step {
        Step::Line(to) => [to; 3],
        Step::Curve(a, b, to) => [a, b, to],
    });
    let all = std::iter::once(outline.start).chain(steps);
    let none = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    all.fold(none, |[left, top, right, bottom], at| {
        let (x, y) = (x + at.0 * scale, y + at.1 * scale);
        [left.min(x), top.min(y), right.max(x), bottom.max(y)]
    })
}

/// Its colour in a room, or how one colour goes into the other there.
fn paint(fill: &folio_format::Fill, [left, top, right, bottom]: [f32; 4]) -> Paint {
    let color = |[r, g, b]: [u8; 3]| rgb::Color::new(r, g, b);
    let Some((other, way)) = fill.fade else {
        return color(fill.color).into();
    };
    let stop = |offset, of| Stop {
        offset: part(offset),
        color: color(of).into(),
        opacity: NormalizedF32::ONE,
    };
    let stops = vec![stop(0., fill.color), stop(1., other)];
    let (x, y) = ((left + right) / 2., (top + bottom) / 2.);
    let (width, height) = (right - left, bottom - top);
    let (transform, spread_method) = (Transform::identity(), SpreadMethod::Pad);
    match way.angle() {
        Some(angle) => {
            let (down, across) = angle.to_radians().sin_cos();
            // The corners have the colours alone.
            let half = (width * across.abs() + height * down.abs()) / 2.;
            LinearGradient {
                x1: x - across * half,
                y1: y - down * half,
                x2: x + across * half,
                y2: y + down * half,
                transform,
                spread_method,
                stops,
                anti_alias: false,
            }
            .into()
        }
        None => RadialGradient {
            fx: x,
            fy: y,
            fr: 0.,
            cx: x,
            cy: y,
            cr: width.hypot(height) / 2.,
            transform,
            spread_method,
            stops,
            anti_alias: false,
        }
        .into(),
    }
}

fn fill(surface: &mut Surface<'_>, [r, g, b]: [u8; 3]) {
    surface.set_fill(Some(Fill {
        paint: rgb::Color::new(r, g, b).into(),
        ..Fill::default()
    }));
}

fn fill_rect(surface: &mut Surface<'_>, color: [u8; 3], x: f32, y: f32, width: f32, height: f32) {
    if let Some(rect) = Rect::from_xywh(x, y, width, height) {
        let mut path = PathBuilder::new();
        path.push_rect(rect);
        if let Some(path) = path.finish() {
            fill(surface, color);
            surface.draw_path(&path);
        }
    }
}

fn part(of_one: f32) -> NormalizedF32 {
    NormalizedF32::new(of_one).unwrap_or(NormalizedF32::ONE)
}

impl Pen {
    fn scaled(self, scale: f32) -> Self {
        Self {
            thickness: self.thickness * scale,
            ..self
        }
    }
}

fn stroke(surface: &mut Surface<'_>, path: PathBuilder, pen: Pen) {
    let Some(path) = path.finish() else { return };
    let [r, g, b] = pen.color;
    surface.set_fill(None);
    surface.set_stroke(Some(Stroke {
        paint: rgb::Color::new(r, g, b).into(),
        width: pen.thickness,
        miter_limit: 4.,
        line_cap: LineCap::Butt,
        line_join: LineJoin::Miter,
        opacity: NormalizedF32::ONE,
        dash: pen.dash.lengths(pen.thickness).map(|lengths| StrokeDash {
            array: lengths.to_vec(),
            offset: 0.,
        }),
    }));
    surface.draw_path(&path);
    surface.set_stroke(None);
}

fn outlined(outline: &slide_format::Outline, (x, y): (f32, f32), scale: f32) -> PathBuilder {
    use slide_format::Step;
    let at = |point: (f32, f32)| (x + point.0 * scale, y + point.1 * scale);
    let mut path = PathBuilder::new();
    let start = at(outline.start);
    path.move_to(start.0, start.1);
    for step in &outline.steps {
        match *step {
            Step::Line(to) => {
                let to = at(to);
                path.line_to(to.0, to.1);
            }
            Step::Curve(a, b, to) => {
                let (a, b, to) = (at(a), at(b), at(to));
                path.cubic_to(a.0, a.1, b.0, b.1, to.0, to.1);
            }
        }
    }
    if !outline.is_open {
        path.close();
    }
    path
}

/// A straight line, which ends where its heads begin.
fn line(
    surface: &mut Surface<'_>,
    pen: Pen,
    from: (f32, f32),
    by: (f32, f32),
    heads: (bool, bool),
) {
    let to = (from.0 + by.0, from.1 + by.1);
    let mut ends = [from, to];
    let (first, last) = (
        heads.0.then(|| crate::arrow_head(to, from, pen.thickness)),
        heads.1.then(|| crate::arrow_head(from, to, pen.thickness)),
    );
    for (end, head) in ends.iter_mut().zip([first, last]) {
        let Some([tip, left, right]) = head.flatten() else {
            continue;
        };
        *end = ((left.0 + right.0) / 2., (left.1 + right.1) / 2.);
        let mut path = PathBuilder::new();
        path.move_to(tip.0, tip.1);
        path.line_to(left.0, left.1);
        path.line_to(right.0, right.1);
        path.close();
        if let Some(path) = path.finish() {
            fill(surface, pen.color);
            surface.draw_path(&path);
        }
    }
    let mut path = PathBuilder::new();
    path.move_to(ends[0].0, ends[0].1);
    path.line_to(ends[1].0, ends[1].1);
    stroke(surface, path, pen);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;

    impl folio_format::Resources for Nothing {
        fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }

        fn fields(&self) -> Option<&folio_format::Fields> {
            None
        }
    }

    #[test]
    fn a_page_drawn_alone_is_the_page_of_the_whole_pdf() {
        let source = "# Sale {#sale}\n**Bold** ==mark== and [](#price).\n[page break]\n#. Price {#price}\n\n|= A |\n| 1 |\n";
        let layout = crate::layout(&folio_format::parse(source), &Nothing).unwrap();
        let pdf = Pdf::new(Arc::clone(layout.shared_pdf().unwrap())).unwrap();
        assert_eq!(layout.page_count(), 2);
        for index in 0..2 {
            let printed = rasterize_page(pdf_page(&pdf, index).unwrap(), 1.5, css::WHITE).unwrap();
            assert!(rasterize(&layout, index, 1.5).unwrap() == printed);
        }
    }
}
