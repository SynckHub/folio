//! Places as another copy of the book finds them too, and all that one can read
//! there.

use std::{ops::Range, sync::Arc};

use sheet_format::Cells;

use crate::{
    book::Book,
    doc::{Block, Section},
};

/// It says the sheet by its file and the section by its name.
#[derive(Clone, Debug, PartialEq)]
pub enum Spot {
    Sheet(Arc<str>),
    Cells(Arc<str>, Cells),
    /// Where it is in the text of a block.
    Text(Arc<str>, usize, Range<usize>),
}

/// A line of a text, or a row with what its cells show.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub text: String,
    /// What each part of the text is.
    pub spots: Vec<(Range<usize>, Spot)>,
}

/// The lines of a text.
fn read_lines(text: &str, file: &Arc<str>, block: usize, passages: &mut Vec<Passage>) {
    for line in text.lines() {
        // The mark of a heading is not a word in it.
        let line = line.trim_start_matches('#').trim();
        if line.is_empty() {
            continue;
        }
        let start = line.as_ptr() as usize - text.as_ptr() as usize;
        let spot = Spot::Text(Arc::clone(file), block, start..start + line.len());
        passages.push(Passage {
            text: line.into(),
            spots: vec![(0..line.len(), spot)],
        });
    }
}

/// Between two cells of a row.
pub(crate) const BESIDE: &str = " · ";

impl Book {
    /// Everything that one can read, sheet by sheet with their files.
    pub fn passages(&self) -> Vec<(String, Vec<Passage>)> {
        let sheets = self.doc.tabs.iter().map(|tab| {
            let file: Arc<str> = tab.file.as_str().into();
            let mut passages = Vec::new();
            for (index, block) in tab.blocks.iter().enumerate() {
                match block {
                    Block::Space(_) => {}
                    Block::Broken(text, _) => read_lines(text, &file, index, &mut passages),
                    Block::Section(section) => match section.words() {
                        Some(text) => read_lines(text, &file, index, &mut passages),
                        None => self.read_section(section, &mut passages),
                    },
                }
            }
            (tab.file.clone(), passages)
        });
        sheets.collect()
    }

    fn read_section(&self, section: &Section, passages: &mut Vec<Passage>) {
        let name: Arc<str> = section.name.as_str().into();
        let (rows, columns) = section.size();
        for row in 1..=rows {
            let mut passage = Passage {
                text: String::new(),
                spots: Vec::new(),
            };
            for column in 1..=columns {
                let shown = self.shown_text(section.id, row, column);
                if shown.is_empty() {
                    continue;
                }
                if !passage.text.is_empty() {
                    passage.text += BESIDE;
                }
                let start = passage.text.len();
                passage.text += &shown;
                let spot = Spot::Cells(Arc::clone(&name), Cells::cell(row, column));
                passage.spots.push((start..passage.text.len(), spot));
            }
            if !passage.spots.is_empty() {
                passages.push(passage);
            }
        }
    }
}
