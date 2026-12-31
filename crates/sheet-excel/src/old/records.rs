//! The records of a workbook in the old form of Excel, [MS-XLS].

/// A record with the ones that continue it.
pub struct Record<'a> {
    pub kind: u16,
    pub data: Data<'a>,
}

/// What of a record is not read yet.
#[derive(Clone, Default)]
pub struct Data<'a> {
    parts: Vec<&'a [u8]>,
}

const CONTINUE: u16 = 0x3C;

/// The records from a place in the stream to its end.
pub fn records(stream: &[u8], start: usize) -> impl Iterator<Item = Record<'_>> {
    let mut rest = stream.get(start..).unwrap_or_default();
    std::iter::from_fn(move || {
        let (kind, first) = next(&mut rest)?;
        let mut parts = vec![first];
        while rest.get(..2) == Some(&CONTINUE.to_le_bytes()) {
            parts.push(next(&mut rest)?.1);
        }
        let data = Data { parts };
        Some(Record { kind, data })
    })
}

fn next<'a>(rest: &mut &'a [u8]) -> Option<(u16, &'a [u8])> {
    let (head, after) = rest.split_at_checked(4)?;
    let length = u16::from_le_bytes([head[2], head[3]]).into();
    let (data, after) = after.split_at_checked(length)?;
    *rest = after;
    Some((u16::from_le_bytes([head[0], head[1]]), data))
}

impl<'a> Data<'a> {
    pub fn of(bytes: &'a [u8]) -> Self {
        Self { parts: vec![bytes] }
    }

    fn drop_empty(&mut self) {
        while self.parts.first().is_some_and(|part| part.is_empty()) {
            self.parts.remove(0);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.parts.iter().all(|part| part.is_empty())
    }

    /// The next bytes, which can go on in another record.
    pub fn take(&mut self, count: usize) -> Option<Vec<u8>> {
        let mut bytes = Vec::with_capacity(count.min(1 << 16));
        while bytes.len() < count {
            self.drop_empty();
            let part = self.parts.first_mut()?;
            let (now, after) = part.split_at(part.len().min(count - bytes.len()));
            bytes.extend(now);
            *part = after;
        }
        Some(bytes)
    }

    /// What is left of this record, without the ones that continue it.
    pub fn rest(&mut self) -> &'a [u8] {
        match self.parts.is_empty() {
            true => &[],
            false => self.parts.remove(0),
        }
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.array().map(u8::from_le_bytes)
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    pub fn f64(&mut self) -> Option<f64> {
        self.array().map(f64::from_le_bytes)
    }

    /// A text with its length before it.
    pub fn text(&mut self) -> Option<String> {
        let length = self.u16()?;
        let is_wide = self.u8()? & 1 == 1;
        self.letters(length.into(), is_wide)
    }

    /// A short one.
    pub fn short_text(&mut self) -> Option<String> {
        let length = self.u8()?;
        let is_wide = self.u8()? & 1 == 1;
        self.letters(length.into(), is_wide)
    }

    /// Letters of one or two bytes. Where they go on in another record, that says anew which.
    pub fn letters(&mut self, count: usize, mut is_wide: bool) -> Option<String> {
        let mut units: Vec<u16> = Vec::with_capacity(count.min(1 << 16));
        while units.len() < count {
            if self.parts.first()?.is_empty() {
                self.drop_empty();
                is_wide = self.u8()? & 1 == 1;
            }
            let size = 1 + usize::from(is_wide);
            let part = self.parts.first_mut()?;
            let now = (count - units.len()).min(part.len() / size);
            if now == 0 && !part.is_empty() {
                return None;
            }
            let (letters, after) = part.split_at(now * size);
            units.extend(letters.chunks_exact(size).map(|letter| match *letter {
                [low, high] => u16::from_le_bytes([low, high]),
                _ => letter[0].into(),
            }));
            *part = after;
        }
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_goes_on_in_another_record() {
        // `añb` with one byte for each letter, and then two.
        let stream = [
            &[0xFC, 0, 5, 0, 3, 0, 0, b'a', 0xF1][..],
            &[0x3C, 0, 5, 0, 1, b'b', 0, 7, 0],
            &[0x0A, 0, 0, 0],
        ]
        .concat();
        let mut all = records(&stream, 0);
        let mut data = all.next().unwrap().data;
        assert_eq!(data.text().unwrap(), "añb");
        assert_eq!(data.u16(), Some(7));
        assert!(data.is_empty() && data.u8().is_none());
        assert_eq!(all.next().unwrap().kind, 0x0A);
        assert!(all.next().is_none());
    }
}
