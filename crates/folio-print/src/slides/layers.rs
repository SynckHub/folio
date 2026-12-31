//! A slide in pictures that lie on each other, so that what moves in a presentation has its own.

use slide_format::{Deck, Id, Thing};

use super::{Layout, layout_slide};
use crate::{
    PrintError, PrintLayout, Rect, Resources,
    pagination::{Content, Item, Page},
    pdf,
};

/// Whose what is painted from here on is, up to the next one.
#[derive(Clone, Debug)]
pub(crate) struct Mark {
    pub from: usize,
    pub of: Option<(Id, Option<usize>)>,
    pub rect: Rect,
}

impl Mark {
    /// What belongs to the slide.
    pub fn ground(page: &Page) -> Self {
        Self {
            from: page.items.len(),
            of: None,
            rect: Rect::default(),
        }
    }
}

/// One picture of a slide.
#[derive(Clone, Debug)]
pub struct Layer {
    /// The thing that moves, with the one of its paragraphs if they do not move together.
    pub of: Option<(Id, Option<usize>)>,
    /// Its room, in points from the corner of the slide.
    pub rect: Rect,
}

/// The first one is the ground, and each lies on those before it.
pub struct SlideLayers {
    pub layers: Vec<Layer>,
    pub size: (f32, f32),
    print: PrintLayout,
}

impl SlideLayers {
    /// How many pictures it has, which is one if nothing moves.
    #[expect(clippy::len_without_is_empty, reason = "there is always the ground")]
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    /// The ground has no holes, and what lies on it is clear where nothing is painted.
    pub fn rasterize(&self, layer: usize, scale: f32) -> Result<image::RgbaImage, PrintError> {
        match layer {
            0 => pdf::rasterize(&self.print, 0, scale),
            _ => pdf::rasterize_clear(&self.print, layer, scale),
        }
    }
}

/// Whether some paragraphs of it do not move with the others.
pub(super) fn moves_by_paragraph(thing: &Thing) -> bool {
    let motions = thing.motions();
    let mut motions = motions.iter().flat_map(|(_, motions)| motions);
    motions.any(|motion| motion.one_by_one)
}

impl Layout<'_> {
    /// What a thing holds moves with it, unless it does something itself.
    pub(super) fn mark(&mut self, thing: &Thing, page: &Page) {
        if self.is_over {
            self.marks.push(Mark {
                from: page.items.len(),
                of: Some((thing.id, None)),
                rect: Rect::default(),
            });
            return;
        }
        let mut mover = thing;
        while !mover.has_motion() {
            match self.slide.root.parent_of(mover.id) {
                Some((of, _)) if of.id != self.slide.root.id => mover = of,
                _ => {
                    self.marks.push(Mark::ground(page));
                    return;
                }
            }
        }
        let first = moves_by_paragraph(mover) && mover.paragraphs().len() > 1;
        let placed = self.things.iter().find(|placed| placed.id == mover.id);
        self.marks.push(Mark {
            from: page.items.len(),
            of: Some((mover.id, first.then_some(0))),
            rect: placed.map_or(Rect::default(), |placed| placed.rect),
        });
    }
}

/// The slide with this number, from zero, for somebody who presents it.
pub fn slide_layers(
    deck: &Deck,
    index: usize,
    resources: &dyn Resources,
) -> Result<SlideLayers, PrintError> {
    let mut out = layout_slide(deck, index, resources, &[], None)?;
    let slide = out.slides.pop().ok_or(PrintError::PageIndex(index))?;
    let mut print = out.print;
    let mut whole = print.pages.pop().ok_or(PrintError::PageIndex(index))?;
    let mut marks = slide.marks.into_iter().peekable();
    let mut layers = vec![Layer {
        of: None,
        rect: slide.bounds,
    }];
    let mut pages = vec![Vec::new()];
    // The forms and turns that are not over yet.
    let mut open: Vec<Item> = Vec::new();
    for (at, item) in std::mem::take(&mut whole.items).into_iter().enumerate() {
        while let Some(mark) = marks.next_if(|mark| mark.from <= at) {
            // Of two that start at the same place only the last one has something.
            if marks.peek().is_some_and(|next| next.from <= at) {
                continue;
            }
            let last = layers.last_mut().expect("the ground");
            if last.of == mark.of {
                last.rect = last.rect.union(mark.rect);
                continue;
            }
            pages
                .last_mut()
                .expect("the ground")
                .extend(open.iter().map(|_| end()));
            pages.push(open.clone());
            layers.push(Layer {
                of: mark.of,
                rect: if mark.of.is_none() {
                    slide.bounds
                } else {
                    mark.rect
                },
            });
        }
        match item.content {
            Content::Turned(_) | Content::Mirrored(..) | Content::Cut(_) | Content::Faded(_) => {
                open.push(item.clone())
            }
            Content::End => {
                open.pop();
            }
            _ => {}
        }
        pages.last_mut().expect("the ground").push(item);
    }
    let setup = whole.setup;
    print.running = pages.iter().map(|_| Default::default()).collect();
    print.pages = pages
        .into_iter()
        .map(|items| Page {
            setup,
            items,
            ..Page::default()
        })
        .collect();
    Ok(SlideLayers {
        layers,
        size: slide.size,
        print,
    })
}

fn end() -> Item {
    Item {
        x: 0.,
        y: 0.,
        scale: 1.,
        content: Content::End,
    }
}
