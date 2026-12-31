//! What stands at the top and at the foot of the pages. Word says it for each section, for the
//! first page, for those with an even number and for the others.

use folio_format::{Fields, PageFont, TextColor};

use super::{
    Importer, PackageError, Related, RelatedXml, XmlNode, accepted, attr, child, drawing, enabled,
    named, rel_attr, value,
};
use crate::{
    DocxError,
    package::{Archive, Relationships},
    running,
};

/// All pages, the first one, and those with an even number.
const PAGES: [(&str, &str); 3] = [
    ("default", ""),
    ("first", " {pages=first}"),
    ("even", " {pages=even}"),
];

/// For each of [`PAGES`]: nothing if they are as the others, and which part stands there.
type Shown = [Option<Option<usize>>; 3];

pub(super) struct Edges {
    pub parts: Vec<RelatedXml>,
    /// For each section its headers and its footers.
    pub sections: Vec<[Shown; 2]>,
}

impl Edges {
    pub fn read(
        archive: &mut Archive<'_>,
        rels: &Relationships<'_>,
        path: &str,
        sections: &[XmlNode<'_>],
        has_even: bool,
    ) -> Result<Self, DocxError> {
        let mut parts = Vec::new();
        let mut targets = Vec::<String>::new();
        // A section without one of its own continues that of the one before it.
        let mut current = [[None; 3]; 2];
        let mut output = Vec::new();
        for &section in sections {
            for reference in section.children().filter(|&node| accepted(node)) {
                let is_footer = named(reference, "footerReference");
                if !is_footer && !named(reference, "headerReference") {
                    continue;
                }
                let kind = attr(reference, "type").unwrap_or("default");
                let Some(place) = PAGES.iter().position(|(name, _)| *name == kind) else {
                    continue;
                };
                let wanted = if is_footer { "footer" } else { "header" };
                let link = rel_attr(reference, "id").and_then(|id| rels.0.get(id));
                let Some(link) = link.filter(|link| link.kind == wanted) else {
                    continue;
                };
                let target = link.path(path).ok_or(DocxError::Package(
                    PackageError::InvalidRunningContentTarget,
                ))?;
                let known = targets.iter().position(|other| *other == target);
                let part = match known {
                    Some(part) => part,
                    None => {
                        parts.push(RelatedXml::read(archive, &target)?);
                        targets.push(target);
                        parts.len() - 1
                    }
                };
                current[usize::from(is_footer)][place] = Some(part);
            }
            let has_first = child(section, "titlePg").is_some_and(enabled);
            output.push(current.map(|[all, first, even]| {
                [
                    Some(all),
                    has_first.then_some(first),
                    has_even.then_some(even),
                ]
            }));
        }
        Ok(Self {
            parts,
            sections: output,
        })
    }
}

/// What the document says of its headers and footers.
#[derive(Default)]
pub(super) struct Running<'a> {
    pub parts: &'a [Related<'a>],
    pub sections: Vec<[Shown; 2]>,
    /// How many of the first sections have what the fields of the page setup say.
    pub said: [usize; 2],
    /// The parts that are a line of text such as the fields of the page setup have.
    pub reads: Vec<Option<String>>,
    /// How many of the first sections are covers.
    pub covers: usize,
    /// What the last document has for all its pages and for the even ones. None where the
    /// fields say it.
    pub before: [Option<(String, Option<String>)>; 2],
}

impl Running<'_> {
    /// Whether the page setup says what is at the top and at the foot of this section.
    pub fn in_fields(&self, section: usize) -> [bool; 2] {
        self.said.map(|said| section < said)
    }
}

