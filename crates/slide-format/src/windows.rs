//! The windows of a presentation: what they ask of the sheets, and how they follow new names.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use folio_format::{Show, Window, WindowSeries, Words, check_chart_word, check_series_word};

use crate::{Deck, Kind, Part, Slide, Thing, target};

impl Thing {
    /// What it asks of the sheets, if it is a window.
    pub fn window(&self) -> Option<Window> {
        let Kind::Window(from) = &self.kind else {
            return None;
        };
        let columns = self.attributes.get("columns").and_then(target::columns);
        let columns = columns.unwrap_or_default().into_iter();
        let words = |thing: &Thing, is_right: &dyn Fn(&str, Option<&str>) -> bool| -> Words {
            let all = thing.attributes.iter();
            let known = all.filter(|(name, value)| is_right(name, *value));
            known
                .map(|(name, value)| (name.to_owned(), value.map(str::to_owned)))
                .collect()
        };
        let series = self.things.iter().filter_map(|thing| match &thing.kind {
            Kind::Series(from) => Some(WindowSeries {
                from: from.clone(),
                words: words(thing, &|name, value| {
                    check_series_word(name, value).is_some_and(|word| word.is_ok())
                }),
            }),
            _ => None,
        });
        Some(Window {
            from: from.clone(),
            columns: columns.map(str::to_owned).collect(),
            show: self.attributes.get("show").and_then(Show::from_name),
            words: words(self, &|name, value| {
                check_chart_word(name, value).is_some_and(|word| word.is_ok())
            }),
            series: series.collect(),
        })
    }

    /// Goes through the places of the sheets that a window and its series name, each as a formula
    /// writes it, and gives those their new names that `new` has one for. The columns are among
    /// them, as `Payments[Total]`. True if there was one.
    pub fn rename_places(&mut self, new: &mut dyn FnMut(&str) -> Option<String>) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        let mut is_new = false;
        let section = section(&window.from);
        let columns = window.columns.iter().map(|name| {
            let now = new(&format!("{section}[{name}]"));
            let now = now.as_deref().and_then(column_of).map(str::to_owned);
            now.unwrap_or_else(|| name.clone())
        });
        let columns: Vec<_> = columns.collect();
        if columns != window.columns {
            let names = columns.iter().map(|name| match name.contains(',') {
                true => format!("[{name}]"),
                false => name.clone(),
            });
            let names = names.collect::<Vec<_>>().join(", ");
            self.attributes.set("columns", Some(&names));
            is_new = true;
        }
        // The section itself comes last: the names above are those of its columns.
        let mut place = |thing: &mut Thing, name: &str, is_cell: bool| {
            let Some(old) = thing.attributes.get(name) else {
                return;
            };
            let from = match is_cell {
                // Without `=` it is a text.
                true => old.strip_prefix('='),
                false => Some(old).filter(|old| *old != "none"),
            };
            if let Some(now) = from.and_then(&mut *new) {
                let now = if is_cell { format!("={now}") } else { now };
                thing.attributes.set(name, Some(&now));
                is_new = true;
            }
        };
        place(self, "title", true);
        place(self, "labels", false);
        place(self, "names", false);
        for thing in &mut self.things {
            if matches!(thing.kind, Kind::Series(_)) {
                place(thing, "name", true);
                place(thing, "labels", false);
            }
        }
        for thing in &mut self.things {
            if let Kind::Series(from) = &mut thing.kind
                && let Some(now) = new(from)
            {
                *from = now;
                is_new = true;
            }
        }
        if !window.from.is_empty()
            && let Some(now) = new(&window.from)
        {
            self.kind = Kind::Window(now);
            is_new = true;
        }
        is_new
    }

    /// The places that a window and its marks name, each as a formula writes it.
    fn sources(&self, is_grid: &dyn Fn(&str) -> bool) -> Vec<String> {
        let Some(window) = self.window() else {
            return Vec::new();
        };
        let section = section(&window.from);
        let mut sources = Vec::new();
        for on in self
            .things
            .iter()
            .filter_map(|mark| mark.attributes.get("on"))
        {
            if is_address(on) && is_grid(&window.from) {
                sources.push(format!("{section}!{on}"));
            } else if let Some(target) = target::Target::read(on) {
                let spots = target.spots();
                let columns = spots.filter_map(|spot| spot.column.as_ref());
                sources.extend(columns.map(|name| format!("{section}[{name}]")));
            }
        }
        self.clone().rename_places(&mut |place| {
            sources.push(place.to_owned());
            None
        });
        sources
    }

    /// Gives them their new names. What is gone keeps its name, and `check` reports it.
    fn rename(&mut self, renames: &BTreeMap<String, String>) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        let section = section(&window.from);
        let mut is_new = false;
        let column = |name: &str| {
            let new = renames.get(&format!("{section}[{name}]"))?;
            column_of(new).map(str::to_owned)
        };
        for mark in &mut self.things {
            let Some(on) = mark.attributes.get("on") else {
                continue;
            };
            let now = if is_address(on) {
                let new = renames.get(&format!("{section}!{on}"));
                let new = new.and_then(|new| new.rsplit_once('!'));
                new.map(|(_, cells)| cells.to_owned())
                    .filter(|cells| is_address(cells))
            } else {
                target::Target::read(on).and_then(|mut target| {
                    let mut is_new = false;
                    for spot in target.spots_mut() {
                        if let Some(new) = spot.column.as_deref().and_then(column) {
                            spot.column = Some(new);
                            is_new = true;
                        }
                    }
                    is_new.then(|| target.to_string())
                })
            };
            if let Some(now) = now {
                mark.attributes.set("on", Some(&now));
                is_new = true;
            }
        }
        is_new | self.rename_places(&mut |place| renames.get(place).cloned())
    }
}

