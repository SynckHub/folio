//! The parts of a folio one after the other, with the sheets and the presentations among the
//! documents.
use std::{ops::Range, sync::Arc};

use folio_format::{ContentsPart, Document, Resources};
use slide_format::Deck;

use crate::{
    Diagnostic, PrintError, PrintLayout, SheetPart, SourceRange, document_piece, finish,
    numbers::Written,
    pagination::{Inserted, PageKind},
    projection::{Around, Link, project},
    shaper, sheets, slides,
};

/// A part of a folio, with its file.
#[derive(Clone, Copy)]
pub enum FolioPart<'a> {
    Document(Option<&'a str>, &'a Document),
    Sheet {
        file: &'a str,
        name: &'a str,
        parts: &'a [SheetPart],
    },
    Slides {
        file: &'a str,
        name: &'a str,
        deck: &'a Deck,
        /// How many pages come before each title, and the title.
        titles: &'a [(usize, String)],
        /// They also know what the slides show of the sheets.
        resources: &'a dyn Resources,
    },
}

impl<'a> FolioPart<'a> {
    fn file(&self) -> Option<&'a str> {
        match self {
            Self::Document(file, _) => *file,
            Self::Sheet { file, .. } | Self::Slides { file, .. } => Some(file),
        }
    }
}

/// A sheet or a presentation that has its place among the pages.
struct Own<'a> {
    file: &'a str,
    layout: PrintLayout,
    /// Those of its own among all the links.
    links: Range<usize>,
    /// The parts of a sheet, which is laid out again when the number of its first page is known.
    sheet: Option<&'a [SheetPart]>,
}

