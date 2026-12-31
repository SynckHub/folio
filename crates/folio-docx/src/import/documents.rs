//! The documents that a Word file has in it. In Word one file has sections, each with its own
//! paper, margins, header and footer. In Folio pages that have others are another document.

use folio_format::{Columns, Cover, Kind, Node, NotePlace, PageSetup, Paper};

use super::{Importer, attr, child, drawing, page_measure, page_setup, value};
use crate::{DocumentTitle, DocxError};

/// What stands at the top or at the foot: on all pages, on the first one and on those with an
/// even number. The last two only where they are others.
#[derive(Clone, Default, PartialEq)]
struct Standing {
    all: String,
    first: Option<String>,
    even: Option<String>,
}

impl Standing {
    /// Whether pages after a break need no document of their own to have these.
    fn goes_on_as(&self, next: &Self) -> bool {
        next.first.is_none() && self.all == next.all && self.even == next.even
    }
}

#[derive(Clone)]
struct Pages {
    section: usize,
    setup: PageSetup,
    standing: [Standing; 2],
}

/// Where one of the documents starts.
pub(super) struct Start {
    /// In the source.
    pub at: usize,
    pub setup: PageSetup,
    pub cover: Option<Cover>,
    /// Whether it has footnotes, and endnotes.
    pub has_notes: [bool; 2],
}

impl Start {
    /// Where its notes are printed. One that has both kinds has them all on their pages.
    pub fn notes(&self) -> NotePlace {
        match self.has_notes {
            [false, true] => NotePlace::End,
            _ => NotePlace::Page,
        }
    }
}

#[derive(Default)]
pub(super) struct Starts {
    pub all: Vec<Start>,
    /// The pages of the last one.
    pages: Option<Pages>,
    /// Those of a section that started further down a page. They are there from the next one.
    waiting: Option<Pages>,
    /// Where the sections start, and how many columns each has.
    columns: Vec<(usize, Columns)>,
    /// Some pages never got what they have in Word.
    pub is_lost: bool,
}

impl Starts {
    /// Gives each document the columns that most of it has.
    pub fn set_columns(&mut self, end: usize) {
        let mut ends = self.all.iter().skip(1).map(|start| start.at);
        let ends: Vec<_> = ends.by_ref().chain([end]).collect();
        for (start, end) in self.all.iter_mut().zip(ends) {
            let mut lengths = [0; Columns::ALL.len()];
            for (at, &(from, columns)) in self.columns.iter().enumerate() {
                let to = self.columns.get(at + 1).map_or(end, |next| next.0);
                let length = to.min(end).saturating_sub(from.max(start.at));
                lengths[columns.count() - 1] += length;
            }
            // The first of those that have as much.
            let most = Columns::ALL.into_iter().rev();
            let most = most.max_by_key(|columns| lengths[columns.count() - 1]);
            start.setup.columns = most.unwrap_or_default();
            self.is_lost |= lengths.iter().filter(|length| **length > 0).count() > 1;
        }
    }
}

/// The paper and the margins that most of the documents have.
pub(super) fn usual_pages(starts: &[Start]) -> PageSetup {
    let count = |setup: &PageSetup| {
        let is_same = |other: &&Start| {
            other.setup.paper == setup.paper && other.setup.margins == setup.margins
        };
        starts.iter().filter(is_same).count()
    };
    let mut usual = PageSetup {
        paper: Paper::read("letter", None).unwrap(),
        ..PageSetup::default()
    };
    let mut most = 0;
    for start in starts {
        if count(&start.setup) > most {
            (usual, most) = (start.setup, count(&start.setup));
        }
    }
    usual
}

/// What a document can be called by its own words.
pub(super) fn title(source: &str, cover: Option<Cover>) -> Option<DocumentTitle> {
    const LONGEST: usize = 60;
    if cover.is_some() {
        return Some(DocumentTitle::Cover);
    }
    let document = folio_format::parse(source);
    let is_text = |node: &Node<'_>| {
        !matches!(
            node.kind(),
            Kind::Bom
                | Kind::Blank
                | Kind::Header
                | Kind::Footer
                | Kind::PageBreak
                | Kind::HorizontalLine
                | Kind::TextBox
                | Kind::Figure
        )
    };
    let mut blocks = document.blocks().filter(is_text);
    let first = blocks.next()?;
    let is_contents = |node: Node<'_>| node.kind() == Kind::Contents;
    if is_contents(first) || blocks.next().is_some_and(is_contents) {
        return Some(DocumentTitle::Contents);
    }
    let heading = document
        .blocks()
        .find(|node| matches!(node.kind(), Kind::Heading(_)));
    let line = heading.unwrap_or(first);
    if line.kind() == Kind::Table {
        return None;
    }
    let kind = line.kind();
    let line = folio_format::parse(line.text().lines().next()?);
    let text = folio_format::plain_texts(&[line], &folio_format::Fields::default());
    let text = text.first()?.trim();
    // Its number is another one when the documents change places.
    let text = match kind {
        Kind::Clause => text.split_once(' ')?.1.trim(),
        _ => text,
    };
    let is_short = heading.is_some() || text.chars().count() <= LONGEST;
    if !is_short || !text.contains(char::is_alphanumeric) {
        return None;
    }
    let mut short = String::new();
    for word in text.split_whitespace() {
        if !short.is_empty() && short.chars().count() + word.chars().count() >= LONGEST {
            break;
        }
        if !short.is_empty() {
            short.push(' ');
        }
        short.push_str(word);
    }
    Some(DocumentTitle::Text(short))
}