impl<'a> Importer<'a, '_> {
    /// Says in the page setup what fits in one line there, and looks as such a line does.
    pub(super) fn running_fields(&mut self, page: &mut Fields) -> Result<(), DocxError> {
        let parts = self.running.parts;
        let mut marks = parts
            .iter()
            .filter_map(|part| drawing::watermark(part.document.root_element()));
        if let Some(text) = marks.next_back() {
            page.set("watermark", &text.replace(['\r', '\n'], " "))
                .unwrap();
        }
        let mut reads = Vec::new();
        let mut is_written = Vec::new();
        for part in parts {
            let root = part.document.root_element();
            let read = running::read(root, accepted).map(|read| read.text);
            let is_own = self.own && has_own_style(root);
            let is_usual = read.as_ref().is_some_and(String::is_empty)
                || is_own
                || self.looks_as_running(root)?;
            is_written.push(is_own);
            reads.push(read.filter(|_| is_usual));
        }
        let text = |part: Option<usize>| match part {
            Some(part) => reads[part].clone(),
            None => Some(String::new()),
        };
        let covers = self.covers(&reads);
        for side in [0, 1] {
            // In a file of Folio the page setup says it until the document has its own.
            let is_said = |shown: &Shown| {
                !self.own
                    || shown
                        .iter()
                        .flatten()
                        .flatten()
                        .all(|part| is_written[*part])
            };
            let numbered = &self.running.sections[covers..];
            let sections = numbered.iter().map(|section| section[side]);
            let shown: Vec<_> = match sections.clone().next().is_some_and(|first| is_said(&first)) {
                true => sections.take_while(is_said).collect(),
                false => sections.collect(),
            };
            let is_whole = shown.len() == numbered.len();
            let Some(all) = shown.first().map(|shown| text(shown[0].flatten())) else {
                self.running.said[side] = usize::MAX;
                continue;
            };
            let mut is_back_mirrored = false;
            let is_simple = all.is_some()
                && shown.iter().all(|shown| {
                    let [own, _, even] = shown.map(|part| part.map(text));
                    let is_same = |own: &Option<String>| *own == all;
                    let is_mirror = |own: &Option<String>| {
                        *own == all.as_deref().map(running::mirrored) && !is_same(own)
                    };
                    is_back_mirrored |= even.as_ref().is_some_and(is_mirror);
                    own.as_ref().is_none_or(is_same)
                        && even
                            .as_ref()
                            .is_none_or(|own| is_same(own) || is_mirror(own))
                });
            self.running.said[side] = match is_simple {
                true if is_whole => usize::MAX,
                true => covers + shown.len(),
                false => 0,
            };
            let Some(all) = all.filter(|_| is_simple) else {
                continue;
            };
            if is_back_mirrored {
                page.set("sides", "two").unwrap();
            }
            if !all.is_empty() {
                page.set(["header", "footer"][side], &all).unwrap();
            }
        }
        self.running.reads = reads;
        self.running.covers = covers;
        // Folio numbers pages unless told otherwise.
        if page.value("footer").is_none() {
            page.set("footer", "none").unwrap();
        }
        Ok(())
    }

    /// How many sections stand before the numbered pages: the ones with nothing at the top and at
    /// the foot, when the pages after them count from one.
    fn covers(&self, reads: &[Option<String>]) -> usize {
        let is_bare = |section: &[Shown; 2]| {
            let mut parts = section.iter().flatten().flatten().flatten();
            parts.all(|part| reads[*part].as_deref() == Some(""))
        };
        let bare = self.running.sections.iter().take_while(|own| is_bare(own));
        let starts_again = |section: &XmlNode<'_>| {
            let number = child(*section, "pgNumType").and_then(|number| attr(number, "start"));
            number == Some("1")
        };
        let mut sections = self.sections.iter().skip(1).take(bare.count());
        sections.position(starts_again).map_or(0, |at| at + 1)
    }

    /// Whether it is a line of small grey text, as Folio writes one there itself.
    fn looks_as_running(&mut self, root: XmlNode<'a>) -> Result<bool, DocxError> {
        let style = self.house.style;
        for paragraph in root.descendants().filter(|&node| named(node, "p")) {
            let described = self.describe(paragraph)?;
            if described.form.has_box() {
                return Ok(false);
            }
            for run in paragraph
                .descendants()
                .filter(|&node| named(node, "r") && accepted(node))
                .filter(|&run| super::children(run, "t").next().is_some())
            {
                let look = self.run_look(run, described.look)?;
                let shown = look.style.look;
                let size = shown
                    .size
                    .map_or(style.size, folio_format::TextSize::points);
                let font: PageFont = shown.font.unwrap_or(style.font);
                let is_plain = folio_format::TextStyle {
                    look: Default::default(),
                    ..look.style
                } == Default::default();
                if !is_plain
                    || font != style.font
                    || (size - style.running_size()).abs() > 1.
                    || !shown.color.is_some_and(is_quiet)
                    || shown.fill.is_some()
                    || shown.small_caps
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub(super) fn part_lines(&mut self, part: usize) -> Result<String, DocxError> {
        let related = &self.running.parts[part];
        let rels = Relationships::parse(related.relationships.as_ref())?;
        let rels = std::mem::replace(&mut self.rels, rels);
        let path = std::mem::replace(&mut self.part, related.path.to_owned());
        self.in_edges = true;
        let lines = self.held(related.document.root_element(), self.room, None);
        self.in_edges = false;
        (self.rels, self.part) = (rels, path);
        lines
    }
}

/// Whether Folio wrote it from the page setup.
fn has_own_style(root: XmlNode<'_>) -> bool {
    let mut lines = root.descendants().filter(|&node| named(node, "p"));
    lines.all(|line| {
        let style = child(line, "pPr").and_then(|props| value(props, "pStyle"));
        matches!(style, Some("Header" | "Footer"))
    })
}

fn is_quiet(color: TextColor) -> bool {
    let [red, green, blue] = color.rgb();
    let (least, most) = (red.min(green).min(blue), red.max(green).max(blue));
    most - least <= 0x18 && (0x40..=0x90).contains(&most)
}
