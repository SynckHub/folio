//! Writes a slide with the bytes of everything that did not change.

use crate::{
    Deck, Id, Kind, Part, Slide, Thing,
    deck::Was,
    parse::{indent_of, is_blank, is_not_text, is_row},
};

impl Deck {
    pub fn text(&self) -> String {
        self.parts.iter().map(Part::text).collect()
    }
}

impl Part {
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Text(_, text) | Self::Look(_, _, text) | Self::Broken(_, text, _) => text.clone(),
            Self::Slide(slide) => slide.text(),
        }
    }
}

/// What a thing without a head is next to.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Bare {
    Title,
    Text,
    Table,
}

/// The lines of a thing that stands outside of a slide, without their endings.
pub fn write_thing(thing: &Thing) -> Vec<String> {
    let mut root = Thing::new(Kind::Slide);
    root.things.push(thing.clone());
    let alone = Slide {
        root,
        head: String::new(),
        was: Default::default(),
        tail: String::new(),
        newline: "\n",
        ids: Default::default(),
    };
    let mut text = String::new();
    alone.write_things(&alone.root, "", true, &mut text);
    text.lines().map(str::to_owned).collect()
}

impl Slide {
    pub fn text(&self) -> String {
        let mut text = match self.root.attributes == self.was {
            true => self.head.clone(),
            false => {
                let head = spell_head(&self.root);
                head + self.newline
            }
        };
        self.write_things(&self.root, "", true, &mut text);
        text + &self.tail
    }

    fn write_things(&self, of: &Thing, indent: &str, is_same_place: bool, text: &mut String) {
        let ids: Vec<Id> = of.things.iter().map(|thing| thing.id).collect();
        let was = |thing: &&Thing| thing.was.as_ref().map(|was| was.indent.clone());
        let is_root = of.kind == Kind::Slide;
        let had = of.was.as_ref().map_or(&[][..], |was| &was.things);
        // The spaces before what stands there already, if they are all the same.
        let there = of.things.iter().filter(|thing| had.contains(&thing.id));
        let mut spaces: Vec<_> = there.filter_map(|thing| was(&thing)).collect();
        spaces.dedup();
        let standard = match is_root {
            true => String::new(),
            false => format!("{indent}  "),
        };
        // Uneven spaces mean the same only as long as nobody touches what they are
        // before: a new head could take in the next thing.
        let is_untouched = |thing: &Thing| {
            thing.was.as_ref().is_some_and(|was| {
                was.kind == thing.kind
                    && was.attributes == thing.attributes
                    && was.lines == thing.lines
                    && !(was.is_bare && !thing.things.is_empty())
            })
        };
        let is_even = spaces.len() < 2;
        let is_as_it_was =
            is_same_place && ids == had && (is_even || of.things.iter().all(is_untouched));
        let inner = match &spaces[..] {
            [one] if is_same_place => one.clone(),
            _ => standard,
        };
        // Rows right below the head or the rows of a table would be its own.
        let mut previous = (of.kind == Kind::Table).then_some(Bare::Table);
        for (index, thing) in of.things.iter().enumerate() {
            let own = match (&thing.was, is_as_it_was) {
                (Some(was), true) => &was.indent,
                _ => &inner,
            };
            let place = Neighbours {
                root_index: is_root.then_some(index),
                previous,
                has_blank_line: thing.was.as_ref().is_some_and(|was| !was.before.is_empty()),
                is_as_it_was,
            };
            previous = self.write_thing(thing, own, place, text);
        }
    }