impl Importer<'_, '_> {
    /// A section starts, on a new page or further down this one.
    pub(super) fn section(&mut self, index: usize, on_new_page: bool) -> Result<(), DocxError> {
        self.sheet = drawing::sheet_of(self.sections.get(index).copied());
        // What a table and a picture take is a part of their column.
        let (count, between) = self.columns_there(index);
        let room = self.sheet.width - self.sheet.left - self.sheet.right;
        self.room = (room - f32::from(count - 1) * between) / f32::from(count);
        if self.is_gathering {
            return Ok(());
        }
        let columns = self.columns_of(index);
        let before = self.starts.columns.last().map_or(columns, |last| last.1);
        self.starts.columns.push((self.blocks.lines.len(), columns));
        let pages = self.pages_of(index)?;
        let is_waiting = self.starts.waiting.take().is_some();
        let Some(open) = &self.starts.pages else {
            return self.start_document(pages);
        };
        // A file of Folio has a section for each document.
        let is_apart = self.own || index <= self.running.covers;
        let goes_on = !(on_new_page && (is_apart || columns != before))
            && open.setup == pages.setup
            && (0..2).all(|side| open.standing[side].goes_on_as(&pages.standing[side]));
        match (goes_on, on_new_page) {
            (true, true) => self.blocks.push(0, "", "[page break]"),
            (true, false) => Ok(()),
            (false, true) => self.start_document(pages),
            (false, false) => {
                self.starts.is_lost |= is_waiting;
                self.starts.waiting = Some(pages);
                Ok(())
            }
        }
    }

    /// How many columns a section of Word has, and how far they are from each other in points.
    fn columns_there(&self, index: usize) -> (u8, f32) {
        let columns = self.sections.get(index).copied();
        let columns = columns.and_then(|section| child(section, "cols"));
        let count = columns.and_then(|columns| attr(columns, "num")?.parse().ok());
        let between = columns.and_then(|columns| page_measure(columns, "space"));
        (
            count.unwrap_or(1).clamp(1, 45),
            between.unwrap_or(720) as f32 / 20.,
        )
    }

    /// How many columns a section has. More than three are three.
    fn columns_of(&mut self, index: usize) -> Columns {
        let (count, _) = self.columns_there(index);
        Columns::try_from(count).unwrap_or_else(|_| {
            self.starts.is_lost = true;
            Columns::Three
        })
    }

    pub(super) fn page_break(&mut self, level: usize) -> Result<(), DocxError> {
        match self.starts.waiting.take() {
            Some(pages) if !self.is_gathering => self.start_document(pages),
            _ => self.blocks.push(level, "", "[page break]"),
        }
    }

    fn pages_of(&mut self, index: usize) -> Result<Pages, DocxError> {
        let in_fields = self.running.in_fields(index);
        let section = self.sections.get(index).copied();
        let setup = match section {
            Some(section) => page_setup(section, in_fields, &mut self.losses),
            None => usual_pages(&[]),
        };
        let shown = self.running.sections.get(index).copied();
        let mut standing: [Standing; 2] = Default::default();
        for (side, shown) in shown.into_iter().flatten().enumerate() {
            let [all, first, even] = shown;
            let all = all.flatten();
            let own = &mut standing[side];
            if in_fields[side] {
                let reads = &self.running.reads;
                let text =
                    |part: Option<usize>| part.map_or(Some(""), |part| reads[part].as_deref());
                if let Some(first) = first.filter(|first| text(*first) != text(all)) {
                    own.first = Some(self.lines_of(first)?);
                }
                continue;
            }
            own.all = self.lines_of(all)?;
            for (place, part) in [(&mut own.first, first), (&mut own.even, even)] {
                if let Some(part) = part {
                    *place = Some(self.lines_of(part)?).filter(|lines| *lines != own.all);
                }
            }
        }
        Ok(Pages {
            section: index,
            setup,
            standing,
        })
    }

    fn lines_of(&mut self, part: Option<usize>) -> Result<String, DocxError> {
        part.map_or(Ok(String::new()), |part| self.part_lines(part))
    }

    /// Starts a document with its headers and footers, unless those before it go on.
    fn start_document(&mut self, pages: Pages) -> Result<(), DocxError> {
        self.starts.waiting = None;
        self.blocks.columns.clear();
        let section = self.sections.get(pages.section).copied();
        let is_cover = pages.section < self.running.covers;
        let align = section.and_then(|section| value(section, "vAlign"));
        self.starts.all.push(Start {
            at: self.blocks.lines.len(),
            setup: pages.setup,
            has_notes: [false; 2],
            cover: is_cover.then_some(match align {
                Some("center" | "both") => Cover::Middle,
                Some("bottom") => Cover::Bottom,
                _ => Cover::Top,
            }),
        });
        let in_fields = self.running.in_fields(pages.section);
        for (side, own) in pages.standing.iter().enumerate() {
            let name = ["[header]", "[footer]"][side];
            let before = &mut self.running.before[side];
            let now = (!in_fields[side]).then(|| (own.all.clone(), own.even.clone()));
            let mut said = Vec::new();
            let is_new = !is_cover && now.is_some() && *before != now;
            said.extend(is_new.then_some(("", &own.all)));
            said.extend(own.first.iter().map(|first| (" {pages=first}", first)));
            let even = own.even.iter().filter(|_| is_new);
            said.extend(even.map(|even| (" {pages=even}", even)));
            if !is_cover {
                *before = now;
            }
            for (pages, lines) in said {
                let mut source = format!("{name}{pages}");
                for line in lines.lines() {
                    source.push('\n');
                    if !line.is_empty() {
                        source.push_str("  ");
                        source.push_str(line);
                    }
                }
                self.charge_repeated_text(source.len())?;
                self.blocks.push(0, "", &source)?;
            }
        }
        self.starts.pages = Some(pages);
        Ok(())
    }
}
