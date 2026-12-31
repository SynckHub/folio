//! What people do to whole slides.

use std::{collections::HashMap, ops::Range, sync::Arc};

use crate::{Attributes, Deck, Part, Slide, identity::LOOK};

impl Deck {
    /// Where each slide is in the text.
    pub fn slide_spans(&self) -> Vec<Range<usize>> {
        let mut spans = Vec::new();
        let mut at = 0;
        for part in &self.parts {
            let length = match part {
                Part::Text(_, text) | Part::Look(_, _, text) | Part::Broken(_, text, _) => {
                    text.len()
                }
                Part::Slide(slide) => {
                    let length = slide.text().len();
                    spans.push(at..at + length);
                    length
                }
            };
            at += length;
        }
        spans
    }

    /// `slide 3`, for the index of each line that is in one.
    pub fn slides_of_lines(&self) -> HashMap<usize, String> {
        let text = self.text();
        let mut names = HashMap::new();
        for (index, span) in self.slide_spans().into_iter().enumerate() {
            let name = match self.number(index) {
                Some(number) => format!("slide {number}"),
                None => "hidden slide".into(),
            };
            let first = text[..span.start].matches('\n').count();
            let count = text[span].lines().count();
            names.extend((first..first + count).map(|line| (line, name.clone())));
        }
        names
    }

    pub fn slide(&self, index: usize) -> Option<&Slide> {
        self.slides().nth(index)
    }

    pub fn slide_mut(&mut self, index: usize) -> Option<&mut Slide> {
        let slides = self.parts.iter_mut().filter_map(|part| match part {
            Part::Slide(slide) => Some(Arc::make_mut(slide)),
            _ => None,
        });
        slides.into_iter().nth(index)
    }

    fn part_of(&self, index: usize) -> Option<usize> {
        let is_slide = |(_, part): &(usize, &Part)| matches!(part, Part::Slide(_));
        let mut slides = self.parts.iter().enumerate().filter(is_slide);
        slides.nth(index).map(|(at, _)| at)
    }

    /// Puts slides, given as text, before the one with this number, or at the end, and says
    /// how many there are now of them.
    pub fn insert_slides(&mut self, index: usize, text: &str) -> usize {
        let newline = self.newline();
        let text = text.replace("\r\n", "\n").replace('\n', newline);
        let new = Deck::parse(&text).parts.into_iter();
        let mut new: Vec<_> = new.filter(|part| matches!(part, Part::Slide(_))).collect();
        for part in &mut new {
            if let Part::Slide(slide) = part {
                let slide = Arc::make_mut(slide);
                let ids: Vec<_> = slide.root.all().iter().map(|_| self.ids.next()).collect();
                slide.root.set_ids(&ids);
                slide.ids = self.ids.clone();
            }
        }
        let count = new.len();
        let at = self.part_of(index).unwrap_or(self.parts.len());
        let is_last = at == self.parts.len();
        let mut parts = Vec::new();
        for part in new {
            if is_last {
                parts.push(Part::Text(0, newline.into()));
                parts.push(part);
            } else {
                parts.push(part);
                parts.push(Part::Text(0, newline.into()));
            }
        }
        if is_last && at > 0 {
            // The line before it has an end.
            end_line(&mut self.parts[at - 1], newline);
        } else if is_last && !parts.is_empty() {
            parts.remove(0);
        }
        self.parts.splice(at..at, parts);
        self.end_lines(newline);
        self.name_parts();
        count
    }

    pub fn duplicate_slide(&mut self, index: usize) -> bool {
        let Some(slide) = self.slide(index) else {
            return false;
        };
        let text = slide.text();
        self.insert_slides(index + 1, &text) > 0
    }

    pub fn remove_slide(&mut self, index: usize) -> bool {
        let Some(at) = self.part_of(index) else {
            return false;
        };
        self.parts.remove(at);
        // The blank lines that kept it apart go with it.
        let is_blank = |part: Option<&Part>| matches!(part, Some(Part::Text(_, text)) if text.trim().is_empty());
        if is_blank(self.parts.get(at)) && at + 1 < self.parts.len() {
            self.parts.remove(at);
        } else if at == self.parts.len() && at > 0 && is_blank(self.parts.get(at - 1)) {
            self.parts.remove(at - 1);
        }
        self.name_parts();
        true
    }