    fn write_thing(
        &self,
        thing: &Thing,
        indent: &str,
        place: Neighbours,
        text: &mut String,
    ) -> Option<Bare> {
        let was = thing.was.as_ref();
        text.push_str(was.map_or("", |was| &was.before));
        let same = was.filter(|was| {
            was.kind == thing.kind
                && was.attributes == thing.attributes
                && (!was.is_bare || place.can_be_bare(thing, indent))
        });
        let bare = match same {
            Some(was) => was.is_bare,
            None => place.can_be_bare(thing, indent),
        };
        let is_same_place = was.is_some_and(|was| {
            // A line that goes less far than the first could end up in another thing.
            let is_even = |line: &String| indent_of(line).1 >= indent_of(indent).1;
            was.indent == indent
                && (!was.is_bare || place.is_as_it_was || was.raw.iter().all(is_even))
        });
        let head = usize::from(was.is_some_and(|was| !was.is_bare));
        if !bare {
            match same {
                Some(was) if is_same_place => text.push_str(&was.raw[0]),
                Some(was) => {
                    text.push_str(indent);
                    text.push_str(was.raw[0].trim_start_matches([' ', '\t']));
                }
                None => {
                    text.push_str(indent);
                    text.push_str(&spell_head(thing));
                    text.push_str(self.newline);
                }
            }
        } else if place.needs_blank_line(thing) {
            text.push_str(self.newline);
        }
        let stays = is_same_place && was.is_some_and(|was| was.is_bare == bare);
        let own = match (bare, stays.then(|| was.and_then(first_indent)).flatten()) {
            (true, _) => indent.to_owned(),
            (false, Some(spaces)) => spaces,
            (false, None) => format!("{indent}  "),
        };
        let marker = match thing.kind {
            Kind::Title if bare => "# ",
            Kind::Subtitle if bare => "## ",
            _ => "",
        };
        // Lines at the start and the end that say the same keep their bytes.
        let old = was.map_or(&[][..], |was| &was.lines);
        let new = &thing.lines;
        let shared = |pairs: &mut dyn Iterator<Item = (&String, &String)>| {
            pairs.take_while(|(old, new)| old == new).count()
        };
        let start = shared(&mut old.iter().zip(new));
        let most = old.len().min(new.len()) - start;
        let end = shared(&mut old.iter().rev().zip(new.iter().rev())).min(most);
        for (index, line) in new.iter().enumerate() {
            let from_end = new.len() - index;
            let old_index = if index < start {
                Some(index)
            } else if from_end <= end {
                Some(old.len() - from_end)
            } else {
                None
            };
            let raw = old_index.and_then(|index| Some(&was?.raw[head + index]));
            match raw {
                Some(raw) if stays => text.push_str(raw),
                _ if line.is_empty() && marker.is_empty() => text.push_str(self.newline),
                _ => {
                    text.push_str(&own);
                    text.push_str(marker);
                    text.push_str(line);
                    text.push_str(self.newline);
                }
            }
        }
        self.write_things(thing, indent, is_same_place, text);
        let kind = match thing.kind {
            Kind::Title | Kind::Subtitle => Bare::Title,
            Kind::Table => Bare::Table,
            _ => Bare::Text,
        };
        bare.then_some(kind)
    }
}

/// The spaces before the first line below a head.
fn first_indent(was: &Was) -> Option<String> {
    let line = was.raw.iter().skip(1).find(|line| !is_blank(line))?;
    let end = line.find(|c| c != ' ' && c != '\t')?;
    Some(line[..end].into())
}

fn spell_head(thing: &Thing) -> String {
    let head = thing.kind.head();
    match thing.attributes.is_empty() {
        true => head,
        false => format!("{head} {}", thing.attributes.write()),
    }
}

struct Neighbours {
    /// Its place, if it stands directly in the slide.
    root_index: Option<usize>,
    previous: Option<Bare>,
    has_blank_line: bool,
    /// All that stands with it there is what it was.
    is_as_it_was: bool,
}

impl Neighbours {
    /// Whether it is read as the same thing without a head.
    fn can_be_bare(&self, thing: &Thing, indent: &str) -> bool {
        let lines = &thing.lines;
        if !thing.attributes.is_empty() || !thing.things.is_empty() || lines.is_empty() {
            return false;
        }
        let is_first = self.root_index == Some(0);
        let is_second = self.root_index == Some(1)
            && self.previous == Some(Bare::Title)
            && !self.has_blank_line;
        match thing.kind {
            Kind::Title => is_first && lines.len() == 1,
            Kind::Subtitle => is_second && lines.len() == 1,
            Kind::Table => lines.iter().all(|line| is_row(line)),
            Kind::Text => {
                // Without spaces before it, `:::` ends the slide.
                let ends = |line: &String| indent.is_empty() && line.starts_with(":::");
                !lines.iter().any(|line| is_not_text(line) || ends(line))
                    && !lines[0].starts_with([' ', '\t'])
                    && !(is_first && lines[0].starts_with("# "))
                    && !(is_second && lines[0].starts_with("## "))
            }
            _ => false,
        }
    }

    /// Two texts, or two tables, would be read as one.
    fn needs_blank_line(&self, thing: &Thing) -> bool {
        let same = match thing.kind {
            Kind::Text => Bare::Text,
            Kind::Table => Bare::Table,
            _ => return false,
        };
        self.previous == Some(same) && !self.has_blank_line
    }
}
