//! Pictures that are seen in a mirror or in other colours there are pictures of their own here.

use std::io::Cursor;

use image::{DynamicImage, ImageFormat};
use pptx_parse::BlipEffect;

/// How a picture is not as its file has it.
#[derive(Clone, Copy)]
pub struct Changes<'a> {
    pub flips: (bool, bool),
    pub effects: &'a [BlipEffect],
    pub rgb: &'a dyn Fn(&ooxml_drawingml::ColorValue) -> Option<[u8; 3]>,
}

impl Changes<'_> {
    /// Tells this picture from the same one with other changes. None if there are none.
    pub fn name(&self) -> Option<String> {
        let colors = self.effects.iter().filter_map(|effect| match effect {
            BlipEffect::Alpha { .. } => None,
            BlipEffect::Duotone { shadow, highlight } => {
                let of = |color: &Option<_>| color.as_ref().and_then(self.rgb);
                Some(format!("{:?}{:?}", of(shadow), of(highlight)))
            }
            effect => Some(format!("{effect:?}")),
        });
        let colors: String = colors.collect();
        (self.flips != (false, false) || !colors.is_empty())
            .then(|| format!("#{:?}{colors}", self.flips))
    }

    /// The file of the picture as one sees it there.
    pub fn apply(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut picture = image::load_from_memory(bytes).ok()?;
        if self.flips.0 {
            picture = picture.fliph();
        }
        if self.flips.1 {
            picture = picture.flipv();
        }
        let mut picture = picture.into_rgba8();
        for effect in self.effects {
            let change = self.of(effect);
            for pixel in picture.pixels_mut() {
                let [red, green, blue, alpha] = pixel.0;
                let (color, part) = change([red, green, blue]);
                let alpha = (f32::from(alpha) * part).round() as u8;
                pixel.0 = [color[0], color[1], color[2], alpha];
            }
        }
        let mut out = Cursor::new(Vec::new());
        let is_solid = picture.pixels().all(|pixel| pixel.0[3] == 255);
        let picture = DynamicImage::from(picture);
        match is_solid && image::guess_format(bytes).ok()? == ImageFormat::Jpeg {
            true => DynamicImage::from(picture.into_rgb8()).write_to(&mut out, ImageFormat::Jpeg),
            false => picture.write_to(&mut out, ImageFormat::Png),
        }
        .ok()?;
        Some(out.into_inner())
    }

    /// What it makes of a colour, and how much of it is left.
    fn of(&self, effect: &BlipEffect) -> Box<dyn Fn([u8; 3]) -> ([u8; 3], f32) + '_> {
        let light = |[red, green, blue]: [u8; 3]| {
            let sum =
                0.2126 * f32::from(red) + 0.7152 * f32::from(green) + 0.0722 * f32::from(blue);
            sum / 255.
        };
        match effect {
            BlipEffect::Alpha { .. } => Box::new(|color| (color, 1.)),
            BlipEffect::Grayscale => {
                Box::new(move |color| ([(light(color) * 255.).round() as u8; 3], 1.))
            }
            BlipEffect::BiLevel { threshold } => {
                let threshold = *threshold as f32;
                Box::new(move |color| ([if light(color) < threshold { 0 } else { 255 }; 3], 1.))
            }
            BlipEffect::Luminance {
                brightness,
                contrast,
            } => {
                let (more, contrast) = (*brightness as f32, *contrast as f32);
                let slope = match contrast < 0. {
                    true => 1. + contrast,
                    false => 1. / (1. - contrast).max(0.01),
                };
                Box::new(move |color| {
                    let of = |own: u8| (f32::from(own) / 255. - 0.5) * slope + 0.5 + more;
                    let whole = |own: u8| (of(own).clamp(0., 1.) * 255.).round() as u8;
                    (color.map(whole), 1.)
                })
            }
            BlipEffect::Duotone { shadow, highlight } => {
                let of = |color: &Option<_>| color.as_ref().and_then(self.rgb);
                let (dark, bright) = (of(shadow).unwrap_or([0; 3]), of(highlight));
                let bright = bright.unwrap_or([255; 3]);
                Box::new(move |color| {
                    let part = light(color);
                    let mix = |index: usize| {
                        let (from, to) = (f32::from(dark[index]), f32::from(bright[index]));
                        (from + (to - from) * part).round() as u8
                    };
                    ([mix(0), mix(1), mix(2)], 1.)
                })
            }
            BlipEffect::ColorChange { from, to, .. } => {
                let of = |color: &Option<_>| color.as_ref().and_then(self.rgb);
                let (from, new) = (of(from), of(to));
                let part = to.as_ref().map_or(1., |to| {
                    ooxml_drawingml::resolve_color_value_alpha(to) as f32
                });
                Box::new(move |color| match from == Some(color) {
                    true => (new.unwrap_or(color), part),
                    false => (color, 1.),
                })
            }
        }
    }
}

/// The colour that a picture has as a whole.
pub fn mean(bytes: &[u8]) -> Option<[u8; 3]> {
    let picture = image::load_from_memory(bytes).ok()?.thumbnail(32, 32);
    let picture = picture.into_rgb8();
    let count = f64::from(picture.width() * picture.height()).max(1.);
    let of = |index: usize| {
        let all = picture.pixels().map(|pixel| f64::from(pixel.0[index]));
        (all.sum::<f64>() / count).round() as u8
    };
    Some([of(0), of(1), of(2)])
}
