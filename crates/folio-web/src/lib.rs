//! A folio to read in a web page: its documents and presentations as the PDF that the app
//! makes, and its sheets as web pages with a table. Nothing is changed here.

use folio_format::{Document, Lists, Resources, parse};
use folio_package::{FolioArchive, FolioDocument, PartKind};
use folio_print::PrintLayout;
use serde_json::json;
use sheet_core::Book;
use sheet_format::Package;
use sheet_links::{
    links,
    windows::{ENGLISH, Windows, WithSheets, windows},
};
use slide_format::Deck;

mod sheet;
#[cfg(target_family = "wasm")]
mod web;

type Result<T> = std::result::Result<T, String>;

/// A folio that somebody reads.
pub struct Reading {
    archive: FolioArchive,
    book: Book,
    /// The documents with their files, in their order.
    documents: Vec<(String, Document)>,
    lists: Lists,
}

/// A sheet as a web page.
pub struct SheetPage {
    pub html: String,
    /// How many rows are not there, because the page would be too long.
    pub left_out: u32,
}

impl Reading {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let archive = FolioArchive::from_bytes(bytes).map_err(|error| error.to_string())?;
        let package = Package::from_bytes(bytes).map_err(|error| error.to_string())?;
        let mut book = Book::open_package(&package);
        let given = book.documents().clone();
        if given.list.iter().any(|one| one.text.contains(":::")) {
            links::give_documents(&mut book, given);
        }
        let mut documents = Vec::new();
        for part in archive.documents() {
            documents.push((part.file().to_owned(), parse(text_of(&archive, part)?)));
        }
        let lists = links::lists(&book, documents.iter().map(|(_, document)| document));
        Ok(Self {
            archive,
            book,
            documents,
            lists,
        })
    }

    /// What there is to read, in its order.
    pub fn parts(&self) -> impl Iterator<Item = &FolioDocument> {
        let parts = self.archive.parts().iter();
        parts.filter(|part| part.kind() != PartKind::Other)
    }

    fn part(&self, index: usize, kinds: &[PartKind]) -> Result<&FolioDocument> {
        let part = self.parts().nth(index);
        let part = part.filter(|part| kinds.contains(&part.kind()));
        part.ok_or_else(|| "there is no such part".into())
    }

    /// The parts as the web page reads them.
    pub fn list(&self) -> String {
        let parts = self.parts().map(|part| {
            let kind = match part.kind() {
                PartKind::Sheet => "sheet",
                PartKind::Slides => "slides",
                _ => "document",
            };
            json!({"name": part.name(), "kind": kind, "support": part.is_support()})
        });
        parts.collect::<serde_json::Value>().to_string()
    }

    /// A document or a presentation. The clauses have the numbers that they have among all the
    /// documents.
    pub fn pdf(&self, index: usize) -> Result<Vec<u8>> {
        let part = self.part(index, &[PartKind::Document, PartKind::Slides])?;
        let print = |windows: &Windows, layout: &dyn Fn(&dyn Resources) -> _| {
            layout(&WithSheets {
                from: &self.archive,
                windows,
                lists: &self.lists,
                alone: Some(part.file()),
            })
        };
        let layout: std::result::Result<PrintLayout, _> = match part.kind() {
            PartKind::Slides => {
                let deck = Deck::parse(text_of(&self.archive, part)?);
                let shown = windows(&self.book, &deck, ENGLISH);
                print(&shown, &|from| folio_print::print_slides(&deck, from))
            }
            _ => {
                let documents = self.documents.iter();
                let documents: Vec<_> = documents
                    .map(|(file, document)| (Some(&**file), document))
                    .collect();
                print(&Windows::new(), &|from| {
                    folio_print::layout_documents(&documents, from)
                })
            }
        };
        let pdf = layout.and_then(|layout| layout.pdf());
        pdf.map_err(|error| error.to_string())
    }

    pub fn sheet(&self, index: usize) -> Result<SheetPage> {
        let part = self.part(index, &[PartKind::Sheet])?;
        let tabs = self.book.doc().tabs.iter();
        let tab = tabs.into_iter().find(|tab| tab.file == part.file());
        let tab = tab.ok_or("the sheet cannot be read")?;
        Ok(sheet::page(&self.book, tab, &self.archive))
    }
}

fn text_of<'a>(archive: &'a FolioArchive, part: &FolioDocument) -> Result<&'a str> {
    let bytes = archive.document_bytes(part.file());
    let bytes = bytes.map_err(|error| error.to_string())?;
    std::str::from_utf8(bytes).map_err(|error| error.to_string())
}