/// The column of `Payments[Total]`.
fn column_of(place: &str) -> Option<&str> {
    let inside = place.strip_suffix(']')?;
    Some(&inside[inside.rfind('[')? + 1..])
}

/// `C4` or `C4:E4`.
pub(crate) fn is_address(text: &str) -> bool {
    let is_cell = |text: &str| {
        let row = text.trim_start_matches(|c: char| c.is_ascii_uppercase());
        let letters = text.len() - row.len();
        (1..=3).contains(&letters)
            && !row.is_empty()
            && !row.starts_with('0')
            && row.bytes().all(|digit| digit.is_ascii_digit())
    };
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    is_cell(first) && is_cell(last)
}

/// The section of a source, as a formula writes it.
fn section(from: &str) -> String {
    if let Some(after) = from.strip_prefix('\'') {
        let after = after.replace("''", "  ");
        return match after.find('\'') {
            Some(end) => from[..end + 2].to_owned(),
            None => from.to_owned(),
        };
    }
    let name = match from.split_once('!') {
        Some((name, _)) => name,
        None if from.ends_with(']') => from.split_once('[').map_or(from, |(name, _)| name),
        None => from,
    };
    format!("'{}'", name.replace('\'', "''"))
}

impl Slide {
    fn windows(&self) -> impl Iterator<Item = &Thing> {
        let all = self.root.all().into_iter();
        all.filter(|thing| matches!(thing.kind, Kind::Window(_)))
    }
}

impl Deck {
    /// What the slides ask of the sheets, each once.
    pub fn windows(&self) -> Vec<Window> {
        let mut windows = Vec::new();
        for window in self.slides().flat_map(Slide::windows) {
            windows.extend(window.window().filter(|window| !windows.contains(window)));
        }
        windows
    }

    /// Every place of a sheet that the slides name, as a formula writes it. In a grid marks point
    /// at cells. Elsewhere a record can be called `C4`.
    pub fn sources(&self, is_grid: &dyn Fn(&str) -> bool) -> BTreeSet<String> {
        let windows = self.slides().flat_map(Slide::windows);
        windows.flat_map(|thing| thing.sources(is_grid)).collect()
    }

    /// Gives the places their new names. False if the slides name none of them.
    pub fn rename_sources(&mut self, renames: &BTreeMap<String, String>) -> bool {
        fn rename(thing: &mut Thing, renames: &BTreeMap<String, String>) -> bool {
            let mut is_new = thing.rename(renames);
            for kid in &mut thing.things {
                is_new |= rename(kid, renames);
            }
            is_new
        }
        let mut is_new = false;
        for part in &mut self.parts {
            if let Part::Slide(slide) = part {
                is_new |= rename(&mut Arc::make_mut(slide).root, renames);
            }
        }
        is_new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only what has a new name is written anew.
    #[test]
    fn windows_and_marks_follow_new_names() {
        let text = "::: slide\r\n# Buyers\r\n[window Buyers] {columns=\"Buyer, [Price, net]\" show=table}\r\n  [note] {on=\"Alder[Price, net]\" at=9,1}\r\n    High\r\n[window 'My model'!A1:C8]\r\n  [circle] {on=B2}\r\n  [frame] {on=Alder}\r\n:::\r\n";
        let mut deck = Deck::parse(text);
        let sources: Vec<_> = deck.sources(&|from| from != "Buyers").into_iter().collect();
        assert_eq!(
            sources,
            [
                "'Buyers'[Buyer]",
                "'Buyers'[Price, net]",
                "'My model'!A1:C8",
                "'My model'!B2",
                "Buyers"
            ]
        );
        assert!(!deck.rename_sources(&BTreeMap::new()));
        assert_eq!(deck.text(), text);
        let renames = [
            ("Buyers", "Bidders"),
            ("'Buyers'[Price, net]", "Bidders[Net, 2027]"),
            ("'My model'!A1:C8", "Model!A2:C9"),
            ("'My model'!B2", "Model!B3"),
        ];
        let renames = renames.map(|(old, new)| (old.to_owned(), new.to_owned()));
        assert!(deck.rename_sources(&renames.into()));
        assert_eq!(
            deck.text(),
            text.replace("[window Buyers]", "[window Bidders]")
                .replace("[Price, net]\" show", "[Net, 2027]\" show")
                .replace("Alder[Price, net]", "Alder[Net, 2027]")
                .replace("'My model'!A1:C8", "Model!A2:C9")
                .replace("on=B2", "on=B3")
        );
    }
}
