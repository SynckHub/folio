//! Cells that a person copied in Excel. Beside a page and a text, Excel gives the whole workbook
//! and says which of its cells were copied, so that nothing about them is lost.

use std::{
    io::{Cursor, Read as _},
    ops::RangeInclusive,
};

use sheet_core::{Block, Book, Clip, Id};
use sheet_format::{Cells, MAX_COLUMNS, MAX_ROWS, TabFile};

use crate::{import, old};

/// Cells of Excel with the workbook that they are from.
pub struct FromExcel {
    pub clip: Clip,
    pub book: Book,
    /// Its sheets as they are written.
    pub files: Vec<TabFile>,
    /// The pictures of the workbook, by their paths in a folio.
    pub pictures: Vec<(String, Vec<u8>)>,
}

/// Reads `file`, which is a compound file with the workbook in it, and `about`, the description of
/// an object, which says where the cells are in it. None if they are not cells, or if Excel gives
/// them in a way that is not read here. `size` is how many rows and columns the copied text can
/// have, since some versions end it with a new line.
pub fn read_copied(
    file: &[u8],
    about: &[u8],
    size: (RangeInclusive<usize>, usize),
    is_taken: &dyn Fn(&str) -> bool,
) -> Option<FromExcel> {
    let (sheet, area) = source(about)?;
    let mut file = cfb::CompoundFile::open(Cursor::new(file)).ok()?;
    let mut bytes = Vec::new();
    // A workbook in the old form of Excel is in another stream, and is smaller.
    let mut last = (MAX_ROWS, MAX_COLUMNS);
    if let Ok(mut stream) = file.open_stream("/Package") {
        stream.read_to_end(&mut bytes).ok()?;
    } else {
        let mut stream = file.open_stream("/Workbook").ok()?;
        stream.read_to_end(&mut bytes).ok()?;
        bytes = old::as_new(&bytes)?;
        last = (1 << 16, 1 << 8);
    }
    let mut read = import::read(&bytes, is_taken, true, &[]).ok()?;
    let tab = read.sheets.iter().position(|name| is_of(&sheet, name))?;
    let id = grid_of(&read.book, tab)?;
    let whole = (
        area.row == 1 && area.last_row >= last.0,
        area.column == 1 && area.last_column >= last.1,
    );
    let (rows, columns) = read.book.section(id).ok()?.size();
    let cells = area.common(&Cells {
        row: 1,
        column: 1,
        last_row: rows,
        last_column: columns,
    })?;
    let mut clip = read.book.copy_outside(id, cells).ok()?;
    clip.whole = whole;
    // Excel leaves out the rows that a filter hides, and the text has only what is left.
    let shown = clip.lines.iter().filter(|line| !line.hidden).count();
    if !size.0.contains(&clip.rows.len()) && size.0.contains(&shown) {
        let hidden: Vec<bool> = clip.lines.iter().map(|line| line.hidden).collect();
        clip.keep(|row| !hidden[row], |_| true);
    } else if cells == area && (!size.0.contains(&clip.rows.len()) || size.1 != clip.columns.len())
    {
        // Several places that were chosen together.
        return None;
    }
    Some(FromExcel {
        clip,
        files: read.book.files().ok()?,
        book: read.book,
        pictures: read.pictures,
    })
}

fn grid_of(book: &Book, tab: usize) -> Option<Id> {
    let blocks = &book.doc().tabs.get(tab)?.blocks;
    blocks.iter().find_map(|block| match block {
        Block::Section(section) => Some(section.id),
        _ => None,
    })
}

/// `Terms!R4C1:R20C5`, from the description of an object.
fn source(about: &[u8]) -> Option<(String, Cells)> {
    let number = |at: usize| Some(u32::from_le_bytes(about.get(at..at + 4)?.try_into().ok()?));
    let words = about.get(number(48)? as usize..)?.chunks_exact(2);
    let words = words.map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    let words: Vec<u16> = words.take_while(|unit| *unit != 0).collect();
    let text = String::from_utf16(&words).ok()?;
    let (sheet, cells) = text.rsplit_once('!')?;
    // `[Book.xlsx]Terms`
    let sheet = sheet_core::unquote(sheet);
    let sheet = match sheet.starts_with('[') {
        true => sheet.split_once(']')?.1.to_owned(),
        false => sheet,
    };
    Some((sheet, area(cells)?))
}

/// Whether a place is in a sheet. Windows can have the whole name of the file before it:
/// `C:\Plans\Book.xlsx!Terms`, or `!Terms` if it has none yet.
fn is_of(place: &str, sheet: &str) -> bool {
    let (place, sheet) = (place.to_lowercase(), sheet.to_lowercase());
    let quoted = format!("'{}'", sheet.replace('\'', "''"));
    place == sheet
        || [sheet, quoted].iter().any(|sheet| {
            let before = place.strip_suffix(sheet.as_str());
            before.is_some_and(|before| before.ends_with('!'))
        })
}

