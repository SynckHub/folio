//! The pictures of a folio. A slide is laid out again with each key that somebody presses, and
//! its photographs are large. So a layout only reads how large a picture is, its pixels are read
//! when it is drawn, and both only once.

use std::{
    collections::VecDeque,
    io::Cursor,
    sync::{Arc, LazyLock, Mutex, OnceLock},
};

use folio_format::{Crop, Resources};
use krilla::image::Image;

use crate::{AssetError, projection::unescape};

const POINTS_PER_PIXEL: f32 = 0.75;
/// How many bytes of files are kept for the next layout.
const MOST: usize = 256 << 20;

/// A picture, or the part of it that is shown.
#[derive(Clone, Debug)]
pub struct Picture(Arc<Part>);

#[derive(Debug)]
struct Part {
    bytes: Arc<Vec<u8>>,
    crop: Crop,
    size: (u32, u32),
    drawn: OnceLock<Option<Image>>,
}

impl Picture {
    fn new(bytes: Arc<Vec<u8>>, crop: Crop, (width, height): (u32, u32)) -> Self {
        let (_, size) = crop.pixels(width, height);
        Self(Arc::new(Part {
            bytes,
            crop,
            size,
            drawn: OnceLock::new(),
        }))
    }

    /// Its width and its height in points.
    pub(crate) fn size(&self) -> (f32, f32) {
        let (width, height) = self.0.size;
        (
            width as f32 * POINTS_PER_PIXEL,
            height as f32 * POINTS_PER_PIXEL,
        )
    }

    /// Its pixels, unless the file ends too early.
    pub(crate) fn image(&self) -> Option<Image> {
        let part = &self.0;
        let read = || {
            let pixels = image::load_from_memory(&part.bytes).ok()?.into_rgba8();
            let ((x, y), (width, height)) = part.crop.pixels(pixels.width(), pixels.height());
            let pixels = match part.crop.is_none() {
                true => pixels,
                // What is cut away is not in the file either.
                false => image::imageops::crop_imm(&pixels, x, y, width, height).to_image(),
            };
            Some(Image::from_rgba8(pixels.into_raw(), width, height))
        };
        part.drawn.get_or_init(read).clone()
    }
}

/// A file, with the parts of it that were shown.
struct File {
    bytes: Arc<Vec<u8>>,
    size: (u32, u32),
    parts: Vec<Picture>,
}

/// The files that were shown last, with the newest at the end.
static FILES: LazyLock<Mutex<VecDeque<File>>> = LazyLock::new(Mutex::default);

fn read(bytes: Vec<u8>, crop: Crop) -> Result<Picture, AssetError> {
    let mut files = FILES.lock().unwrap_or_else(|error| error.into_inner());
    let known = files.iter().position(|file| *file.bytes == bytes);
    let mut file = match known.and_then(|known| files.remove(known)) {
        Some(file) => file,
        None => {
            let reader = image::ImageReader::new(Cursor::new(&bytes));
            let reader = reader
                .with_guessed_format()
                .map_err(|error| AssetError::Read(Arc::new(error)))?;
            let size = reader
                .into_dimensions()
                .map_err(|error| AssetError::Decode(Arc::new(error)))?;
            if size.0 == 0 || size.1 == 0 {
                return Err(AssetError::Empty);
            }
            File {
                bytes: Arc::new(bytes),
                size,
                parts: Vec::new(),
            }
        }
    };
    let known = file.parts.iter().find(|part| part.0.crop == crop);
    let picture = match known {
        Some(picture) => picture.clone(),
        None => {
            let picture = Picture::new(file.bytes.clone(), crop, file.size);
            file.parts.push(picture.clone());
            picture
        }
    };
    files.push_back(file);
    let mut all: usize = files.iter().map(|file| file.bytes.len()).sum();
    while all > MOST && files.len() > 1 {
        all -= files.pop_front().map_or(0, |file| file.bytes.len());
    }
    Ok(picture)
}

/// An image of the folio.
pub(crate) fn load(
    resources: &dyn Resources,
    target: &str,
    crop: Crop,
) -> Result<Picture, AssetError> {
    let bytes = resources
        .asset(&unescape(target))
        .map_err(|error| AssetError::Read(Arc::new(error)))?;
    read(bytes, crop)
}
