//! Pictures of Word, Excel and PowerPoint that Folio cannot show, as PNG pictures.

use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Arc, LazyLock, Mutex},
};

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use resvg::{
    tiny_skia,
    usvg::{
        self, FontResolver,
        fontdb::{Database, ID},
    },
};

/// Pixels to the inch, as Word keeps its pictures.
const DENSITY: f32 = 220.;
/// The longest side of a drawing, in pixels. A small drawing is often shown larger than it says.
const LONGEST: std::ops::RangeInclusive<f32> = 768. ..=4096.;

/// A picture in WebP, BMP, TIFF, EMF or WMF. None if it cannot be read.
pub fn picture_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    if ooxml_metafile::is_metafile(bytes) {
        return page_in(bytes).or_else(|| drawing(bytes));
    }
    let reader = image::ImageReader::new(Cursor::new(bytes));
    let mut reader = reader.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8_192);
    limits.max_image_height = Some(8_192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    png(&reader.decode().ok()?)
}

fn png(image: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut png = Cursor::new(Vec::new());
    let encoder =
        PngEncoder::new_with_quality(&mut png, CompressionType::Best, FilterType::Adaptive);
    image.write_with_encoder(encoder).ok()?;
    Some(png.into_inner())
}

/// Office on a Mac keeps a pasted PDF whole in the comments of an EMF, beside a coarse bitmap of it.
fn page_in(emf: &[u8]) -> Option<Vec<u8>> {
    const COMMENT: u32 = 70;
    let number = |at: usize| {
        let bytes = emf.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let mut at = 0;
    loop {
        let size = number(at + 4)? as usize;
        let record = emf.get(at..at.checked_add(size.max(8))?)?;
        if number(at)? == COMMENT
            && record.get(12..16) == Some(b"GDIC")
            && let Some(start) = record.windows(5).position(|own| own == b"%PDF-")
        {
            let page = folio_print::pdf_page_picture(record[start..].to_vec(), DENSITY / 72.);
            let page = image::DynamicImage::from(page.ok()?);
            let is_grey =
                |pixel: &image::Rgb<u8>| pixel.0[0] == pixel.0[1] && pixel.0[1] == pixel.0[2];
            let colors = page.to_rgb8();
            return match colors.pixels().all(is_grey) {
                true => png(&page.to_luma8().into()),
                false => png(&colors.into()),
            };
        }
        at += size.max(8);
    }
}

/// Another font that has a letter. To find it every font is read, so it is looked for once.
fn with_letter(letter: char, tried: &[ID], fonts: &mut Arc<Database>) -> Option<ID> {
    static FOUND: LazyLock<Mutex<HashMap<(char, Vec<ID>), Option<ID>>>> =
        LazyLock::new(Mutex::default);
    let key = (letter, tried.to_vec());
    let mut found = FOUND.lock().ok()?;
    *found
        .entry(key)
        .or_insert_with(|| FontResolver::default_fallback_selector()(letter, tried, fonts))
}

fn drawing(bytes: &[u8]) -> Option<Vec<u8>> {
    let drawing = ooxml_metafile::to_svg(bytes).ok()?;
    let mut options = usvg::Options::default();
    if drawing.markup.contains("<text") {
        // Reading all of them takes a second, and a file can have hundreds of drawings.
        static FONTS: LazyLock<Arc<Database>> = LazyLock::new(|| {
            let mut fonts = Database::new();
            fonts.load_system_fonts();
            Arc::new(fonts)
        });
        options.fontdb = FONTS.clone();
        options.font_resolver.select_fallback = Box::new(with_letter);
    }
    let tree = usvg::Tree::from_str(&drawing.markup, &options).ok()?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    let scale = (longest * DENSITY / 96.).clamp(*LONGEST.start(), *LONGEST.end()) / longest;
    let pixels = |length: f32| ((length * scale).round() as u32).max(1);
    let mut picture = tiny_skia::Pixmap::new(pixels(size.width()), pixels(size.height()))?;
    let scale = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, scale, &mut picture.as_mut());
    picture.encode_png().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_pasted_on_a_mac_is_drawn_from_its_pdf() {
        let content = "1 0 0 rg 0 50 100 50 re f";
        let pdf = format!(
            "%PDF-1.3\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n\
             2 0 obj\n<</Type/Pages/Kids[3 0 R]/Count 1>>\nendobj\n\
             3 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Contents 4 0 R>>\nendobj\n\
             4 0 obj\n<</Length {}>>\nstream\n{content}\nendstream\nendobj\n\
             trailer\n<</Root 1 0 R>>\n%%EOF\n",
            content.len()
        );
        let mut emf = vec![0; 88];
        emf[0] = 1;
        emf[4] = 88;
        emf[40..44].copy_from_slice(b" EMF");
        for size in [70, pdf.len() as u32 + 16, pdf.len() as u32 + 4] {
            emf.extend(size.to_le_bytes());
        }
        emf.extend(b"GDIC");
        emf.extend(pdf.bytes());
        let picture = image::load_from_memory(&picture_to_png(&emf).unwrap()).unwrap();
        let picture = picture.to_rgb8();
        assert_eq!(picture.dimensions(), (305, 305));
        assert_eq!(picture.get_pixel(150, 50).0, [255, 0, 0]);
        assert_eq!(picture.get_pixel(150, 250).0, [255; 3]);
        emf.truncate(emf.len() / 2);
        assert_eq!(picture_to_png(&emf), None);
    }
}