/// `R4C1:R20C5`, `C1:C3` or `R1:R1048576`.
fn area(text: &str) -> Option<Cells> {
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    let corner = |text: &str| -> Option<(Option<u32>, Option<u32>)> {
        let (row, column) = match text.split_once('C') {
            Some((row, column)) => (row, Some(column.parse().ok()?)),
            None => (text, None),
        };
        let row = match row {
            "" => None,
            row => Some(row.strip_prefix('R')?.parse().ok()?),
        };
        Some((row, column))
    };
    let (first, last) = (corner(first)?, corner(last)?);
    Some(Cells {
        row: first.0.unwrap_or(1),
        column: first.1.unwrap_or(1),
        last_row: last.0.unwrap_or(MAX_ROWS),
        last_column: last.1.unwrap_or(MAX_COLUMNS),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoAssets;
    impl folio_format::Resources for NoAssets {
        fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    /// The description of an object, as Excel writes it.
    fn about(text: &str) -> Vec<u8> {
        let mut about = vec![0; 52];
        about[48] = 52;
        about.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        about.extend([0, 0]);
        about
    }

    #[test]
    fn copied_cells_come_with_their_workbook() {
        use std::io::Write as _;
        let book = Book::open(&[TabFile {
            name: "Plan".into(),
            text: "::: grid Plan {rows=3 columns=3}\nA:A {hidden}\n2:2 {hidden}\n\n\
                   | 1 | 2 | =A1+B1\n| 4 | 5 | =A2+B2\n| 7 | 8 | =A3+B3\n:::\n"
                .into(),
            ..TabFile::default()
        }]);
        let workbook = crate::export(&book, &NoAssets, &[]).unwrap().bytes;
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        file.create_stream("/Package")
            .unwrap()
            .write_all(&workbook)
            .unwrap();
        let file = file.into_inner().into_inner();
        let read = |place: &str, size| {
            let read = read_copied(&file, &about(place), size, &|_| false)?;
            let rows = read.clip.rows.iter();
            let last = rows.map(|row| row.last().unwrap().input.write());
            Some((last.collect::<Vec<_>>().join(" "), read.clip.whole))
        };
        let all = |text: &str, whole| Some((text.to_owned(), whole));
        assert_eq!(
            read("Plan!R1:R1048576", (3..=3, 3)),
            all("=A1+B1 =A2+B2 =A3+B3", (true, true))
        );
        assert_eq!(
            read("Plan!R1C2:R3C3", (3..=4, 2)),
            all("=A1+B1 =A2+B2 =A3+B3", (false, false))
        );
        // A filter hides the second row, and then the formulas would be about other rows.
        assert_eq!(
            read("Plan!R1C2:R3C3", (2..=2, 2)),
            all("3 15", (false, false))
        );
        assert_eq!(
            read("C:\\Plans\\My plan.xlsx!Plan!R3C3", (1..=1, 1)),
            all("=A3+B3", (false, false))
        );
        assert_eq!(read("Plan!R1C2:R3C3", (1..=1, 2)), None);
        assert_eq!(read("Other!R1C1", (1..=1, 1)), None);
    }

    /// What Excel for Mac gives for cells of a workbook that it saved in its old form.
    #[test]
    fn copied_cells_of_an_old_workbook_are_all_there() {
        let file = include_bytes!("../tests/fixtures/copied-from-old.xls");
        let mut bytes = Vec::new();
        let mut parts = cfb::CompoundFile::open(Cursor::new(&file[..])).unwrap();
        let mut stream = parts.open_stream("/Workbook").unwrap();
        stream.read_to_end(&mut bytes).unwrap();
        let mut read = import::read(&old::as_new(&bytes).unwrap(), &|_| false, true, &[]).unwrap();
        assert!(read.report.different.is_empty());
        let mut text = String::new();
        for file in read.book.files().unwrap() {
            text += &file.text;
            for thread in file.comments {
                let comment = &thread.comments[0];
                text += &format!("{}: {}\n", comment.author, comment.text);
            }
        }
        assert_eq!(text, include_str!("../tests/fixtures/copied-from-old.txt"));

        let read = |place: &str, size| read_copied(file, &about(place), size, &|_| false);
        let clip = read("Plan!R1C1:R24C7", (24..=25, 7)).unwrap().clip;
        assert!(clip.columns[2].hidden);
        assert_eq!(clip.rows[1][3].input.write(), "=B2*2");
        let clip = read("Plan!C2:C4", (24..=25, 3)).unwrap().clip;
        assert_eq!((clip.rows.len(), clip.whole), (24, (true, false)));
        // One with a password.
        assert!(old::as_new(&[&bytes[..20], &[0x2F, 0, 0, 0], &bytes[20..]].concat()).is_none());
        // Whatever is wrong in a file, there is an answer.
        for end in (0..bytes.len()).step_by(97) {
            old::as_new(&bytes[..end]);
            let mut other = bytes.clone();
            other[end] ^= 0xFF;
            old::as_new(&other);
        }
    }

    #[test]
    fn the_place_of_copied_cells_is_read() {
        let read = |text: &str| {
            let (sheet, cells) = source(&about(text)).unwrap();
            (sheet, cells.to_string())
        };
        for (text, sheet, cells) in [
            ("Forecast!R4C1:R20C5", "Forecast", "A4:E20"),
            ("'Jan''s plan'!R2C3", "Jan's plan", "C2"),
            ("'[Book 1.xlsx]A!b'!R1C1:R2C2", "A!b", "A1:B2"),
            ("Forecast!R1:R1048576", "Forecast", "A1:XFD1048576"),
            ("Forecast!C2:C3", "Forecast", "B1:C1048576"),
        ] {
            assert_eq!(read(text), (sheet.into(), cells.into()), "{text}");
        }
        assert!(source(&[0; 20]).is_none());
        assert!(is_of("!Terms", "terms") && is_of("C:\\a.xlsx!'Jan''s plan'", "Jan's plan"));
        assert!(!is_of("My terms", "terms"));
    }
}
