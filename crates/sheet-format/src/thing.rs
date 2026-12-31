//! What lies on the cells of a grid: charts, pictures, texts and lines. They are written as on a
//! slide, and their place is in cells.

use slide_format::{Kind, Thing};

use crate::area::Cells;

/// Whether a line of a grid starts one.
pub(crate) fn is_thing(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with('[') || line.starts_with("![")
}

/// Reads the one that starts on the first line, and says how many lines it has.
pub(crate) fn read(lines: &[&str], number: usize) -> Result<(Thing, usize), String> {
    let read = slide_format::read_thing(lines, number);
    let (thing, count) = read.ok_or_else(|| {
        format!(
            "`{}` cannot be read: write `[window A1:D8] {{show=column at=F2:L18}}`, `[text] {{at=B2:D4}}`, `[line] {{at=B3 to=E9}}` or `![what it shows](assets/photo.jpg) {{at=B2}}`",
            lines[0].trim()
        )
    })?;
    let head = lines[0].trim();
    if place(&thing).is_none() {
        let example = match thing.kind {
            Kind::Line => "{at=B3 to=E9}",
            _ => "{at=F2:L18}",
        };
        return Err(format!(
            "`{head}` has no place: say which cells it lies on, `{example}`"
        ));
    }
    Ok((thing, count))
}

/// The cells that it lies on. Those of a line are where it starts and where it ends.
pub fn place(thing: &Thing) -> Option<(Cells, Option<Cells>)> {
    let cells = |name| Cells::parse(thing.attributes.get(name)?);
    match thing.kind {
        Kind::Line => Some((cells("at")?, Some(cells("to")?))),
        _ => Some((cells("at")?, None)),
    }
}

/// Puts it on other cells, and leaves its spelling if they are the same.
pub fn set_place(thing: &mut Thing, at: Cells, to: Option<Cells>) {
    let now = place(thing);
    if now.is_none_or(|(now, _)| now != at) {
        thing.attributes.set("at", Some(&at.to_string()));
    }
    if let Some(to) = to
        && now.is_none_or(|(_, now)| now != Some(to))
    {
        thing.attributes.set("to", Some(&to.to_string()));
    }
}
