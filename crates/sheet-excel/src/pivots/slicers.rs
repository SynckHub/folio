//! The buttons that filter pivot tables, which Excel calls slicers. There each says which pivot
//! tables it filters. Here buttons filter all reports of their sheet, so that the reports of some
//! buttons come to the sheet where these are.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
};

use folio_docx::Escaped;
use ironcalc::export::File;
use roxmltree::Document;
use sheet_core::{Book, Id, Section};
use sheet_format::{ButtonColumn, Input};

use super::{
    Item, Pivot,
    place::Known,
    question::{BLANK, Filter, Of},
    write::{MAIN, NEW, XML},
};
use crate::files::{Files, Sheets, attribute, child, children};

/// One that comes from a file.
pub struct Slicer {
    /// The sheet where it is, in small letters.
    pub sheet: String,
    pub name: String,
    pub of: Of,
    /// The places of its pivot tables among all of the file.
    pub pivots: Vec<usize>,
}

/// Those of pivot tables. `field` knows the column of the rows that a pivot table reads by the name
/// that a file gives it.
pub fn read(
    files: &mut Files,
    book: &Sheets,
    pivots: &[Pivot],
    field: &dyn Fn(usize, &str) -> Option<Of>,
) -> Vec<Slicer> {
    let mut caches = HashMap::new();
    for path in &book.slicer_caches {
        let Some(xml) = files.text(path) else {
            continue;
        };
        let Ok(document) = Document::parse(&xml) else {
            continue;
        };
        let root = document.root_element();
        let tables = child(root, "pivotTables").into_iter();
        let tables = tables.flat_map(|tables| children(tables, "pivotTable"));
        let tables = tables.filter_map(|table| {
            let sheet = book.numbers.get(table.attribute("tabId")?)?;
            let name = table.attribute("name")?;
            let is_it = |pivot: &Pivot| pivot.sheet == *sheet && pivot.name == name;
            pivots.iter().position(is_it)
        });
        let tables: Vec<_> = tables.collect();
        let of = tables
            .first()
            .zip(root.attribute("sourceName"))
            .and_then(|(pivot, name)| field(*pivot, name));
        if let (Some(name), Some(of)) = (root.attribute("name"), of) {
            caches.insert(name.to_owned(), (of, tables));
        }
    }
    let mut slicers = Vec::new();
    for (sheet, path) in book.sheets.iter().filter(|_| !caches.is_empty()) {
        let relations = files.relations(path).into_values();
        let mut paths: Vec<_> = relations
            .filter(|relation| relation.kind == "slicer")
            .map(|relation| relation.path)
            .collect();
        paths.sort();
        for xml in paths.iter().filter_map(|path| files.text(path)) {
            let Ok(document) = Document::parse(&xml) else {
                continue;
            };
            let all = children(document.root_element(), "slicer");
            slicers.extend(all.filter_map(|slicer| {
                let (of, pivots) = caches.get(attribute(slicer, "cache")?)?;
                Some(Slicer {
                    sheet: sheet.clone(),
                    name: attribute(slicer, "name")?.into(),
                    of: of.clone(),
                    pivots: pivots.clone(),
                })
            }));
        }
    }
    slicers
}

/// The slicers that are buttons here, and the sheet where the report of each of their pivot tables
/// goes.
#[derive(Default)]
pub struct Beside {
    /// Their places among those of the file.
    pub slicers: Vec<usize>,
    pub homes: HashMap<usize, usize>,
}

impl Beside {
    /// Buttons filter every report beside them. So those stay out that would filter another one too.
    pub fn new(slicers: &[Slicer], pivots: &[Pivot], good: &HashSet<usize>, known: &Known) -> Self {
        let connected = |at: usize| {
            let all = slicers[at].pivots.iter().copied();
            all.filter(|pivot| good.contains(pivot)).collect::<Vec<_>>()
        };
        let sheet = |pivot: usize| known.places.get(&pivots[pivot].sheet).copied();
        let mut all: Vec<usize> = (0..slicers.len()).collect();
        loop {
            let mut homes: HashMap<usize, usize> = HashMap::new();
            for at in &all {
                let own = known.places.get(&slicers[*at].sheet).copied();
                let there = connected(*at);
                let home = there.iter().find_map(|pivot| homes.get(pivot).copied());
                let Some(home) = home.or(own) else {
                    continue;
                };
                for pivot in there {
                    homes.entry(pivot).or_insert(home);
                }
            }
            let fits = |at: &usize| {
                let own = connected(*at);
                let Some(home) = own.first().and_then(|pivot| homes.get(pivot)) else {
                    return false;
                };
                // The cells where one stood have to show the report from another sheet.
                let can_go = |pivot: &usize| {
                    homes.get(pivot) == Some(home)
                        && (sheet(*pivot) == Some(*home) || pivots[*pivot].is_of_cells())
                };
                let source = &pivots[own[0]].source;
                let mut beside = good.iter().filter(|pivot| {
                    let place = homes.get(pivot).copied().or(sheet(**pivot));
                    place == Some(*home) && pivots[**pivot].source == *source
                });
                own.iter().all(can_go) && beside.all(|pivot| own.contains(pivot))
            };
            let kept: Vec<usize> = all.iter().copied().filter(fits).collect();
            if kept.len() == all.len() {
                return Self {
                    slicers: all,
                    homes,
                };
            }
            all = kept;
        }
    }
}

/// The buttons for a column, with what a pivot table keeps of it.
pub fn button(from: &str, of: &Of, kept: Option<Filter>) -> ButtonColumn {
    let items = kept.into_iter().flat_map(|filter| filter.items);
    let on = items.map(|item| match item {
        Item::Text(text) if text == BLANK => Input::Empty,
        Item::Text(text) => Input::Text(text),
        Item::Number(number) => Input::Number(number, None),
    });
    ButtonColumn {
        from: from.into(),
        column: of.column.clone(),
        part: of.part,
        on: on.collect(),
    }
}

