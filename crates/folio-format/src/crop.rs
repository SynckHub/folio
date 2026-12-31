use std::fmt;

/// What is cut away from each side of a picture, in tenths of a percent of its height
/// (above and below) or its width (left and right).
#[derive(Clone, Copy, Default, Eq, Hash, PartialEq)]
pub struct Crop {
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
    pub left: u16,
}

impl Crop {
    pub const WHOLE: u16 = 1000;

    /// `10,0,5.5,0`, clockwise from the top.
    pub fn read(text: &str) -> Option<Self> {
        let mut sides = text.split(',').map(|side| {
            let (whole, tenth) = side.split_once('.').unwrap_or((side, "0"));
            let is_number = |text: &str, most: usize| {
                (1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
            };
            (is_number(whole, 2) && is_number(tenth, 1))
                .then(|| whole.parse::<u16>().unwrap() * 10 + tenth.parse::<u16>().unwrap())
        });
        let mut side = || sides.next().flatten();
        let crop = Self {
            top: side()?,
            right: side()?,
            bottom: side()?,
            left: side()?,
        };
        (sides.next().is_none() && crop.is_valid()).then_some(crop)
    }

    /// Something of the picture is left.
    pub fn is_valid(self) -> bool {
        self.left + self.right < Self::WHOLE && self.top + self.bottom < Self::WHOLE
    }

    pub fn is_none(self) -> bool {
        self == Self::default()
    }

    /// The parts of the width and the height that are left.
    pub fn left_over(self) -> (f32, f32) {
        let part = |cut: u16| f32::from(Self::WHOLE - cut) / f32::from(Self::WHOLE);
        (part(self.left + self.right), part(self.top + self.bottom))
    }

    /// The pixels that are left of a picture: where they start, and how many they are.
    pub fn pixels(self, width: u32, height: u32) -> ((u32, u32), (u32, u32)) {
        let at = |cut: u16, whole: u32| {
            let whole = u64::from(whole);
            ((whole * u64::from(cut) + 500) / u64::from(Self::WHOLE)) as u32
        };
        let left = at(self.left, width).min(width.saturating_sub(1));
        let top = at(self.top, height).min(height.saturating_sub(1));
        let right = at(self.right, width);
        let bottom = at(self.bottom, height);
        (
            (left, top),
            (
                (width - left).saturating_sub(right).max(1),
                (height - top).saturating_sub(bottom).max(1),
            ),
        )
    }
}

impl fmt::Display for Crop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, side) in [self.top, self.right, self.bottom, self.left]
            .into_iter()
            .enumerate()
        {
            let comma = if index > 0 { "," } else { "" };
            write!(f, "{comma}{}", f32::from(side) / 10.)?;
        }
        Ok(())
    }
}

/// As it is written, which is also how the trees of the corpus show it.
impl fmt::Debug for Crop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