    /// The slide gets this number. What stands between the slides stays there.
    pub fn move_slide(&mut self, from: usize, to: usize) -> bool {
        let before = if to > from { to + 1 } else { to };
        self.move_slides(&[from], before).is_some()
    }

    /// Puts slides, which are in order, before the one that has this number now, or behind the
    /// last one. The number that the first of them has then, if anything changes.
    pub fn move_slides(&mut self, moved: &[usize], before: usize) -> Option<usize> {
        let slots: Vec<_> = (0..).map_while(|index| self.part_of(index)).collect();
        if before > slots.len() || moved.iter().any(|index| *index >= slots.len()) {
            return None;
        }
        let stays = |range: Range<usize>| range.filter(|index| !moved.contains(index));
        let mut order: Vec<_> = stays(0..before).collect();
        let first = order.len();
        order.extend(moved);
        order.extend(stays(before..slots.len()));
        if order.is_sorted() {
            return None;
        }
        let newline = self.newline();
        let mut slides: Vec<_> = slots
            .iter()
            .map(|&at| {
                Some(std::mem::replace(
                    &mut self.parts[at],
                    Part::Text(0, String::new()),
                ))
            })
            .collect();
        for (at, from) in slots.into_iter().zip(order) {
            self.parts[at] = slides[from].take().expect("each goes to one place");
        }
        self.end_lines(newline);
        self.name_parts();
        Some(first)
    }

    /// Changes one word of how all slides look.
    pub fn set_look(&mut self, name: &str, value: Option<&str>) {
        let newline = self.newline();
        let found = self.parts.iter_mut().find_map(|part| match part {
            Part::Look(_, look, text) => Some((look, text)),
            _ => None,
        });
        let (look, text) = match found {
            Some(found) => found,
            None if value.is_none() => return,
            None => {
                let text = format!("::: look{newline}:::{newline}");
                let parts = [
                    Part::Look(LOOK, Default::default(), text),
                    Part::Text(0, newline.into()),
                ];
                self.parts.splice(0..0, parts);
                self.name_parts();
                match &mut self.parts[0] {
                    Part::Look(_, look, text) => (look, text),
                    _ => unreachable!(),
                }
            }
        };
        let was = look.clone();
        match value {
            Some(value) => look.set(name, Some(value)),
            None => look.remove(name),
        }
        if *look != was {
            write_look(look, text, newline);
        }
    }

    pub(crate) fn newline(&self) -> &'static str {
        let is_windows = |part: &Part| match part {
            Part::Text(_, text) | Part::Look(_, _, text) | Part::Broken(_, text, _) => {
                text.contains("\r\n")
            }
            Part::Slide(slide) => slide.newline == "\r\n",
        };
        if self.parts.iter().any(is_windows) {
            "\r\n"
        } else {
            "\n"
        }
    }

    /// Only the last line of the file can be without an end.
    fn end_lines(&mut self, newline: &str) {
        let last = self.parts.len().saturating_sub(1);
        for part in &mut self.parts[..last] {
            end_line(part, newline);
        }
    }
}

/// Writes the first line of the look anew.
pub(crate) fn write_look(look: &Attributes, text: &mut String, newline: &str) {
    let rest = text.find('\n').map_or("", |end| &text[end + 1..]);
    let words = if look.is_empty() {
        String::new()
    } else {
        format!(" {}", look.write())
    };
    *text = format!("::: look{words}{newline}{rest}");
}

pub(crate) fn end_line(part: &mut Part, newline: &str) {
    let text = match part {
        Part::Text(_, text) | Part::Look(_, _, text) | Part::Broken(_, text, _) => text,
        Part::Slide(slide) if slide.tail.ends_with('\n') => return,
        Part::Slide(slide) => &mut Arc::make_mut(slide).tail,
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(newline);
    }
}
