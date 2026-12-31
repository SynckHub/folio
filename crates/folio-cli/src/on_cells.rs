//! What lies on the cells of the grids and is not seen as somebody meant it.
use folio_format::Resources;
use folio_print::{Over, OverPlace, Rect, check_over};
use sheet_core::{
    Block, Book, Id, OnCells,
    over::{Axes, Lies, lies},
};
use sheet_links::windows::{ENGLISH, on_cells};

const POINTS: f32 = 0.75;

fn all(book: &Book) -> impl Iterator<Item = (Id, OnCells)> {
    let blocks = book.doc().tabs.iter().flat_map(|tab| &tab.blocks);
    let grids = blocks.filter_map(|block| match block {
        Block::Section(section) => section.grid().map(|_| section.id),
        _ => None,
    });
    grids.flat_map(|id| book.things(id).into_iter().map(move |on| (id, on)))
}

pub fn check(book: &Book, resources: &dyn Resources) -> Vec<String> {
    let mut lines = Vec::new();
    for (id, on) in all(book) {
        let [columns, rows] = book.axes(id);
        let axes = Axes {
            columns: &columns,
            rows: &rows,
        };
        let Some(lies) = lies(axes, &on, 1.) else {
            continue;
        };
        let seen = on_cells(book, &on.thing, ENGLISH);
        // The sheets say already that its cells are not there.
        if matches!(seen, Some(Err(_))) {
            continue;
        }
        let point = |(x, y): (f64, f64)| (x as f32 * POINTS, y as f32 * POINTS);
        let [left, top, right, bottom] = lies.room();
        let (from, to) = (point((left, top)), point((right, bottom)));
        let place = match lies {
            Lies::Line(from, to) => OverPlace::Line([from, to].map(point)),
            Lies::Room(..) => OverPlace::Room(Rect {
                left: from.0,
                top: from.1,
                width: to.0 - from.0,
                height: to.1 - from.1,
            }),
        };
        let over = Over {
            thing: on.thing.clone(),
            place,
            seen,
        };
        let name = book.place_name((id, on.at.row, on.at.column));
        let found = check_over(&over, resources).into_iter();
        lines.extend(found.map(|message| format!("{name}: {message}")));
    }
    lines
}
