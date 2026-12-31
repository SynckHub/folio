//! The fonts of a Word file.

use folio_format::PageFont;
use roxmltree::Document;

use super::XmlNode;

/// The fonts a Word theme gives to headings and to the other text.
#[derive(Clone, Copy, Default)]
pub(super) struct Theme<'a> {
    major: Option<&'a str>,
    minor: Option<&'a str>,
}

impl<'a> Theme<'a> {
    pub fn read(theme: &'a Document<'_>) -> Self {
        let font = |element| {
            let named = |node: XmlNode<'_>, name| node.tag_name().name() == name;
            theme
                .descendants()
                .find(|node| named(*node, element))?
                .children()
                .find(|node| named(*node, "latin"))?
                .attribute("typeface")
        };
        Self {
            major: font("majorFont"),
            minor: font("minorFont"),
        }
    }

    pub fn font(self, role: &str) -> Option<&'a str> {
        if role.starts_with("major") {
            self.major
        } else {
            self.minor
        }
    }
}

/// The font that a file calls so.
pub fn page_font(name: &str) -> Option<PageFont> {
    let name = name.trim();
    let is_same = |font: &PageFont| font.name().eq_ignore_ascii_case(name);
    // Some programs write the name that a font file has for itself.
    let known = match name {
        "ArialMT" | "Arial MT" => Some(PageFont::Arial),
        "TimesNewRomanPSMT" | "Times" | "Times New Roman PS" => Some(PageFont::TimesNewRoman),
        _ => PageFont::ALL.into_iter().find(is_same),
    };
    known.or_else(|| PageFont::from_name(name))
}