/// The buttons on the sheet of a report that choose from what it reads, with their sections.
pub fn beside<'a>(
    book: &'a Book,
    report: Id,
    from: &Section,
) -> impl Iterator<Item = (Id, &'a ButtonColumn)> {
    let doc = book.doc();
    let tab = doc.place(report).map(|(tab, _)| &doc.tabs[tab]);
    let sections = tab.into_iter().flat_map(|tab| tab.sections());
    let all = sections.flat_map(|section| section.buttons().iter().map(|one| (section.id, one)));
    let name = from.name.to_lowercase();
    all.filter(move |(_, button)| button.from.to_lowercase() == name)
}

/// What a pivot table needs of the slicer for one of its columns.
pub struct Wanted {
    pub report: Id,
    /// The section with the sheet where it stands.
    pub on: Id,
    pub of: Of,
    /// The number of its sheet, and its name.
    pub table: (u32, String),
    /// The number of the rows that it reads, and what the column is called there.
    pub cache: usize,
    pub source: String,
    /// The places of its values, and whether each is chosen.
    pub items: Vec<(usize, bool)>,
}

#[derive(Default)]
pub struct Slicers {
    pub files: Vec<File>,
    pub caches: Vec<String>,
    /// Names that nothing else can have.
    pub names: Vec<String>,
    /// By the section with the sheet where they are, their names.
    pub on: HashMap<Id, Vec<String>>,
    /// The path of those of each sheet.
    pub paths: HashMap<Id, String>,
    /// The sections with buttons that no pivot table has.
    pub lost: Vec<Id>,
}

/// Each lies on the grid that its buttons come after, or beside the first pivot table that it
/// filters.
pub fn write(book: &Book, wanted: &[Wanted]) -> Slicers {
    let doc = book.doc();
    let mut slicers = Slicers::default();
    let mut texts: Vec<(Id, String)> = Vec::new();
    let mut taken = HashSet::new();
    for section in doc
        .sections()
        .filter(|section| !section.buttons().is_empty())
    {
        let tab = doc.place(section.id).map(|(tab, _)| tab);
        let above = tab.into_iter().flat_map(|tab| doc.tabs[tab].sections());
        let above = above.take_while(|there| there.id != section.id);
        let grid = above.filter(|there| there.grid().is_some()).last();
        for button in section.buttons() {
            let is_of = |one: &&Wanted| {
                let question = book.pivot(one.report).map(|pivot| pivot.question.from);
                doc.place(one.report).map(|(tab, _)| tab) == tab
                    && one.of.part == button.part
                    && one.of.column.to_lowercase() == button.column.to_lowercase()
                    && question
                        .is_some_and(|from| from.to_lowercase() == button.from.to_lowercase())
            };
            let own: Vec<_> = wanted.iter().filter(is_of).collect();
            let Some(first) = own.first() else {
                if slicers.lost.last() != Some(&section.id) {
                    slicers.lost.push(section.id);
                }
                continue;
            };
            let mut name = first.source.clone();
            let mut number = 1;
            let word = |name: &str| -> String {
                let letters = name.chars();
                let letters = letters.map(|c| if c.is_alphanumeric() { c } else { '_' });
                format!("Slicer_{}", letters.collect::<String>())
            };
            while !taken.insert(word(&name).to_lowercase()) {
                number += 1;
                name = format!("{} {number}", first.source);
            }
            let cache = word(&name);
            let mut tables = String::new();
            for (sheet, table) in own.iter().map(|one| &one.table) {
                let table = Escaped(table);
                let _ = write!(tables, r#"<pivotTable tabId="{sheet}" name="{table}"/>"#);
            }
            let mut items = String::new();
            for (item, is_on) in &first.items {
                let on = if *is_on { r#" s="1""# } else { "" };
                let _ = write!(items, r#"<i x="{item}"{on}/>"#);
            }
            let path = format!(
                "xl/slicerCaches/slicerCache{}.xml",
                slicers.caches.len() + 1
            );
            slicers.files.push(File {
                path: path.clone(),
                content_type: Some("application/vnd.ms-excel.slicerCache+xml".into()),
                bytes: format!(
                    r#"{XML}<slicerCacheDefinition xmlns="{NEW}" xmlns:x="{MAIN}" name="{cache}" sourceName="{}"><pivotTables>{tables}</pivotTables><data><tabular pivotCacheId="{}"><items count="{}">{items}</items></tabular></data></slicerCacheDefinition>"#,
                    Escaped(&first.source),
                    first.cache,
                    first.items.len()
                )
                .into_bytes(),
            });
            let text = format!(
                r#"<slicer name="{0}" cache="{cache}" caption="{0}" rowHeight="234950"/>"#,
                Escaped(&name)
            );
            let on = grid.map_or(first.on, |grid| grid.id);
            match texts.iter_mut().find(|(there, _)| *there == on) {
                Some((_, all)) => *all += &text,
                None => texts.push((on, text)),
            }
            slicers.caches.push(path);
            slicers.names.push(cache);
            slicers.on.entry(on).or_default().push(name);
        }
    }
    for (number, (on, text)) in (1..).zip(texts) {
        let path = format!("xl/slicers/slicer{number}.xml");
        slicers.files.push(File {
            path: path.clone(),
            content_type: Some("application/vnd.ms-excel.slicer+xml".into()),
            bytes: format!(r#"{XML}<slicers xmlns="{NEW}" xmlns:x="{MAIN}">{text}</slicers>"#)
                .into_bytes(),
        });
        slicers.paths.insert(on, path);
    }
    slicers
}
