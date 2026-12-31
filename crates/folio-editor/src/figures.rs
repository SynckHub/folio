use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use folio_format::{Crop, Resources};
use gpui_kit::RenderImage;
use image::Frame;

#[derive(Default)]
pub(crate) struct Figures {
    pub resources: Option<Rc<dyn Resources>>,
    cache: RefCell<HashMap<(String, Crop), Option<Arc<RenderImage>>>>,
}

impl Figures {
    pub fn image(&self, path: &str, crop: Crop) -> Option<Arc<RenderImage>> {
        self.cache
            .borrow_mut()
            .entry((path.to_owned(), crop))
            .or_insert_with(|| {
                let bytes = self.resources.as_ref()?.asset(path).ok()?;
                let mut pixels = image::load_from_memory(&bytes).ok()?.into_rgba8();
                if !crop.is_none() {
                    let ((x, y), (width, height)) = crop.pixels(pixels.width(), pixels.height());
                    pixels = image::imageops::crop_imm(&pixels, x, y, width, height).to_image();
                }
                for pixel in pixels.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
                Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor};

    struct Asset(Vec<u8>);

    impl Resources for Asset {
        fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
            if path == "assets/figure" {
                Ok(self.0.clone())
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        }
    }

    #[test]
    fn rich_text_decodes_supported_asset_formats() {
        use image::ImageFormat::{Gif, Jpeg, Png, WebP};
        for format in [Png, Jpeg, Gif, WebP] {
            let pixels = image::RgbImage::from_pixel(8, 8, image::Rgb([64, 128, 192]));
            let mut encoded = Cursor::new(Vec::new());
            pixels.write_to(&mut encoded, format).unwrap();
            let figures = Figures {
                resources: Some(Rc::new(Asset(encoded.into_inner()))),
                ..Default::default()
            };
            assert!(
                figures.image("assets/figure", Crop::default()).is_some(),
                "{format:?}"
            );
            assert!(figures.image("assets/missing", Crop::default()).is_none());
        }
    }
}
