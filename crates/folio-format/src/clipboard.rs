//! Conversion of foreign rich clipboard fragments to Folio Text.

mod html;
mod rtf;
mod source;

pub use html::import_html_fragment;
pub use rtf::{import_rtf, rtf_pictures};

#[derive(Default)]
pub struct Imported {
    pub text: String,
    /// Byte offsets of generated syntax. The editor keeps these when escaping
    /// literal text against the syntax of the destination document.
    pub syntax: Vec<usize>,
    /// The pictures whose figures have a `picture_name` for a target.
    pub pictures: Vec<PastedPicture>,
}

/// Where the bytes of a picture in a paste are.
#[derive(Debug, PartialEq)]
pub enum PastedPicture {
    /// A `data:` or `file:` address.
    Address(String),
    Bytes(Vec<u8>),
}

/// The target of a pasted picture until it is stored.
pub fn picture_name(index: usize) -> String {
    format!("assets/pasted-{}", index + 1)
}

impl Imported {
    fn append(&mut self, other: Self) {
        self.syntax.extend(
            other
                .syntax
                .into_iter()
                .map(|offset| offset + self.text.len()),
        );
        self.text.push_str(&other.text);
    }

    fn mark(&mut self, text: &str) {
        self.syntax.push(self.text.len());
        self.text.push_str(text);
    }

    fn indent(&mut self, width: usize) {
        self.text.insert_str(0, &" ".repeat(width));
        for offset in &mut self.syntax {
            *offset += width;
        }
    }

    fn escape<const N: usize>(&mut self, chars: [char; N]) {
        let mut text = String::with_capacity(self.text.len());
        let mut syntax = Vec::new();
        let mut marked = self.syntax.iter().copied().peekable();
        for (at, ch) in self.text.char_indices() {
            let generated = marked.next_if_eq(&at).is_some();
            if generated {
                syntax.push(text.len());
            }
            if chars.contains(&ch) && !(generated && ch == '\\') {
                syntax.push(text.len());
                text.push('\\');
            }
            text.push(ch);
        }
        self.text = text;
        self.syntax = syntax;
    }
}