/// Lays out the parts of a folio in their order, each on pages of its own. Those that
/// [`Resources::is_printed`] leaves out have none.
///
/// Text that repeats is there for each of the records that the resources have, and its places are
/// those where it is written.
pub fn layout_folio(
    parts: &[FolioPart<'_>],
    resources: &dyn Resources,
) -> Result<PrintLayout, PrintError> {
    let made: Vec<_> = parts
        .iter()
        .map(|part| match part {
            FolioPart::Document(_, document) => {
                folio_format::expand(document, &|from| resources.records(from))
            }
            _ => None,
        })
        .collect();
    if made.iter().all(Option::is_none) {
        return layout_parts(parts, resources, &Written::new());
    }
    let whole: Vec<_> = parts
        .iter()
        .zip(&made)
        .map(|(part, made)| match (part, made) {
            (FolioPart::Document(file, _), Some(made)) => {
                FolioPart::Document(*file, &made.document)
            }
            _ => *part,
        })
        .collect();
    let of = |file: Option<&str>| {
        let at = parts.iter().position(|part| part.file() == file)?;
        made[at].as_ref()
    };
    let written = parts.iter().zip(&made);
    let written = written.filter_map(|(part, made)| match (part, made) {
        (FolioPart::Document(file, document), Some(made)) => Some((*file, (*document, made))),
        _ => None,
    });
    let mut layout =
        layout_parts(&whole, resources, &written.collect()).map_err(|error| match error {
            PrintError::PageOverflow { kind, part, offset } => {
                let offset = of(part.as_deref()).map_or(offset, |made| made.old(offset));
                PrintError::PageOverflow { kind, part, offset }
            }
            error => error,
        })?;
    for (part, made) in parts.iter().zip(&made) {
        if let Some(made) = made {
            layout.as_written(part.file(), made);
        }
    }
    for (entry, _) in &mut layout.contents {
        if let Some(made) = &made[entry.part] {
            entry.start = made.old(entry.start);
        }
    }
    Ok(layout)
}

fn layout_parts(
    parts: &[FolioPart<'_>],
    resources: &dyn Resources,
    written: &Written<'_>,
) -> Result<PrintLayout, PrintError> {
    let none = folio_format::Fields::default();
    let fields = resources.fields().unwrap_or(&none);
    let mut shaper = shaper(fields);
    let mut diagnostics = Vec::new();
    let mut links = Vec::new();
    let mut documents = Vec::new();
    let mut pieces = Vec::new();
    let mut own = Vec::new();
    let mut inserted: Vec<Inserted> = Vec::new();
    let mut around = Around::default();
    for part in parts {
        let file = part.file();
        let is_printed = resources.is_printed(file);
        let is_listed = is_printed && resources.is_listed(file);
        let (layout, name, titles, sheet) = match part {
            FolioPart::Document(file, document) => {
                let mut piece = document_piece(*file, document, fields, resources, &shaper);
                piece.is_printed = is_printed;
                around.places.push(pieces.len());
                around.parts.push(match is_listed {
                    true => ContentsPart::Document(document),
                    false => ContentsPart::Unlisted(Some(document)),
                });
                pieces.push(piece);
                documents.push((*file, *document));
                continue;
            }
            _ if !is_printed => {
                around.places.push(0);
                around.parts.push(ContentsPart::Unlisted(None));
                continue;
            }
            FolioPart::Sheet { name, parts, .. } => {
                let layout = sheets::layout_sheet(parts, resources)?;
                (layout, *name, &[][..], Some(*parts))
            }
            FolioPart::Slides {
                name,
                deck,
                titles,
                resources,
                ..
            } => {
                let layout = slides::layout_among(deck, *resources, std::mem::take(&mut links))?;
                (layout, *name, *titles, None)
            }
        };
        let is_listed = is_listed && !layout.pages.is_empty();
        around.places.push(around.first_block);
        around.parts.push(match is_listed {
            true => ContentsPart::Named(name, titles),
            false => ContentsPart::Unlisted(None),
        });
        inserted.push(Inserted {
            before: pieces.len(),
            first: around.first_block,
            setups: layout.pages.iter().map(|page| page.setup).collect(),
        });
        around.first_block += layout.pages.len();
        let mut layout = layout;
        let mut its_links = 0..0;
        if sheet.is_none() {
            its_links.start = own.last().map_or(0, |own: &Own| own.links.end);
            links = std::mem::take(&mut layout.links);
            its_links.end = links.len();
        }
        own.push(Own {
            file: file.expect("only a document can be without a file"),
            layout,
            links: its_links,
            sheet,
        });
    }
    if pieces.is_empty() {
        return Err(PrintError::NoDocuments);
    }
    let projection = project(
        &pieces,
        fields,
        resources,
        &mut shaper,
        &mut diagnostics,
        links,
        around,
    );
    let mut next_block = projection.next_block;
    let mut all = finish(
        projection,
        &pieces,
        (&documents, written),
        fields,
        resources,
        shaper,
        diagnostics,
        &inserted,
        None,
    )?;
    let count = all.pages.last().map_or(0, |page| page.number);
    let pages = all.pages.iter().enumerate();
    let places = pages.filter(|(_, page)| page.kind == PageKind::Inserted);
    let places: Vec<_> = places.map(|(index, _)| index).collect();
    let mut places = &places[..];
    all.numbers.resize_with(all.pages.len(), Vec::new);
    for mut own in own {
        let own_places;
        (own_places, places) = places.split_at(own.layout.pages.len());
        if let Some(parts) = own.sheet {
            let before = all.pages[own_places[0]].number - 1;
            let start = all.links.len();
            let links = std::mem::take(&mut all.links);
            own.layout = sheets::layout_among(parts, resources, Some((before, count)), links)?;
            all.links = std::mem::take(&mut own.layout.links);
            own.links = start..all.links.len();
        }
        next_block = put(&mut all, own, own_places, next_block);
    }
    Ok(all)
}

/// Puts the pages in their places. Gives what the next block is called.
fn put(all: &mut PrintLayout, own: Own<'_>, places: &[usize], first_block: usize) -> usize {
    let mut next = first_block;
    let mut renamed = |block: &mut usize| {
        *block = block.saturating_add(first_block);
        if *block != usize::MAX {
            next = next.max(*block + 1);
        }
    };
    for link in &mut all.links[own.links] {
        if let Link::Block(block) = link {
            renamed(block);
        }
    }
    let part: Arc<str> = own.file.into();
    let of_part = |source: &mut SourceRange| {
        *source = SourceRange {
            part: Some(part.clone()),
            bytes: 0..0,
        }
    };
    let PrintLayout {
        pages,
        running,
        numbers,
        mut diagnostics,
        ..
    } = own.layout;
    let mut numbers = numbers.into_iter();
    for ((mut page, running), &place) in pages.into_iter().zip(running).zip(places) {
        let kept = &mut all.pages[place];
        for (block, ..) in &mut page.anchors {
            renamed(block);
        }
        page.anchors.append(&mut kept.anchors);
        page.number = kept.number;
        if own.sheet.is_none() {
            page.kind = PageKind::Inserted;
        }
        // Its places are those of another text than that of the documents.
        for line in &mut page.lines {
            of_part(&mut line.source);
            for cluster in &mut line.clusters {
                of_part(&mut cluster.source);
            }
        }
        of_part(page.source.get_or_insert(SourceRange {
            part: None,
            bytes: 0..0,
        }));
        *kept = page;
        all.running[place] = running;
        all.numbers[place] = numbers.next().unwrap_or_default();
    }
    for Diagnostic { source, .. } in &mut diagnostics {
        of_part(source);
    }
    all.diagnostics.append(&mut diagnostics);
    next
}
